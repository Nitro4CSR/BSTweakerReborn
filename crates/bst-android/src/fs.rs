//! Guest file system helpers for the File Manager (6.9.2 `BST.FileEx` / `BST.FileManager`, doc 03 §11).
//!
//! Everything runs as root through one `sh -c` script per operation (6.9.2 elevated only the first command of a
//! chain, bug 27). Listing uses toybox `stat -c` (BusyBox 1.22's `stat` has no `-c`) instead of 6.9.2's
//! `busybox ls -lAn | awk`, which broke on names with repeated spaces.

/// Single-quote for `sh`: `it's` → `'it'\''s'`.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Join an Android directory and a name.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// Parent directory (`/` stays `/`).
pub fn parent(path: &str) -> String {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(i) => p[..i].to_owned(),
    }
}

pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// `ls`-style mode string, e.g. `drwxr-xr-x`.
    pub mode: String,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub mtime: i64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.mode.starts_with('d')
    }
    pub fn is_link(&self) -> bool {
        self.mode.starts_with('l')
    }
    /// Octal permission bits incl. setuid/setgid/sticky, from the mode string.
    pub fn perm_bits(&self) -> u32 {
        mode_bits(&self.mode)
    }
}

pub const LIST_FORMAT: &str = "%A|%u|%g|%s|%Y|%n";

/// Script listing `dir` (one `stat` call; unmatched globs and `.`/`..` are filtered in [`parse_list`]).
pub fn list_script(dir: &str) -> String {
    format!("cd {} && stat -c \"{LIST_FORMAT}\" -- .* * 2>/dev/null", quote(dir))
}

pub fn parse_list(out: &str) -> Vec<Entry> {
    let mut v: Vec<Entry> = out
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(6, '|');
            let mode = f.next()?.to_owned();
            if mode.len() != 10 {
                return None;
            }
            let e = Entry {
                mode,
                uid: f.next()?.parse().ok()?,
                gid: f.next()?.parse().ok()?,
                size: f.next()?.parse().ok()?,
                mtime: f.next()?.parse().ok()?,
                name: f.next()?.to_owned(),
            };
            (e.name != "." && e.name != "..").then_some(e)
        })
        .collect();
    sort_entries(&mut v, |e| (e.is_dir(), e.name.as_str()));
    v
}

/// Directories first, then case-insensitive name (both panels).
pub fn sort_entries<T>(v: &mut [T], key: impl Fn(&T) -> (bool, &str)) {
    v.sort_by(|a, b| {
        let (da, na) = key(a);
        let (db, nb) = key(b);
        db.cmp(&da).then_with(|| na.to_lowercase().cmp(&nb.to_lowercase()))
    });
}

/// `rwxr-xr-x`-style string (9 or 10 chars) → octal bits incl. special bits.
pub fn mode_bits(mode: &str) -> u32 {
    let m: Vec<char> = mode.chars().collect();
    let p = if m.len() == 10 { &m[1..] } else { &m[..] };
    if p.len() != 9 {
        return 0;
    }
    let mut bits = 0;
    for (i, c) in p.iter().enumerate() {
        let shift = 8 - i as u32;
        let set = !matches!(c, '-' | 'S' | 'T');
        if set {
            bits |= 1 << shift;
        }
    }
    if matches!(p[2], 's' | 'S') {
        bits |= 0o4000;
    }
    if matches!(p[5], 's' | 'S') {
        bits |= 0o2000;
    }
    if matches!(p[8], 't' | 'T') {
        bits |= 0o1000;
    }
    bits
}

pub fn mkdir_script(path: &str) -> String {
    format!("mkdir -p {}", quote(path))
}
pub fn touch_script(path: &str) -> String {
    format!("touch {}", quote(path))
}
pub fn remove_script(paths: &[String]) -> String {
    format!("rm -rf {}", paths.iter().map(|p| quote(p)).collect::<Vec<_>>().join(" "))
}
pub fn rename_script(from: &str, to: &str) -> String {
    format!("mv {} {}", quote(from), quote(to))
}
/// Android → Android copy (6.9.2 used `dd` per file; `cp -a` keeps owner/mode/times and handles folders).
pub fn copy_script(from: &str, to_dir: &str, overwrite: bool) -> String {
    let dest = join(to_dir, file_name(from));
    let cp = format!("busybox cp -a {} {}", quote(from), quote(to_dir));
    if overwrite { format!("rm -rf {} ; {cp}", quote(&dest)) } else { format!("[ -e {} ] && echo EXISTS || {cp}", quote(&dest)) }
}
pub fn move_script(from: &str, to_dir: &str, overwrite: bool) -> String {
    let dest = join(to_dir, file_name(from));
    let mv = format!("mv {} {}", quote(from), quote(to_dir));
    if overwrite { format!("rm -rf {} ; {mv}", quote(&dest)) } else { format!("[ -e {} ] && echo EXISTS || {mv}", quote(&dest)) }
}

