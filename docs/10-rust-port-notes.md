# 10 — Rust port notes

## Crate mapping (`crates/*`)

| Crate | Replaces | Notes |
|---|---|---|
| `bst-core` | `BST.VirtualMachines`, `Engine.Settings`, enums | `Emulator` with the same integer values (settings.json compat); traits `VmMain`, `Vm`, `VmAdb`, `VmRun`, `VmDevice`, `VmCompress`; `Settings` (serde, unknown-field preserving) |
| `bst-adb` | `BST.Helpers.Adb` | smart-socket client (std `TcpStream`), server monitor, kill/start |
| `bst-android` | `BST.FileEx` (*ExA), `SuperSu`, `BlueStacksVMXposed`, `BlueStacksVMBaseRootSu`, `Actions` | pure shell-command builders over `bst-adb` — unit-testable without Windows |
| `bst-bluestacks` | `BST.VmBlueStacksBase` + flavours | registry (`winreg`), conf editor, running detection (pipes/mutex), start/stop (pipe frame), HTTP (`ureq`), disks (see below), Hyper-V JSON |
| `bst-engine` | `BST.Engine` | VM collection + flags + events (channels), monitors (threads/tokio), web API (`tiny_http`/`axum`), phone DB (`rusqlite`, bundled) |
| `bst-gui` | `BlueStacksTweaker.exe` + `BST.CustomControls` | see "GUI" |
| `bst-cli` | `BSTweakerConsole.exe` | load VMs, start monitors + API, wait for key |

MEmu / LDPlayer / Nox backends: later crates (`bst-memu`, `bst-ldplayer`, `bst-nox`) — see doc 11.

## Windows API equivalents

| .NET | Rust |
|---|---|
| `Microsoft.Win32.Registry` (HKLM, 64-bit view) | `winreg` with `KEY_WOW64_64KEY` |
| `Mutex.TryOpenExisting` | `windows::Win32::System::Threading::OpenMutexW(SYNCHRONIZE, false, name)` |
| `NamedPipeClientStream` | `CreateFileW(r"\\.\pipe\…")` + `WaitNamedPipeW`, or `std::fs::OpenOptions` |
| pipe existence | `FindFirstFileW(r"\\.\pipe\*")` enumeration |
| WMI `Win32_Process.CommandLine` | `wmi` crate, or `NtQueryInformationProcess(ProcessCommandLineInformation)` |
| `Process.Start`, kill | `std::process::Command`, `sysinfo` / `TerminateProcess` |
| `HttpWebRequest` | `ureq` (blocking, no redirects, 15 s timeout) |
| `HttpListener` | `tiny_http` (no URL-ACL needed) |
| DotNetZip | `zip` |
| System.Data.SQLite | `rusqlite` (`bundled`) |
| Newtonsoft | `serde_json` (`#[serde(flatten)] extra: Map<String, Value>` everywhere) |
| NLog | `tracing` + `tracing-appender` with the same layout + an in-memory ring buffer for the Logs tab |
| `DirectorySecurity` ACL | `windows` `SetNamedSecurityInfoW` (only needed by Promo — dropped) |
| Mono.Cecil patches | **dropped** (Premium/Promo) |

## VirtualBox (Bstk) access — options

1. **`BstkVMMgr.exe` CLI** (VBoxManage fork, ships with 5.22): `list vms`, `showvminfo --machinereadable`,
   `storageattach`, `clonemedium`, `modifymedium --compact`, `closemedium`, `sharedfolder`. Simplest, debuggable, no COM.
2. **`VBoxCAPI.dll`** (ships with 5.22): VirtualBox C API (`VBoxGetCAPIFunctions`) → raw FFI from Rust.
3. **COM** via `windows` crate against the Bstk type library (IIDs from `BstkC.dll`/`BstkProxyStub.dll`) — most work.

Recommendation: start with (1) to get Root/Factory-reset/Compress working on 5.22, keep an abstraction so (2)/(3)
can replace it. First verify whether 5.22 VMs are registered at all (doc 07 §5).

## Privileges
6.9.2 is `asInvoker` but writes HKLM and BlueStacks' program/data dirs; as a normal user those writes silently
fail. Decide: `requireAdministrator` manifest (simplest) vs. elevate per action.

## GUI — decided: egui/eframe (2026-12-01)
Considered: **Slint** (declarative, precise layouts; GPL-3.0/royalty-free/commercial licence choice, build-time
compiler), **egui/eframe** (immediate mode, MIT/Apache-2.0), **native Win32** (`windows`/`winsafe`; the DevExpress
look would be custom-drawn anyway), **iced** (Elm-style; theming of custom widgets is more work).
Chosen **egui/eframe** (glow backend):
* the 6.9.2 look is flat and custom-painted (DevExpress skin, custom grid, recoloured icons) — egui paints everything
  itself, so the grid, icons and 20 colour themes are plain painter code;
* the UI mostly mirrors engine state that changes every second (running/connected/busy); immediate mode re-reads
  `Engine::rows()` each frame instead of syncing a retained widget tree;
* permissive licence, pure Rust, no build-time UI compiler, small binary; screenshots via `ViewportCommand::Screenshot`
  (`--screenshot`) and headless rendering under Xvfb/Mesa for CI.
Trade-off: no native Windows controls/accessibility parity with WinForms; egui's AccessKit integration covers screen readers.

## Licence — decided: GPL-3.0-or-later (2026-12-01)
Copyleft fits a community revival of an abandoned closed-source tool (forks stay open), and it is compatible with
BlueStacks-Root-GUI (GPL-3.0), so its VHDX/su-patch code could be reused with attribution. All current dependencies
are MIT/Apache-2.0/Zlib-style and GPL-compatible. The decompiled 6.9.2 code and its assets stay out of the repository.

## Testing on the dev PC
`bench/` agent runs jobs on Windows (PowerShell / cmd / Python / exe). Build with
`cargo build --target x86_64-pc-windows-msvc` on the PC (or cross-compile with `cargo-xwin`) and run probes via jobs.
