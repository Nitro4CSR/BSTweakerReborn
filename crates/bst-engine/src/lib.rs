//! Orchestration (replaces `BST.Engine`): VM collection with busy/running/connected flags,
//! 1 s monitors, batch start/stop. Spec: `re/docs/01-architecture.md`.
//!
//! Behaviour copied from 6.9.2:
//! * per-VM busy guard: an action on a busy VM is refused (`false`), otherwise busy is set for its duration;
//! * VM monitor: running state for every VM, then for running VMs "connected" =
//!   `get-state == device && shell echo chk`; on failure re-read the ADB port, `adb connect`, test again;
//!   stopped VMs are not connected;
//! * ADB server monitor: connected/disconnected; auto-restart when disconnected and any VM is running;
//! * batch start: sequential, 5 s between instances; only one batch at a time.

pub mod fm;
pub mod web;
pub mod xposed;

use bst_adb::AdbServer;
use bst_bluestacks::{root, BlueStacks5, Instance};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Delay between instances in a batch start (ms), as in 6.9.2.
pub const BATCH_START_DELAY_MS: u64 = 5000;
/// Monitor period (ms) for VM state and ADB server checks.
pub const MONITOR_INTERVAL_MS: u64 = 1000;

/// Grid row (`AnyVMDataSet`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmRow {
    pub name: String,
    pub title: String,
    pub adb_port: Option<u16>,
    pub is_checked: bool,
    pub is_primary: bool,
    pub is_running: bool,
    pub is_connected: bool,
    pub is_busy: bool,
    pub progress: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdbServerState {
    Disconnected,
    Connected,
    Restarting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Loaded(usize),
    Primary(String),
    Running(String, bool),
    Connected(String, bool),
    Busy(String, bool),
    BatchRunning(bool),
    AdbServer(AdbServerState),
    /// Info-level message for the status bar / Logs tab (6.9.2 log texts).
    Log(String),
}

struct Vm {
    inst: Instance,
    row: VmRow,
}

struct Inner {
    bs: BlueStacks5,
    adb_server: AdbServer,
    vms: Mutex<Vec<Vm>>,
    subs: Mutex<Vec<Sender<Event>>>,
    adb_state: Mutex<AdbServerState>,
    auto_restart: AtomicBool,
    batch: AtomicBool,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl Engine {
    pub fn new(bs: BlueStacks5) -> Self {
        let adb_server = AdbServer::new(bs.install.adb_exe());
        Self {
            inner: Arc::new(Inner {
                bs,
                adb_server,
                vms: Mutex::new(Vec::new()),
                subs: Mutex::new(Vec::new()),
                adb_state: Mutex::new(AdbServerState::Disconnected),
                auto_restart: AtomicBool::new(true),
                batch: AtomicBool::new(false),
            }),
        }
    }

    pub fn backend(&self) -> &BlueStacks5 {
        &self.inner.bs
    }

    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        self.inner.subs.lock().unwrap().push(tx);
        rx
    }

    fn emit(&self, e: Event) {
        self.inner.subs.lock().unwrap().retain(|s| s.send(e.clone()).is_ok());
    }

    fn log(&self, msg: String) {
        self.emit(Event::Log(msg));
    }

    // ---------- collection ----------

    /// Reload the instance list (`LoadData`): previous flags are dropped, the first row becomes primary.
    pub fn load(&self) -> std::io::Result<usize> {
        let list = self.inner.bs.list()?;
        let rows: Vec<Vm> = list
            .into_iter()
            .map(|inst| {
                let row = VmRow {
                    name: inst.name.clone(),
                    title: inst.title(),
                    adb_port: inst.adb_port,
                    is_checked: false,
                    is_primary: false,
                    is_running: false,
                    is_connected: false,
                    is_busy: false,
                    progress: 100,
                };
                Vm { inst, row }
            })
            .collect();
        let n = rows.len();
        let first = rows.first().map(|v| v.row.name.clone());
        *self.inner.vms.lock().unwrap() = rows;
        self.emit(Event::Loaded(n));
        if let Some(f) = first {
            self.set_primary(&f);
        }
        Ok(n)
    }

