//! Localisation with 6.9.2's `Lng\<Language>.resx` files (doc 04 "Localisation").
//!
//! Keys are `<controlName>.<Property>` exactly as in 6.9.2, so the existing community translations keep working:
//! drop them into a `Lng` folder next to the executable. Every call site carries the English text as fallback,
//! so the program needs no resx file to run.

use std::collections::HashMap;
use std::path::PathBuf;

pub const BUILTIN: &str = "English";

#[derive(Default)]
pub struct Lang {
    pub name: String,
    map: HashMap<String, String>,
}

impl Lang {
    pub fn load(name: &str) -> Self {
        let mut l = Self { name: name.into(), map: HashMap::new() };
        if let Some(p) = lng_dir().map(|d| d.join(format!("{name}.resx"))) {
            if let Ok(text) = std::fs::read_to_string(&p) {
                l.map = parse_resx(&text);
            }
        }
        l
    }

    /// Translation of `key`, or `english`.
    pub fn t<'a>(&'a self, key: &str, english: &'a str) -> &'a str {
        self.map.get(key).map(String::as_str).filter(|s| !s.is_empty()).unwrap_or(english)
    }
}

pub fn lng_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|d| d.join("Lng"))
}

/// Language names = `Lng\*.resx` file stems, plus the built-in English.
pub fn available() -> Vec<String> {
    let mut v = vec![BUILTIN.to_owned()];
    if let Some(Ok(rd)) = lng_dir().map(std::fs::read_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("resx")) {
                if let Some(s) = p.file_stem().and_then(|s| s.to_str()) {
                    if !v.iter().any(|x| x == s) {
                        v.push(s.to_owned());
                    }
                }
            }
        }
    }
    v[1..].sort();
    v
}

/// `<data name="k" ...><value>v</value></data>` pairs. Non-string resources (`type=` / `mimetype=`) are skipped.
pub fn parse_resx(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for chunk in text.split("<data ").skip(1) {
        let Some(head_end) = chunk.find('>') else { continue };
        let head = &chunk[..head_end];
        if head.contains("type=") || head.contains("mimetype=") {
            continue;
        }
        let Some(name) = head.split("name=\"").nth(1).and_then(|r| r.split('"').next()) else { continue };
        let body = &chunk[head_end + 1..];
        let Some(v0) = body.find("<value>") else { continue };
        let Some(v1) = body[v0..].find("</value>") else { continue };
        out.insert(unescape(name), unescape(&body[v0 + 7..v0 + v1]));
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resx() {
        let t = r#"<root><data name="Bitmap1" mimetype="application/x-microsoft.net.object.binary.base64"><value>AAA</value></data>
<data name="ceSelectAll.Text" xml:space="preserve">
    <value>Alle auswählen</value>
  </data>
<data name="Static.NotSupport" xml:space="preserve"><value>Version ({0}) &amp; &lt;x&gt;</value></data></root>"#;
        let m = parse_resx(t);
        assert_eq!(m.len(), 2);
        assert_eq!(m["ceSelectAll.Text"], "Alle auswählen");
        assert_eq!(m["Static.NotSupport"], "Version ({0}) & <x>");
        let l = Lang { name: "x".into(), map: m };
        assert_eq!(l.t("ceSelectAll.Text", "Select All"), "Alle auswählen");
        assert_eq!(l.t("missing", "Fallback"), "Fallback");
    }
}
