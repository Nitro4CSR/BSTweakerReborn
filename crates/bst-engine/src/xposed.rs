//! Xposed for Nougat 7.1 instances, ported from 6.9.2 `BlueStacksVMXposed` (`BST.VmBlueStacksBase`).
//!
//! * **Patch / UnPatch** flip one byte in the guest's compiled boot image so the Xposed-modified framework
//!   is accepted. 6.9.2 hex-dumps the whole `boot.oat` over adb, regex-replaces, and writes it back; we do
//!   the same effect without the ~19 MB hex round-trip: copy `boot.oat` to the shared folder, find the site
//!   in Rust, and flip the single byte in place with `dd … conv=notrunc`. Pattern (6.9.2
//!   `(69.{6}21.{2}d8.{4})(ff|9c)(3d)` over the hex string): bytes `69 ?? ?? ?? 21 ?? d8 ?? ?? <b> 3d`, where
//!   `<b>` is `ff` (not patched) or `9c` (patched). Self-contained — no external assets.
//! * **Install / Flash** need rovo89's Xposed assets, which are **not bundled** (third-party binaries). They
//!   are loaded at runtime from a `Utils\` folder beside the exe, exactly as 6.9.2 shipped them; absent, the
//!   action reports which file to drop in. These two are implemented but untested (no assets here).
//!
//! Requires a running, rooted (`enable_root_access`) Nougat instance. Credit for the method: BSTweaker 6.9.2.

use crate::Engine;
use bst_bluestacks::Instance;
use bst_core::SharedFolder;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The two boot images; the 64-bit one is absent on 32-bit instances.
const BOOT_OATS: [&str; 2] =
    ["/data/dalvik-cache/x86/system@framework@boot.oat", "/data/dalvik-cache/x86_64/system@framework@boot.oat"];
const APPMART: &str = "com.bluestacks.appmart";
const NOT_PATCHED: u8 = 0xff;
const PATCHED: u8 = 0x9c;
const XPOSED_INSTALLER_PKG: &str = "de.robv.android.xposed.installer";
const XI_NAME: &str = "XposedInstaller_3.1.5.apk";
/// Xposed Installer 3.1.5 is GPL-3.0 and archived on F-Droid (versionCode 43). Editable if the archive moves.
const XI_URL: &str = "https://f-droid.org/archive/de.robv.android.xposed.installer_43.apk";
/// SHA-256 of the reference copy that ships in BSTweaker 6's `Utils` (a different mirror may differ).
const XI_SHA256: &str = "77c99878691657a6ddc8a98b4dd3487da54c1cf421cbc880e4e32fc50e14fd32";

fn tmp_name() -> String {
    format!(".tmp.bst.{}", bst_android::random::hex(6))
}

/// Byte offsets of the flippable byte for every pattern match in `data`.
fn match_offsets(data: &[u8]) -> Vec<usize> {
    let mut v = Vec::new();
    if data.len() < 11 {
        return v;
    }
    for i in 0..=data.len() - 11 {
        if data[i] == 0x69 && data[i + 4] == 0x21 && data[i + 6] == 0xd8 && data[i + 10] == 0x3d && matches!(data[i + 9], NOT_PATCHED | PATCHED) {
            v.push(i + 9);
        }
    }
    v
}

fn shared_paths(engine: &Engine) -> Result<(PathBuf, &'static str), String> {
    let win = engine
        .backend()
        .install
        .shared_folder_windows(SharedFolder::BstSharedFolder)
        .ok_or("no Windows shared folder")?;
    let android = bst_bluestacks::Install::shared_folder_android(SharedFolder::BstSharedFolder).ok_or("no Android shared folder")?;
    Ok((win, android))
}