    pub fn rows(&self) -> Vec<VmRow> {
        self.inner.vms.lock().unwrap().iter().map(|v| v.row.clone()).collect()
    }

    pub fn row(&self, name: &str) -> Option<VmRow> {
        self.inner.vms.lock().unwrap().iter().find(|v| v.row.name == name).map(|v| v.row.clone())
    }

    pub fn instance(&self, name: &str) -> Option<Instance> {
        self.inner.vms.lock().unwrap().iter().find(|v| v.row.name == name).map(|v| v.inst.clone())
    }

    pub fn primary(&self) -> Option<String> {
        self.inner.vms.lock().unwrap().iter().find(|v| v.row.is_primary).map(|v| v.row.name.clone())
    }

    fn update<R>(&self, name: &str, f: impl FnOnce(&mut Vm) -> R) -> Option<R> {
        self.inner.vms.lock().unwrap().iter_mut().find(|v| v.row.name == name).map(f)
    }

    pub fn set_primary(&self, name: &str) {
        let mut found = false;
        for v in self.inner.vms.lock().unwrap().iter_mut() {
            v.row.is_primary = v.row.name == name;
            found |= v.row.is_primary;
        }
        if found {
            self.emit(Event::Primary(name.to_owned()));
        }
    }

    pub fn set_checked(&self, name: &str, value: bool) {
        self.update(name, |v| v.row.is_checked = value);
    }

    /// 6.9.2 `AnyVMCollection.SetProgress`: 1…99 shows the grid's Progress column, 0/100 hides it.
    pub fn set_progress(&self, name: &str, percent: u8) {
        self.update(name, |v| v.row.progress = percent.min(100));
    }

    fn set_flag(&self, name: &str, value: bool, get: fn(&mut VmRow) -> &mut bool, ev: fn(String, bool) -> Event) {
        let changed = self
            .update(name, |v| {
                let f = get(&mut v.row);
                let c = *f != value;
                *f = value;
                c
            })
            .unwrap_or(false);
        if changed {
            self.emit(ev(name.to_owned(), value));
        }
    }

    fn set_running(&self, name: &str, value: bool) {
        self.set_flag(name, value, |r| &mut r.is_running, Event::Running);
    }
    fn set_connected(&self, name: &str, value: bool) {
        self.set_flag(name, value, |r| &mut r.is_connected, Event::Connected);
    }
    fn set_busy(&self, name: &str, value: bool) {
        self.set_flag(name, value, |r| &mut r.is_busy, Event::Busy);
    }

    /// 6.9.2 `DoFunc`: refuse if busy, else run `op` with busy set and log `VM.<comment>:<name>:<flag>`.
    pub fn with_busy(&self, name: &str, comment: &str, op: impl FnOnce(&Instance) -> bool) -> bool {
        let Some(inst) = self.update(name, |v| (!v.row.is_busy).then(|| v.inst.clone())).flatten() else {
            return false;
        };
        self.set_busy(name, true);
        let flag = op(&inst);
        self.log(format!("VM.{comment}:{name}:{flag}"));
        self.set_busy(name, false);
        flag
    }

    // ---------- actions ----------

    pub fn start_vm(&self, name: &str) -> bool {
        let bs = self.inner.bs.clone();
        self.with_busy(name, "Start", |i| bs.start(&i.name).is_ok())
    }

    pub fn stop_vm(&self, name: &str) -> bool {
        let bs = self.inner.bs.clone();
        self.with_busy(name, "Stop", |i| bs.stop(&i.name).is_ok())
    }

    pub fn is_batch_running(&self) -> bool {
        self.inner.batch.load(Ordering::SeqCst)
    }

