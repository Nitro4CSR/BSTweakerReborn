//! File Manager engine (6.9.2 `BST.FileManager` + `BST.FileEx`, doc 03 §11).
//!
//! A panel shows a [`Source`]: Windows or any instance. Android operations run as root through
//! [`Instance::run_root_script`]. Copies follow 6.9.2's `FileManagerEngineCopy` / `FileMonitor`:
//! * file by file, progress = file counter `i/N` + per-file percent (destination size polled every 100 ms),
//! * "Overwrite existing files" off = copy only when the destination size differs,
//! * Android destination: new folders `mkdir -m 771` + owner/group of the folder they are created in, files
//!   `chmod 664` + owner/group of their folder,
//! * Windows destination: invalid file-name characters replaced,
//! * different sides go through the shared folder (`Engine\UserData\SharedFolder` = `/mnt/windows/BstSharedFolder`,
//!   one temp file `.tmp.bst.<hex>` per file; hard link instead of a copy when on the same volume),
//! * Cancel stops after the current file and kills a running `dd` (6.9.2: `kill -KILL $(pgrep '^dd$')`).
//!
//! Symbolic links are listed but not copied (6.9.2 skipped them entirely).

use crate::Engine;
use bst_android::fs::{self as afs};
use bst_bluestacks::install::Install;
use bst_bluestacks::Instance;
use bst_core::vm::SharedFolder;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Long operations (a big `dd`) may stay silent for a long time.
const LONG: Option<Duration> = Some(Duration::from_secs(6 * 3600));
/// 6.9.2 `FileExA.BLOCK_SIZE_DEFAULT`.
const DD_BS: u64 = 67_108_864;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Windows,
    Vm(String),
}

impl Source {
    pub fn is_windows(&self) -> bool {
        matches!(self, Source::Windows)
    }
}

/// One grid row (6.9.2 `FileManagerDataSet`). `len == -1` = folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub full: String,
    pub name: String,
    pub len: i64,
    pub owner: Option<u32>,
    pub group: Option<u32>,
    pub attr: Option<String>,
    pub is_link: bool,
}

impl Item {
    pub fn is_dir(&self) -> bool {
        self.len == -1
    }
}

/// Copy / long operation progress, read by the progress dialog.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicU64,
    pub index: AtomicU64,
    /// 0..=1000 of the current file
    pub file_permille: AtomicU64,
    pub file: Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn set_file(&self, name: &str, permille: u64) {
        if let Ok(mut f) = self.file.lock() {
            if *f != name {
                *f = name.to_owned();
            }
        }
        self.file_permille.store(permille.min(1000), Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// `(index, total, total fraction, file fraction, file name)`
    pub fn snapshot(&self) -> (u64, u64, f32, f32, String) {
        let (i, t) = (self.index.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed));
        let f = self.file_permille.load(Ordering::Relaxed) as f32 / 1000.0;
        let tot = if t == 0 { 0.0 } else { ((i as f32) + f).min(t as f32) / t as f32 };
        (i, t, tot, f, self.file.lock().map(|s| s.clone()).unwrap_or_default())
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub fn instance(engine: &Engine, vm: &str) -> Result<Instance, String> {
    engine.instance(vm).ok_or_else(|| format!("{vm}: unknown instance"))
}

// ---------- listing ----------

/// Ready drives (6.9.2 `DriveInfoExW.GetDrives().Where(IsReady)`).
pub fn windows_drives() -> Vec<String> {
    (b'A'..=b'Z').map(|c| format!("{}:\\", c as char)).filter(|d| std::fs::read_dir(d).is_ok()).collect()
}

/// 6.9.2 `DriveInfoExA.GetDrives`.
pub const ANDROID_DRIVES: [&str; 4] = ["/", "/system", "/data", "/sdcard"];

pub fn drives(src: &Source) -> Vec<String> {
    match src {
        Source::Windows => windows_drives(),
        Source::Vm(_) => ANDROID_DRIVES.iter().map(|s| s.to_string()).collect(),
    }
}

/// The `..` row (6.9.2 `GetHomeDir`): parent, or the root itself at a drive root.
pub fn home(src: &Source, dir: &str) -> Item {
    let full = match src {
        Source::Windows => {
            let p = Path::new(dir);
            p.parent().map(|q| q.display().to_string()).unwrap_or_else(|| dir.to_owned())
        }
        Source::Vm(_) => afs::parent(dir),
    };
    Item { full, name: "..".into(), len: -1, owner: None, group: None, attr: None, is_link: false }
}

/// Windows listing: folders first, then files (6.9.2 `DirectoryInfoExW.GetListInfos`).
pub fn list_windows(dir: &str) -> Result<Vec<Item>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{dir}: {e}"))?;
    let (mut dirs, mut files) = (vec![], vec![]);
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        let full = e.path().display().to_string();
        let is_dir = std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(ft.is_dir());
        if is_dir {
            dirs.push(Item { full, name, len: -1, owner: None, group: None, attr: None, is_link: ft.is_symlink() });
        } else {
            let len = e.metadata().map(|m| m.len() as i64).unwrap_or(0);
            files.push(Item { full, name, len, owner: None, group: None, attr: None, is_link: ft.is_symlink() });
        }
    }
    dirs.sort_by_key(|i| i.name.to_lowercase());
    files.sort_by_key(|i| i.name.to_lowercase());
    dirs.extend(files);
    Ok(dirs)
}