/// Patch or un-patch one boot image. Returns `Ok(true)` when it ends in the wanted state (including a no-op
/// when it already was). `Ok(false)` only when the pattern is absent (not a patchable image).
fn patch_one(inst: &Instance, win_dir: &Path, android_dir: &str, oat: &str, want_patched: bool, mut log: impl FnMut(&str)) -> Result<bool, String> {
    let tmp = tmp_name();
    let win = win_dir.join(&tmp);
    let android = format!("{android_dir}/{tmp}");
    let t = Some(Duration::from_secs(60));
    // copy the live boot image into the shared folder so we can read it on Windows
    let out = inst
        .run_root_script(&format!("cp '{oat}' '{android}' && chmod 666 '{android}' && echo ok"), t)
        .map_err(|e| e.to_string())?;
    if !out.contains("ok") {
        return Err(format!("{oat}: copy to shared folder failed"));
    }
    let data = std::fs::read(&win).map_err(|e| format!("read {}: {e}", win.display()))?;
    let _ = std::fs::remove_file(&win);
    let offsets = match_offsets(&data);
    if offsets.is_empty() {
        return Ok(false);
    }
    let target = if want_patched { PATCHED } else { NOT_PATCHED };
    let todo: Vec<usize> = offsets.iter().copied().filter(|&o| data[o] != target).collect();
    if todo.is_empty() {
        log(&format!("{oat}: already {}", if want_patched { "patched" } else { "un-patched" }));
        return Ok(true);
    }
    for off in &todo {
        let cmd = format!(
            "printf '\\x{target:02x}' | dd of='{oat}' bs=1 seek={off} count=1 conv=notrunc 2>/dev/null; \
             got=$(dd if='{oat}' bs=1 skip={off} count=1 2>/dev/null | xxd -p); echo got=$got"
        );
        let out = inst.run_root_script(&cmd, t).map_err(|e| e.to_string())?;
        if !out.contains(&format!("got={target:02x}")) {
            return Err(format!("{oat}: byte at {off} did not take (got {})", out.trim()));
        }
    }
    // 6.9.2 restores mode/owner after the write
    let _ = inst.run_root_script(&format!("chmod 644 '{oat}'; chown 0.0 '{oat}'"), t);
    log(&format!("{oat}: {} {} byte(s) at {:x?}", if want_patched { "patched" } else { "un-patched" }, todo.len(), todo));
    Ok(true)
}

impl Engine {
    /// Root tab → Xposed *Patch* / *UnPatch* (Nougat 7.1). `on` = patch. Patches every boot image present
    /// (x86, and x86_64 on 64-bit instances). Instance must be running, connected and rooted.
    pub fn xposed_patch(&self, name: &str, on: bool, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        let (win_dir, android_dir) = shared_paths(self)?;
        let mut out = Err("busy".to_owned());
        self.with_busy(name, if on { "Xposed.Patch" } else { "Xposed.UnPatch" }, |i| {
            out = (|| -> Result<Vec<String>, String> {
                if !self.row(name).map(|r| r.is_connected).unwrap_or(false) {
                    return Err(format!("{name} is not connected (start it and enable root first)"));
                }
                // 6.9.2 hides/shows the BlueStacks appmart around the patch; harmless if absent.
                let _ = i.run_root_script(&format!("pm {} {APPMART}", if on { "hide" } else { "unhide" }), Some(Duration::from_secs(20)));
                let mut lines = Vec::new();
                let mut patched_any = false;
                for oat in BOOT_OATS {
                    // skip a boot image that is not present (32-bit instance has no x86_64)
                    let exists = i
                        .run_root_script(&format!("[ -f '{oat}' ] && echo yes"), Some(Duration::from_secs(15)))
                        .map(|o| o.contains("yes"))
                        .unwrap_or(false);
                    if !exists {
                        continue;
                    }
                    progress(oat);
                    match patch_one(i, &win_dir, android_dir, oat, on, |m| {
                        progress(m);
                        lines.push(m.to_owned());
                    })? {
                        true => patched_any = true,
                        false => lines.push(format!("{oat}: no Xposed pattern (unexpected for Nougat)")),
                    }
                }
                if !patched_any {
                    return Err("no patchable boot image found (is this a Nougat 7.1 instance?)".into());
                }
                lines.push("reboot the instance for the change to take effect".into());
                Ok(lines)
            })();
            out.is_ok()
        });
        out
    }