    fn batch(&self, names: Vec<String>, f: impl Fn(&Engine, &str) + Send + 'static, delay: Duration) -> Option<JoinHandle<()>> {
        if self.inner.batch.swap(true, Ordering::SeqCst) {
            return None;
        }
        self.emit(Event::BatchRunning(true));
        let e = self.clone();
        Some(std::thread::spawn(move || {
            for (i, n) in names.iter().enumerate() {
                f(&e, n);
                if i + 1 < names.len() && !delay.is_zero() {
                    std::thread::sleep(delay);
                }
            }
            e.inner.batch.store(false, Ordering::SeqCst);
            e.emit(Event::BatchRunning(false));
        }))
    }

    /// Start checked & stopped VMs one by one, 5 s apart (list materialised up front — bug 17 fixed).
    pub fn multi_start(&self, names: Vec<String>) -> Option<JoinHandle<()>> {
        self.batch(names, |e, n| { e.start_vm(n); }, Duration::from_millis(BATCH_START_DELAY_MS))
    }

    pub fn multi_stop(&self, names: Vec<String>) -> Option<JoinHandle<()>> {
        self.batch(names, |e, n| { e.stop_vm(n); }, Duration::ZERO)
    }

    // ---------- device (AnyVMDevice) / hidden features (SpecificVMBSHiddenFeature) ----------

    /// 6.9.2 `GetProperty` (which ignored the busy flag — bug 15; here a busy VM returns `None`).
    fn get_property(&self, name: &str, comment: &str, f: impl FnOnce(&Instance) -> String) -> Option<String> {
        let mut out = None;
        self.with_busy_silent(name, |i| {
            let v = f(i);
            out = Some(v);
            true
        });
        if let Some(v) = &out {
            self.log(format!("Device.{comment}:{name}:{v}"));
        }
        out
    }

    fn with_busy_silent(&self, name: &str, op: impl FnOnce(&Instance) -> bool) -> bool {
        let Some(inst) = self.update(name, |v| (!v.row.is_busy).then(|| v.inst.clone())).flatten() else {
            return false;
        };
        self.set_busy(name, true);
        let r = op(&inst);
        self.set_busy(name, false);
        r
    }

    /// 6.9.2 `SetProperty`: refuse if busy; log `Device.Set <comment>:<name>:<value>:<flag>`.
    fn set_property(&self, name: &str, comment: &str, value: &str, f: impl FnOnce(&Instance) -> bool) -> bool {
        let mut ran = false;
        let flag = self.with_busy_silent(name, |i| {
            ran = true;
            f(i)
        });
        if ran {
            self.log(format!("Device.Set {comment}:{name}:{value}:{flag}"));
        }
        flag
    }

    pub fn get_imei(&self, name: &str) -> Option<String> {
        self.get_property(name, "IMEI", |i| bst_android::device::get_imei(i, bst_android::device::BS5))
    }

    pub fn get_android_id(&self, name: &str) -> Option<String> {
        self.get_property(name, "Android ID", |i| bst_android::device::get_android_id(i, bst_android::device::BS5))
    }

    pub fn set_imei(&self, name: &str, value: &str) -> bool {
        self.set_property(name, "IMEI", value, |i| bst_android::device::set_imei(i, bst_android::device::BS5, value))
    }

    pub fn set_android_id(&self, name: &str, value: &str) -> bool {
        self.set_property(name, "Android ID", value, |i| bst_android::device::set_android_id(i, bst_android::device::BS5, value))
    }

    /// `AnyVMDevice.SetGps(name, "lat", "lon")` with 6.9.2's input normalisation.
    pub fn set_gps(&self, name: &str, latitude: &str, longitude: &str) -> bool {
        let (la, lo) = (bst_android::device::parse_coord(latitude), bst_android::device::parse_coord(longitude));
        let mut ran = false;
        let flag = self.with_busy_silent(name, |i| {
            ran = true;
            bst_android::device::set_gps_bs5(i, la, lo)
        });
        if ran {
            self.log(format!("Device.Set Gps:{name}:{flag}"));
        }
        flag
    }