/// Permissions dialog → script. `no_exec_on_files`: 6.9.2 "Don't set execute (X) on child files".
pub fn chmod_script(path: &str, bits: u32, recursive: bool, no_exec_on_files: bool) -> String {
    let q = quote(path);
    if !recursive {
        return format!("chmod {bits:o} {q}");
    }
    if no_exec_on_files {
        let files = bits & !0o111;
        format!("chmod {bits:o} {q} && busybox find {q} -type d -exec chmod {bits:o} {{}} \\; && busybox find {q} -type f -exec chmod {files:o} {{}} \\;")
    } else {
        format!("chmod -R {bits:o} {q}")
    }
}

pub fn chown_script(path: &str, uid: u32, gid: u32, recursive: bool) -> String {
    format!("chown {}{uid}:{gid} {}", if recursive { "-R " } else { "" }, quote(path))
}

/// Size in KiB of a file or folder (progress polling).
pub fn du_script(path: &str) -> String {
    format!("busybox du -sk {} 2>/dev/null", quote(path))
}

pub fn parse_du_kib(out: &str) -> Option<u64> {
    out.split_whitespace().next()?.parse().ok()
}

/// "Open" (F3/Enter on a file): `.apk` → `pm install -r`, otherwise a VIEW intent with a MIME type from the extension.
pub fn open_script(path: &str) -> String {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    if ext == "apk" {
        return format!("pm install -r {}", quote(path));
    }
    format!("am start -a android.intent.action.VIEW -d {} -t {}", quote(&format!("file://{path}")), mime_of(&ext))
}

pub fn mime_of(ext: &str) -> &'static str {
    match ext {
        "txt" | "log" | "prop" | "cfg" | "conf" | "ini" | "xml" | "json" | "sh" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "html" | "htm" => "text/html",
        _ => "*/*",
    }
}

/// Android AIDs offered in the owner dialog (6.9.2 lists AIDs 0–9999 by name; `android_filesystem_config.h`).
pub const AIDS: &[(u32, &str)] = &[
    (0, "root"),
    (1000, "system"),
    (1001, "radio"),
    (1002, "bluetooth"),
    (1003, "graphics"),
    (1004, "input"),
    (1005, "audio"),
    (1006, "camera"),
    (1007, "log"),
    (1008, "compass"),
    (1009, "mount"),
    (1010, "wifi"),
    (1011, "adb"),
    (1012, "install"),
    (1013, "media"),
    (1014, "dhcp"),
    (1015, "sdcard_rw"),
    (1016, "vpn"),
    (1017, "keystore"),
    (1018, "usb"),
    (1019, "drm"),
    (1020, "mdnsr"),
    (1021, "gps"),
    (1023, "media_rw"),
    (1024, "mtp"),
    (1026, "drmrpc"),
    (1027, "nfc"),
    (1028, "sdcard_r"),
    (1029, "clat"),
    (1030, "loop_radio"),
    (1031, "mediadrm"),
    (1032, "package_info"),
    (1033, "sdcard_pics"),
    (1034, "sdcard_av"),
    (1035, "sdcard_all"),
    (1036, "logd"),
    (1037, "shared_relro"),
    (1041, "audioserver"),
    (1042, "metrics_coll"),
    (1043, "metricsd"),
    (1044, "webserv"),
    (1045, "debuggerd"),
    (1046, "mediacodec"),
    (1047, "cameraserver"),
    (1048, "firewall"),
    (1049, "trunks"),
    (1050, "nvram"),
    (1051, "dns"),
    (1052, "dns_tether"),
    (1053, "webview_zygote"),
    (1054, "vehicle_network"),
    (1055, "media_audio"),
    (1056, "media_video"),
    (1057, "media_image"),
    (1058, "tombstoned"),
    (1059, "media_obb"),
    (1060, "ese"),
    (1061, "ota_update"),
    (1062, "automotive_evs"),
    (1063, "lowpan"),
    (1064, "hsm"),
    (1065, "reserved_disk"),
    (1066, "statsd"),
    (1067, "incidentd"),
    (1068, "secure_element"),
    (1069, "lmkd"),
    (1070, "llkd"),
    (1071, "iorapd"),
    (1072, "gpu_service"),
    (1073, "network_stack"),
    (2000, "shell"),
    (2001, "cache"),
    (2002, "diag"),
    (3001, "net_bt_admin"),
    (3002, "net_bt"),
    (3003, "inet"),
    (3004, "net_raw"),
    (3005, "net_admin"),
    (3006, "net_bw_stats"),
    (3007, "net_bw_acct"),
    (3009, "readproc"),
    (3010, "wakelock"),
    (3011, "uhid"),
    (9997, "everybody"),
    (9998, "misc"),
    (9999, "nobody"),
];