    /// Root tab → Xposed *Install*: install the Xposed Installer apk from `Utils\XposedInstaller_3.1.5.apk`.
    pub fn xposed_install(&self, name: &str, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        let apk = ensure_installer_apk(&mut progress)?;
        let (win_dir, android_dir) = shared_paths(self)?;
        let mut out = Err("busy".to_owned());
        self.with_busy(name, "Xposed.Install", |i| {
            out = (|| -> Result<Vec<String>, String> {
                let tmp = tmp_name();
                let win = win_dir.join(&tmp);
                let guest_tmp = format!("/data/local/tmp/{tmp}");
                std::fs::copy(&apk, &win).map_err(|e| format!("stage apk: {e}"))?;
                let t = Some(Duration::from_secs(120));
                let _ = i.run_root_script(&format!("mkdir -p /data/local/tmp; cp '{android_dir}/{tmp}' '{guest_tmp}'"), t);
                let _ = std::fs::remove_file(&win);
                progress("uninstalling old Xposed Installer");
                let _ = i.run_root_script(&format!("pm uninstall {XPOSED_INSTALLER_PKG}"), t);
                progress("installing Xposed Installer");
                let res = i.run_root_script(&format!("pm install -r '{guest_tmp}'"), t).map_err(|e| e.to_string())?;
                let _ = i.run_root_script(&format!("rm -f '{guest_tmp}'"), t);
                if res.contains("Success") {
                    Ok(vec!["Xposed Installer installed".into()])
                } else {
                    Err(format!("pm install failed: {}", res.trim()))
                }
            })();
            out.is_ok()
        });
        out
    }

    /// Root tab → Xposed *Flash*: extract the SDK25 Xposed framework zip into the shared folder and run its
    /// `flash-script.sh` in the guest. Picks the x86 or x86_64 zip by the instance's architecture.
    pub fn xposed_flash(&self, name: &str, want64: bool, mut progress: impl FnMut(&str)) -> Result<Vec<String>, String> {
        let zip = utils_file(if want64 { "xposed-v89-sdk25-x86_64.zip" } else { "xposed-v89-sdk25-x86.zip" })?;
        let (win_dir, android_dir) = shared_paths(self)?;
        let mut out = Err("busy".to_owned());
        self.with_busy(name, "Xposed.Flash", |i| {
            out = (|| -> Result<Vec<String>, String> {
                let tmp = tmp_name();
                let win = win_dir.join(&tmp);
                std::fs::create_dir_all(&win).map_err(|e| format!("mk shared dir: {e}"))?;
                progress("extracting Xposed framework");
                unzip_into(&zip, &win)?;
                let android = format!("{android_dir}/{tmp}");
                progress("flashing (flash-script.sh)");
                let res = i
                    .run_as_user(&format!("cd '{android}';pwd;/system/xbin/bstk/su 0 sh flash-script.sh"))
                    .map_err(|e| e.to_string())?;
                let _ = std::fs::remove_dir_all(&win);
                if res.trim_end().ends_with("Done") {
                    Ok(vec!["Xposed framework flashed — reboot the instance".into()])
                } else {
                    Err(format!("flash-script.sh did not finish (tail: {})", res.lines().next_back().unwrap_or("").trim()))
                }
            })();
            out.is_ok()
        });
        out
    }
}

/// `Utils\` beside the running exe (6.9.2 `AppDomain.BaseDirectory\Utils`).
/// Pre-fetch the Xposed Installer apk into `Utils\` (CLI `fetch-assets`). The framework zips have no stable
/// source and don't work on 5.22, so they stay a manual drop.
pub fn fetch_installer(mut progress: impl FnMut(&str)) -> Result<PathBuf, String> {
    ensure_installer_apk(&mut progress)
}