    /// Helpers → Hide Launcher (BS5): `pm hide <launcher>`; only when connected (6.9.2).
    /// 6.9.2 always used `com.bluestacks.launcher`, which no longer exists on 5.22 — `pm hide` on an unknown
    /// package still prints "hidden state: true", so 6.9.2 reported success for a no-op. We resolve the real
    /// launcher and require it to exist. Returns the package that was hidden (remember it for unhide).
    pub fn launcher_hide(&self, name: &str) -> Option<String> {
        let mut pkg = None;
        self.hidden_feature(name, "Launcher.Freeze", |i| {
            let Some(p) = bst_android::launcher_package(i) else { return false };
            let ok = bst_android::actions::hide(i, &p);
            pkg = ok.then_some(p);
            ok
        });
        pkg
    }

    /// Unhide `package` (default: 6.9.2's `com.bluestacks.launcher`).
    pub fn launcher_unhide(&self, name: &str, package: Option<&str>) -> bool {
        let p = package.unwrap_or(bst_android::BLUESTACKS_LAUNCHER).to_owned();
        self.hidden_feature(name, "Launcher.UnFreeze", |i| bst_android::actions::unhide(i, &p))
    }

    /// BlueStacks 5 persistent Android ID: `bst.instance.<vm>.android_id` in `bluestacks.conf`, applied by the
    /// player at the next boot (guest `bst.android_id`, `settings secure android_id` and `ro.serialno` follow;
    /// BlueStacks also issues a new `android_google_ad_id`). Verified on 5.22.262 (doc 07 §5.2).
    /// Refuses while the instance runs (BlueStacks rewrites the conf) or if the value is not 16 hex digits.
    pub fn set_android_id_persistent(&self, name: &str, value: &str) -> bool {
        let valid = value.len() == 16 && value.chars().all(|c| c.is_ascii_hexdigit());
        let backend = self.inner.bs.clone();
        let mut ran = false;
        let flag = self.with_busy_silent(name, |i| {
            ran = true;
            if !valid || backend.run_state(&i.name).is_running() {
                return false;
            }
            let Ok(mut c) = backend.load_conf() else { return false };
            c.set(&format!("bst.instance.{}.android_id", i.name), &value.to_ascii_lowercase());
            !c.is_dirty() || c.save().is_ok()
        });
        if ran {
            self.log(format!("Device.Set Android ID (conf):{name}:{value}:{flag}"));
        }
        flag
    }

    /// Root a patch-mode install + instance (BlueStacks-Root-GUI method, GPL-3.0; credit RobThePCGuy):
    /// patch `HD-Player.exe` + `HD-MultiInstanceManager.exe`, set `bst.feature.rooting` and
    /// `bst.instance.<vm>.enable_root_access` to 1, then patch the guest `su` in `Data.vhdx`. The instance
    /// must be stopped and BlueStacks fully closed. `progress` gets a status line per step.
    pub fn root_instance(&self, name: &str, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        let backend = self.inner.bs.clone();
        let mut out = Err("busy".to_owned());
        self.with_busy(name, "Root", |i| {
            out = (|| -> Result<Vec<String>, String> {
                if backend.run_state(&i.name).is_running() {
                    return Err(format!("{} is running; stop it first", i.name));
                }
                let mut lines = Vec::new();
                lines.extend(root::patch_engine(&backend.install, |m| progress(m))?);
                let mut c = backend.load_conf().map_err(|e| e.to_string())?;
                c.set("bst.feature.rooting", "1");
                c.set(&format!("bst.instance.{}.enable_root_access", i.name), "1");
                if c.is_dirty() {
                    c.save().map_err(|e| format!("bluestacks.conf: {e}"))?;
                }
                lines.push("bluestacks.conf: enable_root_access=1".into());
                progress("bluestacks.conf: enable_root_access=1");
                let disk = root::su_disk(&backend.install, &i.name).ok_or_else(|| format!("{}: no Data.vhdx (boot it once, then stop it)", i.name))?;
                lines.extend(bst_bluestacks::patch_su::enable(&disk, |m| progress(m))?);
                Ok(lines)
            })();
            out.is_ok()
        });
        out
    }

