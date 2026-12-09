//! adb server management (6.9.2 `AdbServer` + `AdbServerMonitor` restart logic).

use crate::{AdbConn, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct AdbServer {
    /// Path to the adb executable (BlueStacks: `<InstallDir>\HD-Adb.exe`).
    pub adb_exe: PathBuf,
    pub port: u16,
}

impl AdbServer {
    pub fn new(adb_exe: impl Into<PathBuf>) -> Self {
        Self { adb_exe: adb_exe.into(), port: crate::server_port() }
    }

    /// `host:version` (hex string, e.g. `0029`).
    pub fn version(&self) -> Result<String> {
        AdbConn::open(self.port, Some(Duration::from_millis(500)))?.query("host:version")
    }

    /// Server answers on the port. (6.9.2 additionally required a running process with the adb
    /// exe's name; answering the protocol is a stricter test.)
    pub fn is_running(&self) -> bool {
        self.version().is_ok()
    }

    /// `<adb> -P <port> start-server` and wait until it answers (≤ 10 s).
    pub fn start(&self) -> std::io::Result<bool> {
        let mut cmd = Command::new(&self.adb_exe);
        cmd.arg("-P").arg(self.port.to_string()).arg("start-server");
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let _ = cmd.status()?;
        Ok(wait_until(Duration::from_secs(10), || self.is_running()))
    }

    /// `host:kill`; if the port still answers after 3 s, kill processes named like the adb exe.
    pub fn kill(&self) -> bool {
        if let Ok(mut c) = AdbConn::open(self.port, Some(Duration::from_millis(500))) {
            let _ = c.request("host:kill");
        }
        if wait_until(Duration::from_secs(3), || !self.is_running()) {
            return true;
        }
        #[cfg(windows)]
        if let Some(name) = self.adb_exe.file_name() {
            let _ = Command::new("taskkill")
                .args(["/F", "/IM"])
                .arg(name)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        wait_until(Duration::from_secs(3), || !self.is_running())
    }

    pub fn restart(&self) -> std::io::Result<bool> {
        self.kill();
        self.start()
    }
}

fn wait_until(t: Duration, f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + t;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
