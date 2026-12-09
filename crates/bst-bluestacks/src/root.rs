//! Read-only root status for "patch mode" builds (≥ 5.22.150.1014), shown instead of 6.9.2's Root buttons
//! (doc 12 "Consequences" 1 and 5, doc 13 §4). Nothing here writes anything.

use crate::conf::BlueStacksConf;
use crate::disks::SUROOT_SIDECAR;
use crate::install::Install;
use std::io::Read;
use crate::patch_exe;
use std::path::Path;

/// State of an executable that BlueStacks-Root-GUI patches (`<exe>.prepatch.bak` = original).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExePatch {
    /// No backup: never patched by Root-GUI.
    NoBackup,
    /// Same size, different bytes: patched.
    Patched,
    /// Identical to the backup: patch was reverted.
    Unpatched,
    /// Size differs from the backup: most likely BlueStacks updated the exe after patching (patch lost).
    Replaced,
}

impl ExePatch {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoBackup => "not patched (no backup)",
            Self::Patched => "patched",
            Self::Unpatched => "original (backup identical)",
            Self::Replaced => "replaced by an update — patch lost",
        }
    }
}

pub fn exe_patch_state(exe: &Path) -> std::io::Result<ExePatch> {
    let mut bak = exe.as_os_str().to_owned();
    bak.push(".prepatch.bak");
    let bak = Path::new(&bak);
    if !bak.is_file() {
        return Ok(ExePatch::NoBackup);
    }
    let (a, b) = (std::fs::metadata(exe)?.len(), std::fs::metadata(bak)?.len());
    if a != b {
        return Ok(ExePatch::Replaced);
    }
    Ok(if files_equal(exe, bak)? { ExePatch::Unpatched } else { ExePatch::Patched })
}

fn files_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let na = read_full(&mut fa, &mut ba)?;
        let nb = read_full(&mut fb, &mut bb)?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallRootStatus {
    pub player: ExePatch,
    pub mim: ExePatch,
    /// `bst.feature.rooting`
    pub feature_rooting: bool,
    /// `bluestacks.conf` has the read-only attribute ("root persistence").
    pub conf_locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceRootStatus {
    /// `bst.instance.<vm>.enable_root_access`
    pub enable_root_access: bool,
    /// `Data.vhdx.suroot.json` present (guest su patched for all apps).
    pub su_patched: bool,
}

pub fn install_status(install: &Install, conf: &BlueStacksConf) -> InstallRootStatus {
    let mim = install.install_dir.join("HD-MultiInstanceManager.exe");
    InstallRootStatus {
        player: exe_patch_state(&install.hd_player()).unwrap_or(ExePatch::NoBackup),
        mim: exe_patch_state(&mim).unwrap_or(ExePatch::NoBackup),
        feature_rooting: conf.get("bst.feature.rooting") == Some("1"),
        conf_locked: std::fs::metadata(install.conf_path()).map(|m| m.permissions().readonly()).unwrap_or(false),
    }
}

pub fn instance_status(install: &Install, conf: &BlueStacksConf, vm: &str) -> InstanceRootStatus {
    InstanceRootStatus {
        enable_root_access: conf.instance_value(vm, "enable_root_access") == Some("1"),
        su_patched: install.vm_data_dir(vm).join(SUROOT_SIDECAR).is_file(),
    }
}


// --- write actions (patch mode): root / unroot, ported from BlueStacks-Root-GUI (GPL-3.0). ---
// Credit: RobThePCGuy/BlueStacks-Root-GUI. These deliberately override the read-only policy of doc 12
// (write `enable_root_access` / `bst.feature.rooting`, patch the exes, edit `Data.vhdx`) — each is backed
// up and reversible. BlueStacks must be fully closed; the target instance must be stopped.

/// Disk holding the live `/system/xbin/su` on 5.22.150.1014+ (writable `Data.vhdx`, bind-mounted at
/// `/system/xbin`); falls back to the legacy `Root.vhd`. `su` only appears after the instance's first boot.
pub fn su_disk(install: &Install, vm: &str) -> Option<std::path::PathBuf> {
    let dir = install.vm_data_dir(vm);
    let vhdx = dir.join("Data.vhdx");
    if vhdx.is_file() {
        return Some(vhdx);
    }
    let vhd = dir.join("Root.vhd");
    vhd.is_file().then_some(vhd)
}

/// Patch `HD-Player.exe` (UNLOCK_PLAYER + DISK_INTEGRITY_CALL) and `HD-MultiInstanceManager.exe`
/// (ROOT_RESET_NOP). Originals are backed up to `*.prepatch.bak`. Returns status lines.
pub fn patch_engine(install: &Install, mut log: impl FnMut(&str)) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let player = install.hd_player();
    if player.is_file() {
        let changed = patch_exe::patch_file(&player, &[&patch_exe::UNLOCK_PLAYER, &patch_exe::DISK_INTEGRITY_CALL])?;
        let line = format!("HD-Player.exe: {}", if changed { "patched" } else { "unchanged" });
        log(&line);
        out.push(line);
    } else {
        return Err("HD-Player.exe not found".into());
    }
    let mim = install.install_dir.join("HD-MultiInstanceManager.exe");
    if mim.is_file() {
        let changed = patch_exe::patch_file(&mim, &[&patch_exe::ROOT_RESET_NOP])?;
        let line = format!("HD-MultiInstanceManager.exe: {}", if changed { "patched" } else { "unchanged" });
        log(&line);
        out.push(line);
    }
    Ok(out)
}

/// Restore `HD-Player.exe` and `HD-MultiInstanceManager.exe` from their `*.prepatch.bak` backups.
pub fn unpatch_engine(install: &Install, mut log: impl FnMut(&str)) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for name in ["HD-Player.exe", "HD-MultiInstanceManager.exe"] {
        let exe = install.install_dir.join(name);
        if exe.is_file() {
            let restored = patch_exe::restore_file(&exe)?;
            let line = format!("{name}: {}", if restored { "restored" } else { "no backup" });
            log(&line);
            out.push(line);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_states() {
        let d = std::env::temp_dir().join(format!("bstr-root-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("HD-Player.exe");
        let bak = d.join("HD-Player.exe.prepatch.bak");
        std::fs::write(&exe, b"abcdef").unwrap();
        assert_eq!(exe_patch_state(&exe).unwrap(), ExePatch::NoBackup);
        std::fs::write(&bak, b"abcdef").unwrap();
        assert_eq!(exe_patch_state(&exe).unwrap(), ExePatch::Unpatched);
        std::fs::write(&exe, b"abcxef").unwrap();
        assert_eq!(exe_patch_state(&exe).unwrap(), ExePatch::Patched);
        std::fs::write(&exe, b"abcdefg").unwrap();
        assert_eq!(exe_patch_state(&exe).unwrap(), ExePatch::Replaced);
        let _ = std::fs::remove_dir_all(&d);
    }
}