    /// Un-root one instance: restore the guest `su`, set `enable_root_access` to 0. The engine exe patches
    /// are shared by every instance, so they are only reverted by `unroot_engine` once no instance is rooted.
    pub fn unroot_instance(&self, name: &str, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        let backend = self.inner.bs.clone();
        let mut out = Err("busy".to_owned());
        self.with_busy(name, "UnRoot", |i| {
            out = (|| -> Result<Vec<String>, String> {
                if backend.run_state(&i.name).is_running() {
                    return Err(format!("{} is running; stop it first", i.name));
                }
                let mut lines = Vec::new();
                if let Some(disk) = root::su_disk(&backend.install, &i.name) {
                    lines.extend(bst_bluestacks::patch_su::disable(&disk, |m| progress(m))?);
                }
                let mut c = backend.load_conf().map_err(|e| e.to_string())?;
                c.set(&format!("bst.instance.{}.enable_root_access", i.name), "0");
                if c.is_dirty() {
                    c.save().map_err(|e| format!("bluestacks.conf: {e}"))?;
                }
                lines.push("bluestacks.conf: enable_root_access=0".into());
                Ok(lines)
            })();
            out.is_ok()
        });
        out
    }

    /// Revert the shared engine exe patches (`HD-Player.exe`, `HD-MultiInstanceManager.exe`). Only safe when
    /// no instance still relies on them; the caller confirms. BlueStacks must be fully closed.
    pub fn unroot_engine(&self, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        root::unpatch_engine(&self.inner.bs.install, |m| progress(m))
    }

    fn hidden_feature(&self, name: &str, comment: &str, f: impl FnOnce(&Instance) -> bool) -> bool {
        let connected = self.row(name).map(|r| r.is_connected).unwrap_or(false);
        let mut ran = false;
        let flag = self.with_busy_silent(name, |i| {
            ran = true;
            connected && f(i)
        });
        if ran {
            self.log(format!("{comment}:{name}:{flag}"));
        }
        flag
    }

    /// Mark a VM connected without waiting for a monitor tick (used by the CLI after `ensure_connected`).
    pub fn mark_connected(&self, name: &str, value: bool) {
        self.set_connected(name, value);
    }

    // ---------- disks / global (Helpers tab, context menu) ----------

    /// Helpers → Factory Reset on BlueStacks 5.22: BlueStacks' own data reset (template + `sethduuid`, doc 13 §6).
    /// Stopped-enabled like 6.9.2; refuses while the instance runs. Log text keeps 6.9.2's `VM.<comment>` form.
    pub fn factory_reset(&self, name: &str) -> Result<(), String> {
        let bs = self.inner.bs.clone();
        let mut out = Err(format!("{name} is busy"));
        self.with_busy(name, "FactoryReset", |i| {
            out = (|| -> Result<(), String> {
                if bs.run_state(&i.name).is_running() {
                    return Err(format!("{} is running", i.name));
                }
                let plan = bst_bluestacks::disks::plan_data_reset(&bs.install, &i.name)?;
                let r = bst_bluestacks::disks::execute_data_reset_with(
                    &bs.install,
                    &plan,
                    |s| self.log(format!("FactoryReset.{s}:{}", i.name)),
                    |p| self.set_progress(&i.name, p),
                );
                self.set_progress(&i.name, 100);
                r
            })();
            out.is_ok()
        });
        out
    }