/// Android listing in `ls` order (byte order, folders and files mixed). Only folders, regular files and links.
pub fn list_android(inst: &Instance, dir: &str) -> Result<Vec<Item>, String> {
    let out = inst.run_root_script(&afs::list_script(dir), None).map_err(err)?;
    if out.contains("can't cd") || out.contains("No such file") || out.contains("Not a directory") || out.contains("Permission denied") {
        return Err(out.lines().next().unwrap_or("").to_owned());
    }
    let mut v: Vec<Item> = afs::parse_list(&out)
        .into_iter()
        .filter(|e| e.is_dir() || e.is_link() || e.mode.starts_with('-'))
        .map(|e| Item {
            full: afs::join(dir, &e.name),
            len: if e.is_dir() { -1 } else { e.size as i64 },
            owner: Some(e.uid),
            group: Some(e.gid),
            attr: Some(e.mode.clone()),
            is_link: e.is_link(),
            name: e.name,
        })
        .collect();
    v.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    // links that point to folders are opened like folders
    let links: Vec<String> = v.iter().filter(|i| i.is_link).map(|i| afs::quote(&i.full)).collect();
    if !links.is_empty() {
        let script = format!("for f in {}; do [ -d \"$f\" ] && echo \"$f\"; done", links.join(" "));
        if let Ok(o) = inst.run_root_script(&script, None) {
            let dirs: Vec<&str> = o.lines().collect();
            for i in v.iter_mut().filter(|i| i.is_link && dirs.contains(&i.full.as_str())) {
                i.len = -1;
            }
        }
    }
    Ok(v)
}

pub fn list(engine: &Engine, src: &Source, dir: &str) -> Result<Vec<Item>, String> {
    match src {
        Source::Windows => list_windows(dir),
        Source::Vm(vm) => {
            let inst = instance(engine, vm)?;
            if !engine.rows().iter().any(|r| &r.name == vm && r.is_connected) {
                return Ok(vec![]); // 6.9.2: empty list while the instance is not connected
            }
            list_android(&inst, dir)
        }
    }
}

/// Run a script whose only expected output is nothing.
pub fn run(inst: &Instance, script: &str) -> Result<(), String> {
    let out = inst.run_root_script(script, LONG).map_err(err)?;
    let out = out.trim();
    if out.is_empty() { Ok(()) } else { Err(out.lines().last().unwrap_or(out).to_owned()) }
}

pub fn packages(inst: &Instance) -> Vec<(u32, String)> {
    inst.run_root_script("cat /data/system/packages.list", None).map(|o| afs::parse_packages_list(&o)).unwrap_or_default()
}

fn owner_group(inst: &Instance, path: &str) -> (u32, u32) {
    inst.run_root_script(&format!("stat -c \"%u %g\" {}", afs::quote(path)), None)
        .ok()
        .and_then(|o| {
            let mut f = o.split_whitespace();
            Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
        })
        .unwrap_or((0, 0))
}

fn android_size(inst: &Instance, path: &str) -> Option<u64> {
    inst.run_root_script(&format!("stat -c %s {} 2>/dev/null", afs::quote(path)), None).ok().and_then(|o| o.trim().parse().ok())
}

// ---------- simple operations (6.9.2 FileManagerCollection) ----------

