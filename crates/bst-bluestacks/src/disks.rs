//! Instance disks on BlueStacks 5.22 and the data-disk operations BlueStacks itself uses (doc 13 §6).
//!
//! RE of `HD-MultiInstanceManager.exe` / `HD-Player.exe` 5.22.262:
//! * fresh instance (`VmmgrVbox.cpp createInstance`): copy `Engine\<master>\Data_orig.<ext>` → `Engine\<new>\Data.<ext>`,
//!   probing `vhdx`, `vhd`, `vdi` in that order; a clone copies the source's `Data.<ext>` instead.
//! * data reset (`Utl.cpp utlResetDataDisk`, called by the player's "Reset data" on a corrupted disk):
//!   read the data disk UUID from the `.bstk`, delete `Data.vhdx`, copy `Data_orig.vhdx` over it, then
//!   `BstkVMMgr.exe internalcommands sethduuid <Data.vhdx> <uuid>` so the `.bstk` stays valid.
//! * old installs are migrated with `BstkVMMgr.exe clonemedium <Data.vdi|vhd> <Data.vhdx> --format VHDX` + `sethduuid`
//!   + `.bstk` edit, which is why 6.9.2's `Data.vhd` assumptions (Factory Reset, Compress) broke.
//! * compaction (`HD-DiskCompaction.exe`): `BstkVMMgr.exe modifymedium disk <path> --compact`.
//!
//! The port's reset differs in one point: the template is copied and re-stamped under a temporary name first and only
//! then swapped in, so a failure never leaves the instance without a data disk (6.9.2 bug 25; BlueStacks deletes first).

use crate::install::Install;
use crate::instance::master_name;
use std::path::{Path, PathBuf};

/// Data disk formats in the order BlueStacks probes them.
pub const DATA_EXTS: [&str; 3] = ["vhdx", "vhd", "vdi"];

/// Root-GUI's record of byte patches inside `Data.vhdx` (doc 12). Rewriting the disk drops the patch.
pub const SUROOT_SIDECAR: &str = "Data.vhdx.suroot.json";

/// `Engine\<vm>\Data.<ext>` that exists, first in `DATA_EXTS` order.
pub fn data_disk(install: &Install, vm: &str) -> Option<PathBuf> {
    first_existing(&install.vm_data_dir(vm), "Data")
}

/// Pristine data disk of the instance's master (`Engine\<master>\Data_orig.<ext>`), falling back to the instance's
/// own directory (masters keep it next to `Root.vhd`).
pub fn data_template(install: &Install, vm: &str) -> Option<PathBuf> {
    first_existing(&install.vm_data_dir(master_name(vm)), "Data_orig")
        .or_else(|| first_existing(&install.vm_data_dir(vm), "Data_orig"))
}

fn first_existing(dir: &Path, stem: &str) -> Option<PathBuf> {
    DATA_EXTS.iter().map(|e| dir.join(format!("{stem}.{e}"))).find(|p| p.is_file())
}

pub fn bstk_path(install: &Install, vm: &str) -> PathBuf {
    install.vm_data_dir(vm).join(format!("{vm}.bstk"))
}

/// UUID (without braces) of the `<HardDisk … location="<file_name>">` entry in a `.bstk` document.
/// Attribute order is not fixed, so each `<HardDisk` element is scanned on its own.
pub fn bstk_disk_uuid(bstk_xml: &str, file_name: &str) -> Option<String> {
    for chunk in bstk_xml.split("<HardDisk ").skip(1) {
        let elem = &chunk[..chunk.find('>').unwrap_or(chunk.len())];
        if attr(elem, "location").is_some_and(|l| l.eq_ignore_ascii_case(file_name)) {
            return attr(elem, "uuid").map(|u| u.trim_matches(|c| c == '{' || c == '}').to_owned());
        }
    }
    None
}

fn attr<'a>(elem: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let mut from = 0;
    while let Some(i) = elem[from..].find(&key) {
        let at = from + i;
        // whole attribute name only (not e.g. `xlocation=`)
        if at == 0 || elem.as_bytes()[at - 1].is_ascii_whitespace() {
            let v = &elem[at + key.len()..];
            return v.find('"').map(|e| &v[..e]);
        }
        from = at + key.len();
    }
    None
}

/// Everything a data reset needs, resolved and checked; executing it is a separate step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataResetPlan {
    pub vm: String,
    pub target: PathBuf,
    pub template: PathBuf,
    pub uuid: String,
    /// Root-GUI guest-su patch present (reset removes root for apps until Root-GUI is re-run).
    pub drops_su_patch: bool,
}

impl DataResetPlan {
    pub fn temp_path(&self) -> PathBuf {
        let mut p = self.target.clone().into_os_string();
        p.push(".bstr-reset");
        p.into()
    }

    /// `BstkVMMgr.exe` arguments that re-stamp `disk` with the UUID the `.bstk` expects.
    pub fn sethduuid_args(&self, disk: &Path) -> Vec<String> {
        vec!["internalcommands".into(), "sethduuid".into(), disk.display().to_string(), self.uuid.clone()]
    }
}