    /// Helpers → Compress drives → Compress: `BstkVMMgr modifymedium disk <data disk> --compact`.
    /// Returns the file size before and after.
    pub fn compact_data_disk(&self, name: &str) -> Result<(u64, u64), String> {
        let bs = self.inner.bs.clone();
        let mut out = Err(format!("{name} is busy"));
        self.with_busy(name, "Compress", |i| {
            out = (|| -> Result<(u64, u64), String> {
                if bs.run_state(&i.name).is_running() {
                    return Err(format!("{} is running", i.name));
                }
                let disk = bst_bluestacks::disks::data_disk(&bs.install, &i.name).ok_or_else(|| format!("{}: no data disk", i.name))?;
                let size = || std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0);
                let before = size();
                let r = bst_bluestacks::disks::compact_with(&bs.install, &disk, |p| self.set_progress(&i.name, p));
                self.set_progress(&i.name, 100);
                r?;
                Ok((before, size()))
            })();
            out.is_ok()
        });
        out
    }

    /// Helpers → Compress drives → *Prepare* (6.9.2 `DriveZeroFill`, ADB-enabled): fill free space in `/data` with
    /// zeros so `--compact` can drop it. Blocks of 64 MiB into `/data/.zeroTmp`, as many as the data disk file is
    /// long (`n = len / 64 MiB`), then `rm -rf /data/.zeroTmp`. Stops early when the guest disk is full (6.9.2 kept
    /// going and logged every failing `dd`). Progress per block in the grid.
    pub fn zero_fill(&self, name: &str) -> bool {
        const BLOCK: u64 = 64 << 20;
        let bs = self.inner.bs.clone();
        self.with_busy(name, "ZeroFill", |i| {
            let len = bst_bluestacks::disks::data_disk(&bs.install, &i.name).and_then(|d| std::fs::metadata(d).ok()).map(|m| m.len()).unwrap_or(0);
            let n = (len / BLOCK).max(1);
            self.set_progress(&i.name, 1);
            let t = Some(Duration::from_secs(120));
            let ok = i.run_root_script("mkdir -p /data/.zeroTmp && echo ok", t).map(|o| o.contains("ok")).unwrap_or(false);
            if ok {
                for k in 0..n {
                    let cmd = format!("dd if=/dev/zero of=/data/.zeroTmp/.zeroBlock_{k:08x} count=1 bs={BLOCK} 2>/dev/null; echo rc=$?");
                    let done = i.run_root_script(&cmd, t).map(|o| o.contains("rc=0")).unwrap_or(false);
                    self.set_progress(&i.name, (1 + (k + 1) * 98 / n) as u8);
                    if !done {
                        self.log(format!("ZeroFill:{}:disk full after {k} of {n} blocks", i.name));
                        break;
                    }
                }
            }
            let cleaned = i.run_root_script("rm -rf /data/.zeroTmp; [ -e /data/.zeroTmp ] || echo gone", t).map(|o| o.contains("gone")).unwrap_or(false);
            self.set_progress(&i.name, 100);
            ok && cleaned
        })
    }

    /// Context menu → Stop All: batch-stop every running VM.
    pub fn stop_all(&self) -> Option<JoinHandle<()>> {
        let names = self.rows().into_iter().filter(|r| r.is_running).map(|r| r.name).collect();
        self.multi_stop(names)
    }

    /// Context menu → Force Kill. 6.9.2 killed every process named `HD-*`/`BlueStacks*` (bug 22);
    /// here only the players (`HD-Player.exe`) and the Multi-Instance Manager are killed.
    pub fn force_kill(&self) -> bool {
        let mut ok = true;
        for exe in ["HD-Player.exe", "HD-MultiInstanceManager.exe"] {
            let mut cmd = std::process::Command::new("taskkill");
            cmd.args(["/F", "/IM", exe]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            ok &= cmd.output().map(|o| o.status.success() || o.status.code() == Some(128)).unwrap_or(false);
        }
        self.log(format!("VM.ForceKill:{ok}"));
        ok
    }

    // ---------- monitors ----------

    /// One `AnyVMMonitor` tick: running state for all VMs (one pipe scan), then ADB connectivity in parallel.
    pub fn monitor_tick(&self) {
        let names: Vec<String> = self.inner.vms.lock().unwrap().iter().map(|v| v.row.name.clone()).collect();
        for (vm, st) in self.inner.bs.run_states(names.iter().map(String::as_str)) {
            self.set_running(&vm, st.is_running());
        }
        let rows = self.rows();
        std::thread::scope(|s| {
            for r in &rows {
                s.spawn(move || {
                    let ok = r.is_running && self.check_connected(&r.name);
                    self.set_connected(&r.name, ok);
                });
            }
        });
    }

    fn check_connected(&self, name: &str) -> bool {
        let Some(inst) = self.instance(name) else { return false };
        if inst.adb().map(|d| d.is_responsive()).unwrap_or(false) {
            return true;
        }
        // BS5 ConnectAdb: forget the cached port (re-read conf), `adb connect`, test again.
        let fresh = self
            .inner
            .bs
            .load_conf()
            .ok()
            .map(|c| Instance::from_conf(&c, name))
            .unwrap_or(inst);
        self.update(name, |v| {
            v.inst.adb_port = fresh.adb_port;
            v.row.adb_port = fresh.adb_port;
        });
        let Some(dev) = fresh.adb() else { return false };
        let _ = dev.connect();
        self.row(name).map(|r| r.is_running).unwrap_or(false) && dev.is_responsive()
    }

    pub fn adb_server_state(&self) -> AdbServerState {
        *self.inner.adb_state.lock().unwrap()
    }

    pub fn set_auto_restart(&self, v: bool) {
        self.inner.auto_restart.store(v, Ordering::SeqCst);
    }

    fn set_adb_state(&self, s: AdbServerState) {
        let changed = {
            let mut g = self.inner.adb_state.lock().unwrap();
            let c = *g != s;
            *g = s;
            c
        };
        if changed {
            self.emit(Event::AdbServer(s));
        }
    }

    /// Kill + start the adb server (`AdbServerMonitor.RestartServer`).
    pub fn restart_adb_server(&self) -> bool {
        self.set_adb_state(AdbServerState::Restarting);
        let ok = self.inner.adb_server.restart().unwrap_or(false);
        self.log(format!("Adb.Server. Restart:{ok}"));
        self.set_adb_state(if self.inner.adb_server.is_running() { AdbServerState::Connected } else { AdbServerState::Disconnected });
        ok
    }

    /// One `AdbServerMonitor` tick.
    pub fn adb_server_tick(&self) {
        if self.adb_server_state() == AdbServerState::Restarting {
            return;
        }
        let up = self.inner.adb_server.is_running();
        self.set_adb_state(if up { AdbServerState::Connected } else { AdbServerState::Disconnected });
        if !up && self.inner.auto_restart.load(Ordering::SeqCst) && self.rows().iter().any(|r| r.is_running) {
            self.restart_adb_server();
        }
    }

    /// Run both monitors every `interval` on a background thread until the handle is dropped.
    pub fn spawn_monitors(&self, interval: Duration) -> MonitorHandle {
        let stop = Arc::new(AtomicBool::new(false));
        let (e, s) = (self.clone(), stop.clone());
        let join = std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                let t = std::time::Instant::now();
                e.adb_server_tick();
                if s.load(Ordering::SeqCst) {
                    break;
                }
                e.monitor_tick();
                // A slow tick is not overlapped by the next one (6.9.2 skipped overlapping ticks).
                // The sleep is sliced so a stop (app closing) is noticed within ~50 ms instead of up to `interval`.
                while !s.load(Ordering::SeqCst) {
                    match interval.checked_sub(t.elapsed()) {
                        Some(rest) if !rest.is_zero() => std::thread::sleep(rest.min(Duration::from_millis(50))),
                        _ => break,
                    }
                }
            }
        });
        MonitorHandle { stop, join: Some(join) }
    }
}