pub fn create_dir(engine: &Engine, src: &Source, path: &str) -> Result<(), String> {
    match src {
        Source::Windows => std::fs::create_dir_all(path).map_err(err),
        Source::Vm(vm) => {
            let inst = instance(engine, vm)?;
            let (u, g) = owner_group(&inst, &afs::parent(path));
            run(&inst, &format!("busybox mkdir -m 771 -p {q} && chown {u}:{g} {q}", q = afs::quote(path)))
        }
    }
}

pub fn create_file(engine: &Engine, src: &Source, path: &str) -> Result<(), String> {
    match src {
        Source::Windows => std::fs::OpenOptions::new().create(true).append(true).open(path).map(|_| ()).map_err(err),
        Source::Vm(vm) => {
            let inst = instance(engine, vm)?;
            let (u, g) = owner_group(&inst, &afs::parent(path));
            run(&inst, &format!("touch {q} && chown {u}:{g} {q}", q = afs::quote(path)))
        }
    }
}

pub fn rename(engine: &Engine, src: &Source, from: &str, to: &str) -> Result<(), String> {
    match src {
        Source::Windows => std::fs::rename(from, to).map_err(err),
        Source::Vm(vm) => run(&instance(engine, vm)?, &afs::rename_script(from, to)),
    }
}

/// Windows: Recycle Bin (6.9.2 `DeleteToRecycle`); Android: `rm -rf`.
pub fn delete(engine: &Engine, src: &Source, paths: &[String]) -> Result<(), String> {
    match src {
        Source::Windows => recycle(paths),
        Source::Vm(vm) => run(&instance(engine, vm)?, &afs::remove_script(paths)),
    }
}

#[cfg(windows)]
pub fn recycle(paths: &[String]) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    if paths.is_empty() {
        return Ok(());
    }
    // double-NUL-terminated list of absolute paths
    let mut from: Vec<u16> = vec![];
    for p in paths {
        let abs = std::path::absolute(p).map_err(err)?;
        from.extend(abs.as_os_str().to_string_lossy().encode_utf16());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `op` points to valid, NUL-terminated buffers that outlive the call.
    let r = unsafe { SHFileOperationW(&mut op) };
    if r == 0 { Ok(()) } else { Err(format!("Recycle Bin: error 0x{r:x}")) }
}

#[cfg(not(windows))]
pub fn recycle(paths: &[String]) -> Result<(), String> {
    for p in paths {
        remove_path(Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
    }
    Ok(())
}

pub fn chown(engine: &Engine, vm: &str, path: &str, uid: u32, gid: u32, recursive: bool) -> Result<(), String> {
    run(&instance(engine, vm)?, &afs::chown_script(path, uid, gid, recursive))
}

pub fn chmod(engine: &Engine, vm: &str, path: &str, bits: u32, recursive: bool, no_exec_on_files: bool) -> Result<(), String> {
    run(&instance(engine, vm)?, &afs::chmod_script(path, bits, recursive, no_exec_on_files))
}

pub fn open_android(inst: &Instance, path: &str) -> Result<String, String> {
    inst.run_root_script(&afs::open_script(path), None).map_err(err)
}

pub fn open(engine: &Engine, src: &Source, path: &str) -> Result<(), String> {
    match src {
        Source::Windows => std::process::Command::new("cmd").args(["/c", "start", ""]).arg(path).spawn().map(|_| ()).map_err(err),
        Source::Vm(vm) => {
            let out = open_android(&instance(engine, vm)?, path)?;
            if out.contains("Error") || out.contains("Failure") { Err(out) } else { Ok(()) }
        }
    }
}

// ---------- Windows helpers ----------

pub fn size_of(p: &Path) -> u64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

pub fn remove_path(p: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(p)?.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }
}

/// 6.9.2 `Utils.CleanFileName` for Windows targets.
pub fn clean_file_name(name: &str) -> String {
    name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect()
}

fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_uppercase());
    root(a).is_some() && root(a) == root(b)
}

fn random_hex8() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:08x}", (n as u64 ^ (std::process::id() as u64).rotate_left(17)) as u32)
}

// ---------- copy engine ----------

/// Everything a copy needs; built once per operation.
pub struct CopyJob<'a> {
    pub engine: &'a Engine,
    pub from: Source,
    pub to: Source,
    pub overwrite: bool,
    pub prog: &'a Progress,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyStats {
    pub copied: u64,
    pub skipped: u64,
}

