//! HTTP API (`BST.Engine › WebServer`, spec `re/docs/05-web-api.md`).
//!
//! `GET /api/<vm>/?apiKey=<key>&command=<Command>&param1=<p1>&param2=<p2>` → `[{"name":…,"result":"True|False"}]`.
//! Prefixes: `All`, `AllRunning`, `Main` and every instance name, as in 6.9.2.
//!
//! Differences from 6.9.2 (doc 09): the command group is decided by the backend (always BlueStacks here) instead of
//! the primary VM's name (bug 5); every request runs on its own thread (bug 8); the query string is decoded once
//! (bug 7); listeners are not per-prefix `HttpListener`s but one socket that routes by path.

use crate::Engine;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct WebConfig {
    pub address: String,
    pub port: u16,
    pub key: String,
}

impl Default for WebConfig {
    /// 6.9.2 `Settings` defaults.
    fn default() -> Self {
        Self { address: "127.0.0.1".into(), port: 8888, key: "key".into() }
    }
}

impl WebConfig {
    /// Settings → link text (`LinkTitle`): `http://<addr>:<port>/api/<primary>/`.
    pub fn link(&self, vm: &str) -> String {
        format!("http://{}:{}/api/{vm}/", self.address, self.port)
    }
}

/// Running server: the prefix list is refreshed by `command=Reload`.
pub struct WebServer {
    pub config: WebConfig,
    prefixes: Arc<Mutex<Vec<String>>>,
}

/// Commands known to 6.9.2 (`CommandAny`, `CommandBstk`, `CommandMemu`, `CommandBstkMemu`, `CommandMemuLdplayer`).
const ANY: [&str; 4] = ["StartVM", "StopVM", "CreateVM", "DeleteVM"];
const BSTK: [&str; 12] = [
    "BstkPremiumEnable",
    "BstkPremiumDisable",
    "BstkPromoEnable",
    "BstkPromoDisable",
    "BstkRootLock",
    "BstkRootUnlock",
    "BstkRootPatch",
    "BstkRootUnPatch",
    "BstkRootInstallSuperSu",
    "BstkRootUpdateSuperSu",
    "DriveCompress",
    "DriveZeroFill",
];
const MEMU: [&str; 1] = ["DeviceSetWiFiName"];
const BSTK_MEMU: [&str; 3] = ["DeviceSetIMEI", "DeviceSetAndroidId", "DeviceSetGps"];
const MEMU_LD: [&str; 3] = ["DeviceSetIMSI", "DeviceSetSimSerial", "DeviceSetPhoneNumber"];

fn prefixes_of(engine: &Engine) -> Vec<String> {
    let mut v: Vec<String> = ["All", "AllRunning", "Main"].iter().map(|s| s.to_string()).collect();
    v.extend(engine.rows().into_iter().map(|r| r.name));
    v
}

impl Engine {
    /// Settings → *Start HTTP Server* (`RunAll`). Binding fails if the port is taken.
    pub fn start_web_server(&self, config: WebConfig) -> std::io::Result<WebServer> {
        let listener = TcpListener::bind((config.address.as_str(), config.port))?;
        let prefixes = Arc::new(Mutex::new(prefixes_of(self)));
        let (e, p, c) = (self.clone(), prefixes.clone(), config.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (e, p, c) = (e.clone(), p.clone(), c.clone());
                std::thread::spawn(move || {
                    let _ = handle(&e, &p, &c, stream);
                });
            }
        });
        self.log(format!("WebServer.Run:http://{}:{}/api/:True", config.address, config.port));
        Ok(WebServer { config, prefixes })
    }
}

impl WebServer {
    pub fn prefixes(&self) -> Vec<String> {
        self.prefixes.lock().unwrap().clone()
    }
}

fn handle(e: &Engine, prefixes: &Mutex<Vec<String>>, cfg: &WebConfig, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    // drain headers
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
    }
    let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let (status, ctype, body) = respond(e, prefixes, cfg, &target);
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