pub struct MonitorHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The monitor only reads instance state, so a drop must not block on an in-flight ADB probe tick
        // (that lag is what kept the window on screen at close). Signal stop and detach; the sliced sleep
        // makes the thread exit within ~50 ms, and the process reaps it. `stop()` joins when that is wanted.
        self.join.take();
    }
}

impl MonitorHandle {
    /// Signal the monitor to stop and wait for it (bounded by the sliced sleep). Use when a clean join is
    /// wanted; `drop` alone only signals and detaches.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bst_bluestacks::Install;

    fn engine_with(conf: &str) -> (Engine, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bst-engine-test-{}-{}", std::process::id(), conf.len()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bluestacks.conf"), conf).unwrap();
        let install = Install {
            oem: "_nxt".into(),
            install_dir: dir.clone(),
            data_dir: dir.join("Engine"),
            user_defined_dir: dir.clone(),
            version: "5.22.262.1001".into(),
        };
        (Engine::new(BlueStacks5 { install }), dir)
    }

    #[test]
    fn load_primary_and_busy_guard() {
        let (e, dir) = engine_with(concat!(
            "bst.enable_adb_access=\"1\"\n",
            "bst.instance.Rvc64_1.android_id=\"a\"\nbst.instance.Rvc64_1.display_name=\"#2\"\n",
            "bst.instance.Rvc64.android_id=\"b\"\nbst.instance.Rvc64.display_name=\"#1\"\nbst.instance.Rvc64.status.adb_port=\"5555\"\n",
        ));
        let rx = e.subscribe();
        assert_eq!(e.load().unwrap(), 2);
        assert_eq!(e.primary().as_deref(), Some("Rvc64"));
        assert_eq!(e.row("Rvc64").unwrap().title, "#1 (R) *");
        assert_eq!(e.row("Rvc64").unwrap().adb_port, Some(5555));
        assert!(matches!(rx.try_recv(), Ok(Event::Loaded(2))));

        // busy guard: nested action on the same VM is refused, other VMs are not blocked
        let inner = e.clone();
        let r = e.with_busy("Rvc64", "Outer", |_| {
            assert!(inner.row("Rvc64").unwrap().is_busy);
            let nested_same = inner.with_busy("Rvc64", "Inner", |_| true);
            let nested_other = inner.with_busy("Rvc64_1", "Other", |_| true);
            !nested_same && nested_other
        });
        assert!(r);
        assert!(!e.row("Rvc64").unwrap().is_busy);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn enables_adb_access_like_692() {
        let (e, dir) = engine_with("bst.enable_adb_access=\"0\"\nbst.instance.Rvc64.android_id=\"b\"\n");
        e.load().unwrap();
        let text = std::fs::read_to_string(dir.join("bluestacks.conf")).unwrap();
        assert_eq!(text, "bst.enable_adb_access=\"1\"\nbst.instance.Rvc64.android_id=\"b\"\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn persistent_android_id_writes_conf() {
        let (e, dir) = engine_with("bst.enable_adb_access=\"1\"\nbst.instance.Rvc64_4.android_id=\"89d8de5f1e63166c\"\nbst.instance.Rvc64_4.x=\"1\"\n");
        e.load().unwrap();
        assert!(!e.set_android_id_persistent("Rvc64_4", "xyz"), "bad value refused");
        assert!(e.set_android_id_persistent("Rvc64_4", "A1B2C3D4E5F60718"));
        let text = std::fs::read_to_string(dir.join("bluestacks.conf")).unwrap();
        assert_eq!(text, "bst.enable_adb_access=\"1\"\nbst.instance.Rvc64_4.android_id=\"a1b2c3d4e5f60718\"\nbst.instance.Rvc64_4.x=\"1\"\n");
        let _ = std::fs::remove_dir_all(dir);
    }
}
