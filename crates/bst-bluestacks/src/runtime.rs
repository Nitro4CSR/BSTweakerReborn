//! Running detection, start and stop for BlueStacks 5 (`_nxt`).
//!
//! Verified live on 5.22.262 (doc 07 §5): a running player hosts the named pipe
//! `\\.\pipe\bst_plr_<vm><oem>` and owns the mutex `Global\bst_plr_<vm><oem>`; both vanish on exit.
//! The 6.9.2 check (`Local\<datadir>/<vm>.bstk` mutex) no longer exists on 5.22.

use crate::install::Install;
use std::io;
use std::time::{Duration, Instant};

/// Stop frame used by 6.9.2 for `_nxt` (opcode 2000, length 12). Confirmed working on 5.22.
pub const STOP_FRAME_NXT: [u8; 12] = [0xD0, 0x07, 0x00, 0x00, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x64, 0x3F, 0xB6];

/// IPC name of a player: `bst_plr_<vm><oem>`.
pub fn player_ipc_name(vm: &str, oem: &str) -> String {
    format!("bst_plr_{vm}{oem}")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunState {
    pub pipe: bool,
    pub mutex: bool,
}

impl RunState {
    pub fn is_running(self) -> bool {
        self.pipe || self.mutex
    }
}

/// Snapshot of all pipe names under `\\.\pipe\` (one directory scan; never connects to a pipe).
#[cfg(windows)]
pub fn list_pipes() -> io::Result<Vec<String>> {
    Ok(std::fs::read_dir(r"\\.\pipe\")?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect())
}

#[cfg(windows)]
pub fn mutex_exists(name: &str) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: valid NUL-terminated UTF-16 string; handle closed right away.
    unsafe {
        let h = OpenMutexW(SYNCHRONIZE, 0, wide.as_ptr());
        if h.is_null() {
            false
        } else {
            CloseHandle(h);
            true
        }
    }
}

#[cfg(not(windows))]
pub fn list_pipes() -> io::Result<Vec<String>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "named pipes need Windows"))
}

#[cfg(not(windows))]
pub fn mutex_exists(_name: &str) -> bool {
    false
}

/// Running state of one instance, given a pipe snapshot (pass `None` to scan now).
pub fn run_state(vm: &str, oem: &str, pipes: Option<&[String]>) -> RunState {
    let name = player_ipc_name(vm, oem);
    let pipe = match pipes {
        Some(p) => p.iter().any(|p| p.eq_ignore_ascii_case(&name)),
        None => list_pipes().map(|p| p.iter().any(|p| p.eq_ignore_ascii_case(&name))).unwrap_or(false),
    };
    RunState { pipe, mutex: mutex_exists(&format!(r"Global\{name}")) }
}

/// `HD-Player.exe --instance <vm>` (6.9.2 `BlueStacks5ArabicaVMRun.StartVM`).
///
/// Windows: `CreateProcessW` with `bInheritHandles = FALSE`. `std::process::Command` lets the child
/// inherit every inheritable handle of the caller, so a long-lived HD-Player kept e.g. a PowerShell
/// stdout pipe open and the caller blocked until the instance exited (seen in bench jobs 0011/0017).
#[cfg(windows)]
pub fn start(install: &Install, vm: &str) -> io::Result<()> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};
    let exe = install.hd_player();
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.encode_wide().chain(std::iter::once(0)).collect()
    };
    let app = wide(exe.as_os_str());
    // vm names never contain quotes; quote both parts like a normal command line.
    let mut cmdline = wide(std::ffi::OsStr::new(&format!("\"{}\" --instance \"{vm}\"", exe.display())));
    let dir = wide(install.install_dir.as_os_str());
    // SAFETY: all pointers are valid NUL-terminated UTF-16 buffers that outlive the call;
    // cmdline is mutable as CreateProcessW requires; returned handles are closed immediately.
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            app.as_ptr(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0, // bInheritHandles = FALSE
            0,
            std::ptr::null(),
            dir.as_ptr(),
            &si,
            &mut pi,
        );
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn start(install: &Install, vm: &str) -> io::Result<()> {
    use std::process::{Command, Stdio};
    Command::new(install.hd_player())
        .arg("--instance")
        .arg(vm)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Send the stop frame to the player's pipe (6.9.2 `StopVM`). Retries while the pipe is busy (≤ 1 s).
pub fn stop(vm: &str, oem: &str) -> io::Result<()> {
    use std::io::Write;
    let path = format!(r"\\.\pipe\{}", player_ipc_name(vm, oem));
    let deadline = Instant::now() + Duration::from_millis(1000);
    loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(mut f) => {
                f.write_all(&STOP_FRAME_NXT)?;
                // FlushFileBuffers on a pipe waits until the server has read the data (= WaitForPipeDrain).
                let _ = f.sync_all();
                return Ok(());
            }
            // ERROR_PIPE_BUSY = 231
            Err(e) if e.raw_os_error() == Some(231) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(io::Error::new(io::ErrorKind::NotFound, format!("{vm} is not running (no pipe {path})")));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Poll until `pred(state)` holds or the timeout expires. Returns the last state.
pub fn wait_for(vm: &str, oem: &str, timeout: Duration, pred: impl Fn(RunState) -> bool) -> RunState {
    let end = Instant::now() + timeout;
    loop {
        let s = run_state(vm, oem, None);
        if pred(s) || Instant::now() >= end {
            return s;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert_eq!(super::player_ipc_name("Rvc64_4", "_nxt"), "bst_plr_Rvc64_4_nxt");
    }
}