/// Route one request target (`/api/<name>/?query`) → (status line, content type, body).
pub fn respond(e: &Engine, prefixes: &Mutex<Vec<String>>, cfg: &WebConfig, target: &str) -> (&'static str, &'static str, String) {
    const JSON: &str = "application/json; charset=utf-8";
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = url_decode(path);
    let Some(name) = route(&prefixes.lock().unwrap(), &path) else {
        return ("404 Not Found", "text/plain", "Not Found".into());
    };
    let q = parse_query(query);
    let get = |k: &str| q.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str()).unwrap_or("");
    if name == "All" || name == "AllRunning" {
        return ("200 OK", JSON, info(&name, "error", "not implemented yet"));
    }
    if !cfg.key.is_empty() && get("apiKey") != cfg.key {
        return ("200 OK", JSON, info(&name, "error", "apiKey Error"));
    }
    let command = get("command");
    if command.eq_ignore_ascii_case("Reload") {
        let ok = e.load().is_ok();
        *prefixes.lock().unwrap() = prefixes_of(e);
        return ("200 OK", JSON, info("Reload", "result", if ok { "true" } else { "false" }));
    }
    let known = |list: &[&'static str]| list.iter().copied().find(|c| c.eq_ignore_ascii_case(command));
    // BlueStacks backend: CommandAny, CommandBstk and CommandBstkMemu are allowed; MEmu/LDPlayer groups are not.
    let Some(cmd) = known(&ANY).or_else(|| known(&BSTK)).or_else(|| known(&BSTK_MEMU)) else {
        return ("200 OK", "text/html; charset=utf-8", help(cfg, &name));
    };
    let (p1, p2) = (get("param1").to_owned(), get("param2").to_owned());
    let ok = e.row(&name).is_some()
        && match cmd {
            "StartVM" => e.start_vm(&name),
            "StopVM" => e.stop_vm(&name),
            "DriveCompress" => e.compact_data_disk(&name).is_ok(),
            "DriveZeroFill" => e.zero_fill(&name),
            "DeviceSetIMEI" => e.set_imei(&name, &p1),
            "DeviceSetAndroidId" => e.set_android_id(&name, &p1),
            "DeviceSetGps" => e.set_gps(&name, &p1, &p2),
            // CreateVM/DeleteVM: no HD-VmManager on 5.22; Bstk* root/premium/promo: not ported.
            _ => false,
        };
    ("200 OK", JSON, info(&name, "result", if ok { "True" } else { "False" }))
}

/// `HttpListener` prefix match: `/api/<name>/…`, case-insensitive; returns the registered spelling.
fn route(prefixes: &[String], path: &str) -> Option<String> {
    let rest = path.strip_prefix("/api/").or_else(|| path.strip_prefix("/API/"))?;
    let (name, _) = rest.split_once('/')?;
    prefixes.iter().find(|p| p.eq_ignore_ascii_case(name)).cloned()
}

fn info(name: &str, key: &str, value: &str) -> String {
    format!("[{{\"name\":\"{}\",\"{key}\":\"{}\"}}]", json_escape(name), json_escape(value))
}

fn json_escape(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .collect()
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&').filter(|s| !s.is_empty()).map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (url_decode(k), url_decode(v))
    }).collect()
}

pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn help(cfg: &WebConfig, vm: &str) -> String {
    let group = |title: &str, list: &[&str], note: &str| {
        format!("<h3>{title}</h3><p>{}</p><p><i>{note}</i></p>", list.join(", "))
    };
    let ex = format!("{}?apiKey={}&amp;command=StartVM", cfg.link(vm), cfg.key);
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>BSTweaker Reborn API</title></head><body>\
         <h2>BSTweaker Reborn HTTP API</h2>\
         <p>GET /api/&lt;instance&gt;/?apiKey=&lt;key&gt;&amp;command=&lt;Command&gt;&amp;param1=&lt;p1&gt;&amp;param2=&lt;p2&gt;</p>\
         {}{}{}{}{}<h3>Reload</h3><p>reloads the instance list and the listeners</p>\
         <h3>Example</h3><p><a href=\"{ex}\">{ex}</a></p></body></html>",
        group("Any emulator", &ANY, "CreateVM (param1 = version, param2 = arch), DeleteVM (param1 = name): not available on BlueStacks 5"),
        group("BlueStacks", &BSTK, "only DriveCompress and DriveZeroFill are available in this version"),
        group("BlueStacks / MEmu", &BSTK_MEMU, "DeviceSetIMEI, DeviceSetAndroidId: param1 = value; DeviceSetGps: param1 = latitude, param2 = longitude"),
        group("MEmu", &MEMU, "not available for BlueStacks"),
        group("MEmu / LDPlayer", &MEMU_LD, "not available for BlueStacks"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode() {
        assert_eq!(url_decode("a%20b+c%2Fd"), "a b c/d");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("%zz"), "%zz");
        let q = parse_query("apiKey=key&command=DeviceSetGps&param1=55.7&param2=-37.6");
        assert_eq!(q[1], ("command".into(), "DeviceSetGps".into()));
        assert_eq!(q[3].1, "-37.6");
    }

    #[test]
    fn routing() {
        let p = vec!["All".to_string(), "Main".into(), "Rvc64".into()];
        assert_eq!(route(&p, "/api/rvc64/").as_deref(), Some("Rvc64"));
        assert_eq!(route(&p, "/api/Rvc64/x").as_deref(), Some("Rvc64"));
        assert_eq!(route(&p, "/api/Rvc64"), None);
        assert_eq!(route(&p, "/api/Pie64/"), None);
        assert_eq!(info("a\"b", "result", "True"), "[{\"name\":\"a\\\"b\",\"result\":\"True\"}]");
    }
}