/// `/data/system/packages.list` → `(uid, package)` for uids ≥ 10000 (owner dialog).
pub fn parse_packages_list(out: &str) -> Vec<(u32, String)> {
    let mut v: Vec<(u32, String)> = out
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let pkg = f.next()?;
            let uid: u32 = f.next()?.parse().ok()?;
            (uid >= 10000).then(|| (uid, pkg.to_owned()))
        })
        .collect();
    v.sort();
    v.dedup_by_key(|e| e.0);
    v
}

pub fn uid_name(uid: u32) -> Option<&'static str> {
    AIDS.iter().find(|(u, _)| *u == uid).map(|(_, n)| *n)
}

/// Display name like Android's `ls`: AID name, `u<user>_a<n>` for app uids, else the number.
pub fn uid_display(uid: u32) -> String {
    let (user, app) = (uid / 100_000, uid % 100_000);
    if let Some(n) = uid_name(app).filter(|_| user == 0) {
        return n.to_owned();
    }
    if (10_000..20_000).contains(&app) {
        return format!("u{user}_a{}", app - 10_000);
    }
    uid.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_and_paths() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(join("/", "x"), "/x");
        assert_eq!(join("/sdcard", "x"), "/sdcard/x");
        assert_eq!(parent("/sdcard/Download/"), "/sdcard");
        assert_eq!(parent("/sdcard"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(file_name("/a/b c/"), "b c");
    }

    #[test]
    fn listing() {
        let out = "drwxrwx--x|0|1015|4096|1700000000|.\n\
                   drwxrwx--x|0|1015|4096|1700000000|..\n\
                   -rw-rw----|0|1015|12|1700000001|a  two  spaces.txt\n\
                   drwxrwx--x|0|1015|4096|1700000002|Download\n\
                   lrwxrwxrwx|0|0|11|1700000003|link|with|pipes\n\
                   stat: can't stat '*'\n";
        let v = parse_list(out);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].name, "Download");
        assert!(v[0].is_dir());
        assert_eq!(v[1].name, "a  two  spaces.txt");
        assert_eq!(v[1].size, 12);
        assert_eq!(v[2].name, "link|with|pipes");
        assert!(v[2].is_link());
    }

    #[test]
    fn modes() {
        assert_eq!(mode_bits("drwxr-xr-x"), 0o755);
        assert_eq!(mode_bits("-rwsr-sr-x"), 0o6755);
        assert_eq!(mode_bits("drwxrwxrwt"), 0o1777);
        assert_eq!(mode_bits("-rwSr--r--"), 0o4644);
        assert_eq!(chmod_script("/a b", 0o755, false, false), "chmod 755 '/a b'");
        assert!(chmod_script("/d", 0o755, true, true).contains("-type f -exec chmod 644"));
        assert_eq!(chown_script("/x", 1000, 1015, true), "chown -R 1000:1015 '/x'");
    }

    #[test]
    fn scripts() {
        assert_eq!(copy_script("/a/f", "/b", false), "[ -e '/b/f' ] && echo EXISTS || busybox cp -a '/a/f' '/b'");
        assert!(open_script("/sdcard/x.apk").starts_with("pm install -r"));
        assert!(open_script("/sdcard/p.png").contains("-t image/png"));
        assert_eq!(parse_du_kib("1234\t/x"), Some(1234));
        let p = parse_packages_list("com.a 10023 0 /data\ncom.b 10050 0 /d\nbad\ncom.c 1000 0 /x\n");
        assert_eq!(p, vec![(10023, "com.a".into()), (10050, "com.b".into())]);
        assert_eq!(uid_name(2000), Some("shell"));
        assert_eq!(uid_display(10056), "u0_a56");
        assert_eq!(uid_display(1023), "media_rw");
        assert_eq!(uid_display(1010123), "u10_a123");
        assert_eq!(uid_display(50000), "50000");
    }
}