fn utils_dir() -> Result<PathBuf, String> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("Utils"))).ok_or_else(|| "cannot locate exe".to_owned())
}

/// Return the Xposed Installer apk from `Utils\`, downloading it from F-Droid (GPL) if missing. A supplied
/// file is checked against the reference SHA-256 (informational); a downloaded one is validated as a real APK.
fn ensure_installer_apk(progress: &mut impl FnMut(&str)) -> Result<PathBuf, String> {
    let dir = utils_dir()?;
    let p = dir.join(XI_NAME);
    if p.is_file() {
        if let Ok(b) = std::fs::read(&p) {
            let h = bst_bluestacks::patch_exe::sha256_hex(&b);
            progress(if h == XI_SHA256 { "XposedInstaller: using Utils copy (sha256 verified)" } else { "XposedInstaller: using Utils copy (sha256 differs from reference build)" });
        }
        return Ok(p);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    progress("XposedInstaller not in Utils; downloading from F-Droid...");
    let tmp = dir.join(format!("{XI_NAME}.part"));
    let _ = std::fs::remove_file(&tmp);
    curl_download(XI_URL, &tmp)?;
    let bytes = std::fs::read(&tmp).map_err(|e| format!("read download: {e}"))?;
    if !is_apk(&bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("downloaded file is not a valid APK (F-Droid archive may have moved). Put {XI_NAME} in {} manually.", dir.display()));
    }
    let h = bst_bluestacks::patch_exe::sha256_hex(&bytes);
    progress(if h == XI_SHA256 { "downloaded XposedInstaller (sha256 verified)" } else { "downloaded XposedInstaller (valid APK; sha256 differs from the BSTweaker reference build)" });
    std::fs::rename(&tmp, &p).map_err(|e| format!("save apk: {e}"))?;
    Ok(p)
}

/// Download `url` to `dest` with Windows' bundled `curl.exe` (no extra dependency).
fn curl_download(url: &str, dest: &Path) -> Result<(), String> {
    let status = std::process::Command::new("curl")
        .args(["-fL", "--retry", "2", "--connect-timeout", "20", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .map_err(|e| format!("curl: {e} (is curl.exe on PATH? Windows 10+ ships it)"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("download failed ({status}): {url}"))
    }
}

/// Sniff an Android APK: ZIP local-file header + an `AndroidManifest.xml` entry.
fn is_apk(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") && bytes.windows(19).any(|w| w == b"AndroidManifest.xml")
}

/// `Utils\<name>` beside the running exe (6.9.2 `AppDomain.BaseDirectory\Utils`). Third-party Xposed assets
/// are not bundled; this returns a clear error naming the file to add.
fn utils_file(name: &str) -> Result<PathBuf, String> {
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("Utils"))).ok_or("cannot locate exe")?;
    let p = dir.join(name);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("missing {} — place rovo89's {name} in the Utils folder next to the exe (not bundled: third-party)", p.display()))
    }
}

/// Extract the Xposed flashable zip with Windows' bundled `tar` (bsdtar handles zip); no extra dependency.
fn unzip_into(zip: &Path, dest: &Path) -> Result<(), String> {
    let status = std::process::Command::new("tar")
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(dest)
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("tar failed to extract {}", zip.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_classifies_the_site() {
        // 69 02 3f 05 21 02 d8 01 02 ff 3d  -> offset of the ff is +9
        let mut data = vec![0u8; 32];
        let pat = [0x69, 0x02, 0x3f, 0x05, 0x21, 0x02, 0xd8, 0x01, 0x02, 0xff, 0x3d];
        data[10..21].copy_from_slice(&pat);
        let offs = match_offsets(&data);
        assert_eq!(offs, vec![19]);
        assert_eq!(data[offs[0]], NOT_PATCHED);
        // already patched variant
        data[19] = PATCHED;
        assert_eq!(match_offsets(&data), vec![19]);
        // broken pattern -> no match
        data[16] = 0x00; // the d8
        assert!(match_offsets(&data).is_empty());
    }
}