struct Side {
    inst: Option<Instance>,
}

impl<'a> CopyJob<'a> {
    fn side(&self, s: &Source) -> Result<Side, String> {
        Ok(Side { inst: match s { Source::Windows => None, Source::Vm(vm) => Some(instance(self.engine, vm)?) } })
    }

    fn install(&self) -> &Install {
        &self.engine.backend().install
    }

    /// Copy `items` (full paths in `from`) into the folder `dest_dir` of `to`.
    pub fn run(&self, items: &[Item], dest_dir: &str) -> Result<CopyStats, String> {
        let (src, dst) = (self.side(&self.from)?, self.side(&self.to)?);
        let total: u64 = items.iter().map(|i| self.count_files(&src, i)).sum();
        self.prog.total.store(total, Ordering::Relaxed);
        self.prog.index.store(0, Ordering::Relaxed);
        let mut stats = CopyStats::default();
        self.copy_items(&src, &dst, items, dest_dir, &mut stats)?;
        Ok(stats)
    }

    fn count_files(&self, side: &Side, item: &Item) -> u64 {
        if item.is_link && !item.is_dir() {
            return 0;
        }
        if !item.is_dir() {
            return 1;
        }
        match &side.inst {
            None => count_windows(Path::new(&item.full)),
            Some(inst) => inst
                .run_root_script(&format!("find {} -type f | busybox wc -l", afs::quote(&item.full)), None)
                .ok()
                .and_then(|o| o.trim().parse().ok())
                .unwrap_or(0),
        }
    }

    fn children(&self, side: &Side, dir: &str) -> Result<Vec<Item>, String> {
        match &side.inst {
            None => list_windows(dir),
            Some(inst) => list_android(inst, dir),
        }
    }

