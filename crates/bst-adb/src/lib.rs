//! ADB smart-socket client (replaces `BST.Helpers.Adb`). Spec: `re/docs/06-adb.md`.
//!
//! Talks directly to the local adb server (BlueStacks' `HD-Adb.exe`) on `127.0.0.1:5037`
//! (or `%ANDROID_ADB_SERVER_PORT%`). Differences to 6.9.2 (documented in doc 06/09):
//! * host-service replies are read as `<len><payload>` instead of "until EOF";
//! * `"shell "` is no longer stripped from inside commands;
//! * the server is stopped with `host:kill` before falling back to killing the process by name.

pub mod server;

use bst_core::AdbState;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub use server::AdbServer;

/// Encode a host request: 4 upper-case hex digits of the UTF-8 length followed by the payload.
pub fn encode_request(payload: &str) -> String {
    format!("{:04X}{}", payload.len(), payload)
}

/// adb server port: `ANDROID_ADB_SERVER_PORT` if 1..65534, else 5037 (6.9.2 `AdbServer` ctor).
pub fn server_port() -> u16 {
    std::env::var("ANDROID_ADB_SERVER_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|p| *p > 0 && *p < 65535)
        .unwrap_or(5037)
}

#[derive(Debug)]
pub enum AdbError {
    Io(io::Error),
    /// Server answered `FAIL` with a message.
    Fail(String),
    Protocol(String),
}

impl std::fmt::Display for AdbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdbError::Io(e) => write!(f, "adb: {e}"),
            AdbError::Fail(m) => write!(f, "adb FAIL: {m}"),
            AdbError::Protocol(m) => write!(f, "adb protocol: {m}"),
        }
    }
}
impl std::error::Error for AdbError {}
impl From<io::Error> for AdbError {
    fn from(e: io::Error) -> Self {
        AdbError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, AdbError>;

/// One connection to the adb server.
pub struct AdbConn {
    s: TcpStream,
}

impl AdbConn {
    pub fn open(port: u16, timeout: Option<Duration>) -> Result<Self> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let s = TcpStream::connect_timeout(&addr, timeout.unwrap_or(Duration::from_secs(2)))?;
        s.set_read_timeout(timeout)?;
        s.set_nodelay(true)?;
        Ok(Self { s })
    }

    fn read_exact_n(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut b = vec![0; n];
        self.s.read_exact(&mut b)?;
        Ok(b)
    }

    fn read_len_payload(&mut self) -> Result<String> {
        let len = self.read_exact_n(4)?;
        let len = std::str::from_utf8(&len)
            .ok()
            .and_then(|h| usize::from_str_radix(h, 16).ok())
            .ok_or_else(|| AdbError::Protocol(format!("bad length {len:?}")))?;
        Ok(String::from_utf8_lossy(&self.read_exact_n(len)?).into_owned())
    }

    /// Send a request and read the 4-byte status. `FAIL` → `AdbError::Fail(message)`.
    pub fn request(&mut self, payload: &str) -> Result<()> {
        self.s.write_all(encode_request(payload).as_bytes())?;
        let st = self.read_exact_n(4)?;
        match &st[..] {
            b"OKAY" => Ok(()),
            b"FAIL" => Err(AdbError::Fail(self.read_len_payload().unwrap_or_default())),
            other => Err(AdbError::Protocol(format!("unexpected status {:?}", String::from_utf8_lossy(other)))),
        }
    }

    /// Host service with a `<len><payload>` reply (`host:version`, `host:connect:…`, `…:get-state`).
    pub fn query(mut self, payload: &str) -> Result<String> {
        self.request(payload)?;
        self.read_len_payload()
    }

    /// Read everything until the server closes the stream (shell output).
    pub fn read_to_end(mut self) -> Result<String> {
        let mut buf = Vec::new();
        self.s.read_to_end(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }
}

/// A device reachable through the local adb server, e.g. `127.0.0.1:5595`.
#[derive(Debug, Clone)]
pub struct AdbDevice {
    pub host: String,
    pub port: u16,
    pub server_port: u16,
}

impl AdbDevice {
    pub fn new(host: &str, port: u16) -> Self {
        Self { host: host.to_owned(), port, server_port: server_port() }
    }

    /// `host:port` serial (6.9.2 `Actions.Host`).
    pub fn serial(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// `host:connect:<serial>` (1 s timeout, as 6.9.2). Returns the server's message
    /// (`connected to …` / `already connected to …` / `failed to connect …`).
    pub fn connect(&self) -> Result<String> {
        AdbConn::open(self.server_port, Some(Duration::from_secs(1)))?.query(&format!("host:connect:{}", self.serial()))
    }

    pub fn disconnect(&self) -> Result<String> {
        AdbConn::open(self.server_port, Some(Duration::from_secs(1)))?.query(&format!("host:disconnect:{}", self.serial()))
    }

    /// `host-serial:<serial>:get-state` with a 1 s timeout; anything unexpected → `Unknown`.
    pub fn state(&self) -> AdbState {
        let r = AdbConn::open(self.server_port, Some(Duration::from_secs(1)))
            .and_then(|c| c.query(&format!("host-serial:{}:get-state", self.serial())));
        match r.as_deref().map(str::trim) {
            Ok("device") => AdbState::Device,
            Ok("offline") => AdbState::Offline,
            _ => AdbState::Unknown,
        }
    }

    /// Default read timeout of [`shell`](Self::shell) when `None` is passed. 6.9.2 had none and
    /// could hang forever on a device that never answers.
    pub const DEFAULT_SHELL_TIMEOUT: Duration = Duration::from_secs(30);

    /// Run `cmd` via the `shell:` service and return stdout+stderr (trimmed, like 6.9.2).
    /// `timeout` = max silence between reads (default [`DEFAULT_SHELL_TIMEOUT`](Self::DEFAULT_SHELL_TIMEOUT)).
    pub fn shell(&self, cmd: &str, timeout: Option<Duration>) -> Result<String> {
        let mut c = AdbConn::open(self.server_port, Some(timeout.unwrap_or(Self::DEFAULT_SHELL_TIMEOUT)))?;
        c.request(&format!("host:transport:{}", self.serial()))?;
        c.request(&format!("shell:{cmd}"))?;
        Ok(c.read_to_end()?.trim().to_owned())
    }

    /// `is_responsive`, else `connect` and test again (6.9.2 monitor reconnect step).
    pub fn ensure_connected(&self) -> bool {
        if self.is_responsive() {
            return true;
        }
        let _ = self.connect();
        self.is_responsive()
    }

    /// 6.9.2 connectivity test: state == device and `echo chk` succeeds.
    pub fn is_responsive(&self) -> bool {
        self.state() == AdbState::Device
            && self.shell("echo chk", Some(Duration::from_secs(5))).map(|o| o == "chk").unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn encodes_like_692() {
        assert_eq!(encode_request("host:version"), "000Chost:version");
    }

    /// Minimal fake adb server: answers get-state with "device" and FAILs anything else.
    #[test]
    fn get_state_and_fail() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                let mut len = [0u8; 4];
                s.read_exact(&mut len).unwrap();
                let n = usize::from_str_radix(std::str::from_utf8(&len).unwrap(), 16).unwrap();
                let mut req = vec![0; n];
                s.read_exact(&mut req).unwrap();
                let req = String::from_utf8(req).unwrap();
                if req.ends_with(":get-state") {
                    s.write_all(b"OKAY0006device").unwrap();
                } else {
                    s.write_all(b"FAIL0004nope").unwrap();
                }
            }
        });
        let d = AdbDevice { host: "127.0.0.1".into(), port: 5595, server_port: port };
        assert_eq!(d.state(), AdbState::Device);
        match d.connect() {
            Err(AdbError::Fail(m)) => assert_eq!(m, "nope"),
            other => panic!("{other:?}"),
        }
        t.join().unwrap();
    }
}