pub fn plan_data_reset(install: &Install, vm: &str) -> Result<DataResetPlan, String> {
    let target = data_disk(install, vm).ok_or_else(|| format!("{vm}: no Data.vhdx/vhd/vdi in {}", install.vm_data_dir(vm).display()))?;
    let template = data_template(install, vm).ok_or_else(|| format!("{vm}: no Data_orig.* template for master {}", master_name(vm)))?;
    if target.extension() != template.extension() {
        return Err(format!("{vm}: template {} does not match disk format of {}", template.display(), target.display()));
    }
    let bstk = bstk_path(install, vm);
    let xml = std::fs::read_to_string(&bstk).map_err(|e| format!("{}: {e}", bstk.display()))?;
    let file_name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let uuid = bstk_disk_uuid(&xml, &file_name).ok_or_else(|| format!("{}: no HardDisk entry for {file_name}", bstk.display()))?;
    Ok(DataResetPlan {
        vm: vm.to_owned(),
        drops_su_patch: install.vm_data_dir(vm).join(SUROOT_SIDECAR).exists(),
        target,
        template,
        uuid,
    })
}

/// `BstkVMMgr.exe` arguments used by BlueStacks' own disk compaction tool.
pub fn compact_args(disk: &Path) -> Vec<String> {
    vec!["modifymedium".into(), "disk".into(), disk.display().to_string(), "--compact".into()]
}

#[cfg(windows)]
fn vmmgr(install: &Install, args: &[String]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new(install.vmmgr_exe())
        .args(args)
        .current_dir(&install.install_dir)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| format!("BstkVMMgr: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() { Ok(text) } else { Err(format!("BstkVMMgr {} failed ({}): {text}", args.join(" "), out.status)) }
}

/// Execute a reset plan. The caller must make sure the instance is stopped.
/// Steps: copy template → `<target>.bstr-reset`, `sethduuid` on the copy, delete target, rename copy → target.
#[cfg(windows)]
pub fn execute_data_reset(install: &Install, plan: &DataResetPlan, progress: impl FnMut(&str)) -> Result<(), String> {
    execute_data_reset_with(install, plan, progress, |_| {})
}

/// [`execute_data_reset`] with a percentage callback (grid progress column, like 6.9.2's `ProgressChanged`):
/// the template copy maps to 0…90 %, `sethduuid` to 95 %, the swap to 100 %.
#[cfg(windows)]
pub fn execute_data_reset_with(install: &Install, plan: &DataResetPlan, mut progress: impl FnMut(&str), mut percent: impl FnMut(u8)) -> Result<(), String> {
    let tmp = plan.temp_path();
    let _ = std::fs::remove_file(&tmp);
    progress("copying template");
    percent(1);
    copy_with_progress(&plan.template, &tmp, |done, total| percent((1 + done * 89 / total.max(1)) as u8))
        .map_err(|e| format!("copy {} -> {}: {e}", plan.template.display(), tmp.display()))?;
    progress("setting disk uuid");
    percent(95);
    if let Err(e) = vmmgr(install, &plan.sethduuid_args(&tmp)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    progress("replacing data disk");
    std::fs::remove_file(&plan.target).map_err(|e| format!("remove {}: {e} (template copy kept at {})", plan.target.display(), tmp.display()))?;
    std::fs::rename(&tmp, &plan.target).map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), plan.target.display()))?;
    percent(100);
    Ok(())
}

/// Plain file copy in 8 MiB blocks reporting `(done, total)` bytes.
pub fn copy_with_progress(from: &Path, to: &Path, mut cb: impl FnMut(u64, u64)) -> std::io::Result<u64> {
    use std::io::{Read, Write};
    let mut src = std::fs::File::open(from)?;
    let total = src.metadata()?.len();
    let mut dst = std::fs::File::create(to)?;
    let mut buf = vec![0u8; 8 << 20];
    let mut done = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        done += n as u64;
        cb(done, total);
    }
    dst.sync_all()?;
    Ok(done)
}

/// VirtualBox-style progress text (`0%...10%...20%`) → highest percentage seen.
pub fn parse_vbox_percent(text: &str) -> Option<u8> {
    text.split("...").filter_map(|t| t.trim().trim_end_matches('%').parse::<u8>().ok()).filter(|p| *p <= 100).max()
}

#[cfg(windows)]
pub fn compact(install: &Install, disk: &Path) -> Result<String, String> {
    compact_with(install, disk, |_| {})
}

/// `--compact` with BstkVMMgr's `0%...10%...` progress forwarded as percentages.
#[cfg(windows)]
pub fn compact_with(install: &Install, disk: &Path, mut percent: impl FnMut(u8)) -> Result<String, String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    let args = compact_args(disk);
    let mut child = std::process::Command::new(install.vmmgr_exe())
        .args(&args)
        .current_dir(&install.install_dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("BstkVMMgr: {e}"))?;
    let mut out = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let mut err = child.stderr.take().expect("piped");
    let mut text = String::new();
    let mut buf = [0u8; 256];
    let mut last = 0u8;
    while let Ok(n) = err.read(&mut buf) {
        if n == 0 {
            break;
        }
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
        if let Some(p) = parse_vbox_percent(&text) {
            if p > last {
                last = p;
                percent(p.max(1));
            }
        }
    }
    let status = child.wait().map_err(|e| format!("BstkVMMgr: {e}"))?;
    let all = format!("{}{text}", reader.join().unwrap_or_default());
    percent(100);
    if status.success() { Ok(all) } else { Err(format!("BstkVMMgr {} failed ({status}): {all}", args.join(" "))) }
}