    fn copy_items(&self, src: &Side, dst: &Side, items: &[Item], dest_dir: &str, stats: &mut CopyStats) -> Result<(), String> {
        let mut dir_owner: Option<(u32, u32)> = None;
        for it in items {
            if self.prog.cancelled() {
                return Err("cancelled".into());
            }
            if it.is_link && !it.is_dir() {
                continue; // 6.9.2 never copied links
            }
            let target = match &dst.inst {
                None => Path::new(dest_dir).join(clean_file_name(&it.name)).display().to_string(),
                Some(_) => afs::join(dest_dir, &it.name),
            };
            if it.is_dir() {
                if it.is_link {
                    continue;
                }
                match &dst.inst {
                    None => std::fs::create_dir_all(&target).map_err(|e| format!("{target}: {e}"))?,
                    Some(inst) => {
                        let (u, g) = *dir_owner.get_or_insert_with(|| owner_group(inst, dest_dir));
                        run(inst, &format!("[ -d {q} ] || {{ busybox mkdir -m 771 -p {q} && chown {u}:{g} {q} && chmod 771 {q}; }}", q = afs::quote(&target)))?;
                    }
                }
                let kids = self.children(src, &it.full)?;
                self.copy_items(src, dst, &kids, &target, stats)?;
            } else {
                let len = it.len.max(0) as u64;
                let name = it.full.clone();
                self.prog.set_file(&name, 0);
                let existing = match &dst.inst {
                    None => std::fs::metadata(&target).ok().map(|m| m.len()),
                    Some(inst) => android_size(inst, &target),
                };
                if self.overwrite || existing != Some(len) {
                    self.copy_file(src, dst, &it.full, len, &target)?;
                    if let Some(inst) = &dst.inst {
                        let (u, g) = *dir_owner.get_or_insert_with(|| owner_group(inst, dest_dir));
                        run(inst, &format!("chown {u}:{g} {q} ; chmod 664 {q}", q = afs::quote(&target)))?;
                    }
                    stats.copied += 1;
                } else {
                    stats.skipped += 1;
                }
                self.prog.set_file(&name, 1000);
                self.prog.index.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    /// One file, any side to any side; per-file percent from the destination size (two 50 % stages across sides).
    fn copy_file(&self, src: &Side, dst: &Side, from: &str, len: u64, to: &str) -> Result<(), String> {
        let prog = self.prog;
        let name = from.to_owned();
        match (&src.inst, &dst.inst) {
            (None, None) => poll_win(prog, &name, Path::new(to), len, 0, || std::fs::copy(from, to).map(|_| ()).map_err(|e| format!("{from}: {e}"))),
            (Some(a), Some(b)) if a.name == b.name => dd(a, prog, &name, from, to, len, 0, None),
            (None, Some(b)) => {
                let (win_tmp, and_tmp) = self.temp()?;
                let _g = TempGuard(win_tmp.clone());
                if !(same_volume(Path::new(from), &win_tmp) && std::fs::hard_link(from, &win_tmp).is_ok()) {
                    poll_win(prog, &name, &win_tmp, len, 0, || std::fs::copy(from, &win_tmp).map(|_| ()).map_err(|e| format!("{from}: {e}")))?;
                }
                dd(b, prog, &name, &and_tmp, to, len, 1, None)
            }
            (Some(a), None) => {
                let (win_tmp, and_tmp) = self.temp()?;
                let _g = TempGuard(win_tmp.clone());
                dd(a, prog, &name, from, &and_tmp, len, 0, Some(&win_tmp))?;
                if prog.cancelled() {
                    return Err("cancelled".into());
                }
                let _ = std::fs::remove_file(to);
                if std::fs::rename(&win_tmp, to).is_err() {
                    poll_win(prog, &name, Path::new(to), len, 1, || std::fs::copy(&win_tmp, to).map(|_| ()).map_err(|e| format!("{to}: {e}")))?;
                }
                Ok(())
            }
            (Some(a), Some(b)) => {
                let (win_tmp, and_tmp) = self.temp()?;
                let _g = TempGuard(win_tmp.clone());
                dd(a, prog, &name, from, &and_tmp, len, 0, Some(&win_tmp))?;
                if prog.cancelled() {
                    return Err("cancelled".into());
                }
                dd(b, prog, &name, &and_tmp, to, len, 1, None)
            }
        }
    }

    fn temp(&self) -> Result<(PathBuf, String), String> {
        let wbase = self.install().shared_folder_windows(SharedFolder::BstSharedFolder).ok_or("no shared folder")?;
        let abase = Install::shared_folder_android(SharedFolder::BstSharedFolder).ok_or("no shared folder")?;
        let name = format!(".tmp.bst.{}", random_hex8());
        Ok((wbase.join(&name), afs::join(abase, &name)))
    }
}

struct TempGuard(PathBuf);
impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn count_windows(p: &Path) -> u64 {
    std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => count_windows(&e.path()),
                    Ok(t) if t.is_file() => 1,
                    _ => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

fn stage_permille(done: u64, len: u64, stage: u64, stages: u64) -> u64 {
    let f = if len == 0 { 1.0 } else { (done as f64 / len as f64).min(1.0) };
    ((stage as f64 + f) / stages as f64 * 1000.0) as u64
}

/// Run `f` while polling the Windows file `watch` (stage `stage` of 2 when `stage > 0`, else single stage).
fn poll_win(prog: &Progress, name: &str, watch: &Path, len: u64, stage: u64, f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                let n = std::fs::metadata(watch).map(|m| m.len()).unwrap_or(0);
                prog.set_file(name, if stage == 0 { stage_permille(n, len, 0, 1) } else { stage_permille(n, len, stage, 2) });
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let r = f();
        done.store(true, Ordering::Relaxed);
        r
    })
}

/// `dd` inside an instance with progress polling (Windows side when the target is in the shared folder) and
/// cancel support. `stage` 0/1 of two stages; a copy inside one instance is a single stage.
#[allow(clippy::too_many_arguments)]
fn dd(inst: &Instance, prog: &Progress, name: &str, from: &str, to: &str, len: u64, stage: u64, win_watch: Option<&Path>) -> Result<(), String> {
    let stages = if stage == 0 && win_watch.is_none() { 1 } else { 2 };
    let done = AtomicBool::new(false);
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let mut killed = false;
            while !done.load(Ordering::Relaxed) {
                let n = match win_watch {
                    Some(w) => std::fs::metadata(w).map(|m| m.len()).unwrap_or(0),
                    None => android_size(inst, to).unwrap_or(0),
                };
                prog.set_file(name, stage_permille(n, len, stage, stages));
                if prog.cancelled() && !killed {
                    let _ = inst.run_root_script("kill -KILL $(pgrep '^dd$') 2>/dev/null", None);
                    killed = true;
                }
                std::thread::sleep(Duration::from_millis(if win_watch.is_some() { 100 } else { 300 }));
            }
        });
        let r = inst.run_root_script(&format!("dd if={} of={} bs={DD_BS} 2>&1", afs::quote(from), afs::quote(to)), LONG);
        done.store(true, Ordering::Relaxed);
        r
    });
    let out = r.map_err(err)?;
    if prog.cancelled() {
        return Err("cancelled".into());
    }
    if out.contains("No such file") && out.contains("BstSharedFolder") {
        return Err("BlueStacks shared folder not available (instance restarted?)".into());
    }
    if out.contains("Read-only") || out.contains("No such file") || out.contains("Permission denied") || out.contains("No space") {
        return Err(out.lines().find(|l| l.contains("dd:")).unwrap_or(&out).to_owned());
    }
    match android_size(inst, to) {
        Some(n) if n == len => Ok(()),
        Some(n) => Err(format!("{to}: {n} of {len} bytes copied")),
        None if win_watch.is_some_and(|w| std::fs::metadata(w).map(|m| m.len()).ok() == Some(len)) => Ok(()),
        None => Err(format!("{to}: not created")),
    }
}

