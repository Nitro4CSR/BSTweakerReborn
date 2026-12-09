//! `bluestacks.conf` reader/writer (BlueStacks 5).
//!
//! Format: one `key="value"` per line. 6.9.2 rewrote the whole file from a dictionary on every
//! change (losing order and truncating values containing `=`, doc 09 bug 4). This editor keeps every
//! line byte-for-byte and only rewrites the lines it changes; new keys are appended.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// `key="value"` — `value` is stored unquoted.
    Kv { key: String, value: String, raw: String, dirty: bool },
    Other(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlueStacksConf {
    lines: Vec<Line>,
    newline: &'static str,
    trailing_newline: bool,
    path: Option<PathBuf>,
}

fn unquote(v: &str) -> &str {
    let v = v.strip_prefix('"').unwrap_or(v);
    v.strip_suffix('"').unwrap_or(v)
}

impl BlueStacksConf {
    pub fn parse(text: &str) -> Self {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_newline = text.ends_with('\n');
        let body = text.strip_suffix(newline).unwrap_or(text);
        let lines = if body.is_empty() {
            Vec::new()
        } else {
            body.split(newline)
                .map(|raw| match raw.split_once('=') {
                    Some((k, v)) if !k.is_empty() => Line::Kv {
                        key: k.to_owned(),
                        value: unquote(v).to_owned(),
                        raw: raw.to_owned(),
                        dirty: false,
                    },
                    _ => Line::Other(raw.to_owned()),
                })
                .collect()
        };
        Self { lines, newline, trailing_newline, path: None }
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let bytes = fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut conf = Self::parse(text);
        conf.path = Some(path.to_owned());
        Ok(conf)
    }

    /// Writes back to the file it was loaded from (UTF-8, no BOM, original line endings).
    ///
    /// Atomic (temp file + rename) and lock-aware: BlueStacks-Root-GUI's "root persistence" sets the
    /// conf **read-only** so BlueStacks cannot revert the root keys. We clear the bit only for our own
    /// write and restore it afterwards (same as that tool does). Sharing violations (AV, indexer,
    /// BlueStacks briefly holding the file) are retried 5× with linear back-off.
    pub fn save(&self) -> io::Result<()> {
        let path = self.path.as_ref().ok_or_else(|| io::Error::other("conf was not loaded from a file"))?;
        save_atomic(path, self.to_text().as_bytes())
    }

    pub fn is_dirty(&self) -> bool {
        self.lines.iter().any(|l| matches!(l, Line::Kv { dirty: true, .. }))
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push_str(self.newline);
            }
            match l {
                Line::Kv { key, value, raw, dirty } => {
                    if *dirty {
                        out.push_str(&format!("{key}=\"{value}\""));
                    } else {
                        out.push_str(raw);
                    }
                }
                Line::Other(raw) => out.push_str(raw),
            }
        }
        if self.trailing_newline {
            out.push_str(self.newline);
        }
        out
    }

    /// Last occurrence wins (6.9.2 used a dictionary, so later duplicates overwrote earlier ones).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().rev().find_map(|l| match l {
            Line::Kv { key: k, value, .. } if k == key => Some(value.as_str()),
            _ => None,
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let mut found = false;
        for l in self.lines.iter_mut() {
            if let Line::Kv { key: k, value: v, dirty, .. } = l {
                if k == key {
                    found = true;
                    if v != value {
                        *v = value.to_owned();
                        *dirty = true;
                    }
                }
            }
        }
        if !found {
            self.lines.push(Line::Kv { key: key.to_owned(), value: value.to_owned(), raw: String::new(), dirty: true });
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|l| match l {
            Line::Kv { key, .. } => Some(key.as_str()),
            _ => None,
        })
    }

    /// Instance names: every key `bst.instance.<name>.android_id`, in file order (6.9.2 `GetVmList`).
    pub fn instance_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for k in self.keys() {
            if let Some(rest) = k.strip_prefix("bst.instance.") {
                if let Some(name) = rest.strip_suffix(".android_id") {
                    if !names.iter().any(|n| n == name) {
                        names.push(name.to_owned());
                    }
                }
            }
        }
        names
    }

    pub fn instance_value(&self, vm: &str, key: &str) -> Option<&str> {
        self.get(&format!("bst.instance.{vm}.{key}"))
    }
}

fn retry<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut last = None;
    for attempt in 1..=5u64 {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100 * attempt));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("retry")))
}

fn set_readonly(path: &Path, ro: bool) -> io::Result<()> {
    let mut p = fs::metadata(path)?.permissions();
    if p.readonly() != ro {
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(ro);
        fs::set_permissions(path, p)?;
    }
    Ok(())
}

/// Write `data` to `path` via `<path>.tmp` + rename, preserving a read-only attribute.
pub fn save_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let was_ro = fs::metadata(path).map(|m| m.permissions().readonly()).unwrap_or(false);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    let res = (|| {
        if was_ro {
            set_readonly(path, false)?;
        }
        retry(|| fs::rename(&tmp, path))
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    if was_ro {
        let _ = set_readonly(path, true);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_keeps_readonly_lock() {
        let dir = std::env::temp_dir().join(format!("bst-conf-ro-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bluestacks.conf");
        fs::write(&p, "a=\"1\"\n").unwrap();
        set_readonly(&p, true).unwrap();
        let mut c = BlueStacksConf::load(&p).unwrap();
        c.set("a", "2");
        c.save().unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "a=\"2\"\n");
        assert!(fs::metadata(&p).unwrap().permissions().readonly(), "lock restored");
        assert!(!dir.join("bluestacks.conf.tmp").exists());
        set_readonly(&p, false).unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    const SAMPLE: &str = "bst.enable_adb_access=\"0\"\r\nbst.instance.Rvc64.android_id=\"2c82\"\r\nbst.instance.Rvc64.display_name=\"#1 MEGA=NSB\"\r\nbst.instance.Rvc64_1.android_id=\"18cc\"\r\nbst.instance.Rvc64_1.status.adb_port=\"5565\"\r\n";

    #[test]
    fn roundtrip_is_byte_exact() {
        let c = BlueStacksConf::parse(SAMPLE);
        assert_eq!(c.to_text(), SAMPLE);
        assert!(!c.is_dirty());
    }

    #[test]
    fn values_with_equals_are_kept() {
        let c = BlueStacksConf::parse(SAMPLE);
        assert_eq!(c.instance_value("Rvc64", "display_name"), Some("#1 MEGA=NSB"));
    }

    #[test]
    fn set_rewrites_only_that_line() {
        let mut c = BlueStacksConf::parse(SAMPLE);
        c.set("bst.enable_adb_access", "1");
        c.set("bst.new_key", "x");
        assert!(c.is_dirty());
        let expect = SAMPLE.replacen("bst.enable_adb_access=\"0\"", "bst.enable_adb_access=\"1\"", 1) + "bst.new_key=\"x\"\r\n";
        assert_eq!(c.to_text(), expect);
    }

    #[test]
    fn setting_same_value_is_not_dirty() {
        let mut c = BlueStacksConf::parse(SAMPLE);
        c.set("bst.instance.Rvc64_1.status.adb_port", "5565");
        assert!(!c.is_dirty());
    }

    #[test]
    fn instances_in_file_order() {
        let c = BlueStacksConf::parse(SAMPLE);
        assert_eq!(c.instance_names(), vec!["Rvc64", "Rvc64_1"]);
    }

    #[test]
    fn lf_and_no_trailing_newline() {
        let t = "a=\"1\"\nb=\"2\"";
        assert_eq!(BlueStacksConf::parse(t).to_text(), t);
    }
}