#[cfg(not(windows))]
pub fn execute_data_reset(_: &Install, _: &DataResetPlan, _: impl FnMut(&str)) -> Result<(), String> {
    Err("needs Windows".into())
}

#[cfg(not(windows))]
pub fn execute_data_reset_with(_: &Install, _: &DataResetPlan, _: impl FnMut(&str), _: impl FnMut(u8)) -> Result<(), String> {
    Err("needs Windows".into())
}

#[cfg(not(windows))]
pub fn compact_with(_: &Install, _: &Path, _: impl FnMut(u8)) -> Result<String, String> {
    Err("needs Windows".into())
}

#[cfg(not(windows))]
pub fn compact(_: &Install, _: &Path) -> Result<String, String> {
    Err("needs Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BSTK: &str = r#"<VirtualBox><Machine uuid="{m}" name="Rvc64_4"><MediaRegistry><HardDisks>
        <HardDisk uuid="{11111111-2222-3333-4444-555555555555}" location="fastboot.vdi" format="VDI" type="Readonly"/>
        <HardDisk location="..\Rvc64\Root.vhd" uuid="{85c80f25-92fb-4c74-9a21-d7527e3eedcf}" format="VHD" type="Readonly"/>
        <HardDisk uuid="{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}" location="Data.vhdx" format="VHDX" type="Normal"/>
        </HardDisks></MediaRegistry></Machine></VirtualBox>"#;

    #[test]
    fn vbox_percent() {
        assert_eq!(parse_vbox_percent("0%...10%...20%..."), Some(20));
        assert_eq!(parse_vbox_percent("0%...10%...20%...30%...40%...50%...60%...70%...80%...90%...100%\r\n"), Some(100));
        assert_eq!(parse_vbox_percent("nothing"), None);
    }

    #[test]
    fn uuid_lookup() {
        assert_eq!(bstk_disk_uuid(BSTK, "Data.vhdx").as_deref(), Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));
        assert_eq!(bstk_disk_uuid(BSTK, "data.VHDX").as_deref(), Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));
        assert_eq!(bstk_disk_uuid(BSTK, "fastboot.vdi").as_deref(), Some("11111111-2222-3333-4444-555555555555"));
        assert_eq!(bstk_disk_uuid(BSTK, "Data.vhd"), None);
        assert_eq!(attr(r#"a xlocation="x" location="y""#, "location"), Some("y"));
    }

    fn tmp_install(tag: &str) -> Install {
        let root = std::env::temp_dir().join(format!("bstr-disks-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Rvc64")).unwrap();
        std::fs::create_dir_all(root.join("Rvc64_4")).unwrap();
        Install {
            oem: "_nxt".into(),
            install_dir: root.clone(),
            data_dir: root.clone(),
            user_defined_dir: root,
            version: "5.22.262.1001".into(),
        }
    }

    #[test]
    fn plan() {
        let i = tmp_install("plan");
        let d = |p: &str| i.data_dir.join(p);
        assert!(plan_data_reset(&i, "Rvc64_4").unwrap_err().contains("no Data"));
        std::fs::write(d("Rvc64_4/Data.vhdx"), b"x").unwrap();
        assert!(plan_data_reset(&i, "Rvc64_4").unwrap_err().contains("Data_orig"));
        std::fs::write(d("Rvc64/Data_orig.vhdx"), b"o").unwrap();
        assert!(plan_data_reset(&i, "Rvc64_4").unwrap_err().contains(".bstk"));
        std::fs::write(d("Rvc64_4/Rvc64_4.bstk"), BSTK).unwrap();
        let p = plan_data_reset(&i, "Rvc64_4").unwrap();
        assert_eq!(p.template, d("Rvc64/Data_orig.vhdx"));
        assert_eq!(p.uuid, "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        assert!(!p.drops_su_patch);
        assert_eq!(p.sethduuid_args(&p.temp_path())[..2], ["internalcommands", "sethduuid"]);
        std::fs::write(d("Rvc64_4").join(SUROOT_SIDECAR), b"[]").unwrap();
        assert!(plan_data_reset(&i, "Rvc64_4").unwrap().drops_su_patch);
        // vhd disk + vhdx template → refuse (format mismatch)
        std::fs::remove_file(d("Rvc64_4/Data.vhdx")).unwrap();
        std::fs::write(d("Rvc64_4/Data.vhd"), b"x").unwrap();
        assert!(plan_data_reset(&i, "Rvc64_4").unwrap_err().contains("format"));
        let _ = std::fs::remove_dir_all(&i.data_dir);
    }
}