/// Move = rename on the same side, else copy + delete (6.9.2's F6 handler was empty).
pub fn move_items(job: &CopyJob, items: &[Item], dest_dir: &str) -> Result<CopyStats, String> {
    if job.from == job.to {
        job.prog.total.store(items.len() as u64, Ordering::Relaxed);
        for it in items {
            let to = match &job.to {
                Source::Windows => Path::new(dest_dir).join(&it.name).display().to_string(),
                Source::Vm(_) => afs::join(dest_dir, &it.name),
            };
            job.prog.set_file(&it.full, 0);
            if job.overwrite && to != it.full {
                let _ = match &job.to {
                    Source::Windows => recycle(std::slice::from_ref(&to)),
                    Source::Vm(vm) => run(&instance(job.engine, vm)?, &afs::remove_script(std::slice::from_ref(&to))),
                };
            }
            rename(job.engine, &job.to, &it.full, &to)?;
            job.prog.index.fetch_add(1, Ordering::Relaxed);
        }
        return Ok(CopyStats { copied: items.len() as u64, skipped: 0 });
    }
    let stats = job.run(items, dest_dir)?;
    if !job.prog.cancelled() {
        let paths: Vec<String> = items.iter().map(|i| i.full.clone()).collect();
        match &job.from {
            Source::Windows => {
                for p in &paths {
                    remove_path(Path::new(p)).map_err(|e| format!("{p}: {e}"))?;
                }
            }
            Source::Vm(vm) => run(&instance(job.engine, vm)?, &afs::remove_script(&paths))?,
        }
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(clean_file_name("a:b?c|d.txt"), "a_b_c_d.txt");
        assert_eq!(stage_permille(50, 100, 0, 2), 250);
        assert_eq!(stage_permille(50, 100, 1, 2), 750);
        assert_eq!(stage_permille(0, 0, 0, 1), 1000);
        assert_eq!(home(&Source::Vm("x".into()), "/sdcard/Download").full, "/sdcard");
        assert_eq!(home(&Source::Vm("x".into()), "/").full, "/");
        let p = Progress::default();
        p.total.store(4, Ordering::Relaxed);
        p.index.store(1, Ordering::Relaxed);
        p.set_file("f", 500);
        let (i, t, tot, f, name) = p.snapshot();
        assert_eq!((i, t, name.as_str()), (1, 4, "f"));
        assert!((tot - 0.375).abs() < 1e-6 && (f - 0.5).abs() < 1e-6);
    }

    #[test]
    fn windows_listing_and_count() {
        let d = std::env::temp_dir().join(format!("bstr-fm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("b dir/sub")).unwrap();
        std::fs::write(d.join("a.txt"), b"12345").unwrap();
        std::fs::write(d.join("b dir/sub/x"), b"1").unwrap();
        std::fs::write(d.join("b dir/y"), b"1").unwrap();
        let v = list_windows(&d.display().to_string()).unwrap();
        assert_eq!(v.iter().map(|i| (i.name.as_str(), i.len)).collect::<Vec<_>>(), vec![("b dir", -1), ("a.txt", 5)]);
        assert_eq!(count_windows(&d), 3);
        assert_eq!(size_of(&d), 7);
        let _ = std::fs::remove_dir_all(&d);
    }
}
