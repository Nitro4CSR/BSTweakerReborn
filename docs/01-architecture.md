# 01 — Architecture

## Layering

```
BlueStacksTweaker.exe (MainForm)      BSTweakerConsole.exe
        │                                   │
BST.CustomControls  ── UI controls ─────────┤
        │                                   │
BST.Engine  (MainEngine singleton: services, monitors, WebServer, Settings, CellPhone DB)
        │
BST.VirtualMachines (contracts: AnyVMMain / IAnyVM* / Emulator / Actions)
        │
 ┌──────┴───────────────┬───────────────┬─────────────┐
BST.VmBlueStacksBase   BST.VmMemu7   BST.VmLDPlayerBase  BST.VmNox6
 ├ VmBlueStacks4x86 / 4x64 / 4x64Hyper / 4x86Lollipop
 ├ VmBlueStacks5Arabica   (BlueStacks 5 + BlueStacks 5 "nxt")
 └ VmBlueStacks5x64Hyper  (BlueStacks 5 Hyper-V)
        │
BST.Helpers (ADB, HTTP, processes, zip, ACL)   BST.FileEx (W/A file API)   BST.FileManager
```

## Emulator selection

`Engine.Settings.Emulator` (persisted) picks one backend at start-up; changing it restarts the app
(`SmartExitHelper` → `Application.Restart`).

| `Emulator` enum (int) | UI name (Settings combo) | `AnyVMMain` created | OEM suffix |
|---|---|---|---|
| `BlueStacks5_nxt` (7) | **BlueStacks 5** | `BlueStacks5ArabicaVMMain("_nxt")` | `_nxt` |
| `BlueStacks5_nxt_hyperv` (8) | BlueStacks 5 (Hyper-V) | `BlueStacks5x64HyperVMMain("_nxt")` | `_nxt` |
| `BlueStacks5_arabica` (6) | *(not listed)* | `BlueStacks5ArabicaVMMain("_arabica")` | `_arabica` |
| `BlueStacks4` (1) | BlueStacks 4 | `BlueStacks4x86VMMain("")` | `` |
| `BlueStacks4_64` (2) | BlueStacks 4 64-bit | `BlueStacks4x64VMMain("_bgp64")` | `_bgp64` |
| `BlueStacks4_64_hyperv` (4) | BlueStacks 4 64-bit (Hyper-V) | `BlueStacks4x64HyperVMMain("_bgp64_hyperv")` | |
| `BlueStacks4_lollipop` (5) | BlueStacks 4 Lollipop | `BlueStacks4x86LollipopVMMain("_bgp_lollipop")` | |
| `BlueStacks4_msi2` (3) | MSI App Player | `BlueStacks4x86VMMain("_msi2")` | |
| `Memu7` (11) | MEmu 7 | `Memu7VMMain` | |
| `Nox6` (31) | Nox 6 | `Nox6VMMain` | |
| `LDPlayer3/4/64` (21/22/23) | LDPlayer 3 / 4 / 4 64-bit | `LDPlayer*VMMain` | |
| `NULL` (-1) | | | |

Default in a fresh `settings.json` is `BlueStacks4`. `CheckSupport.FindEmulator` tries the saved
emulator first; if its `InfoPath.ProgramDir` is empty (registry missing) it walks **all** enum values in
declaration order and saves the first one that resolves. No emulator → `"Emulator not found (Registry)"`
message box and exit.

The UI uses `Emulator` ordering comparisons for feature gating (`< Memu7` = "is BlueStacks",
`>= Nox6`, etc.) — the numeric values above matter.

## Contracts (`BST.VirtualMachines`)

`AnyVMMain` (one per emulator install, static `AnyVMMain.Instance`):
`InfoPath: IAnyVMMainInfoPath`, `Info: IAnyVMMainInfo`, `Device: IAnyVMMainDevice`,
`CreateVM(name) → IAnyVM`, `GetList() → List<string>`, `InitAsm()`, `GetListVM()`.

| Interface | Members |
|---|---|
| `IAnyVMMainInfoPath` | `ProgramDir`, `UserDataDir`, `AdbExe`, `VboxMgrExe`, `GetSharedFolderWindows(SharedFolders)`, `GetSharedFolderAndroid(SharedFolders)` |
| `IAnyVMMainInfo` | `Version`, `IsVersionSupport` |
| `IAnyVMMainDevice` | `CreateVM(VmCreateParam)`, `DeleteVM(name)`, `GetDeviceProperties()`, `ForceKill()` |
| `IAnyVM` | `Name`, `Info`, `InfoPath`, `InfoProcess`, `Run`, `Adb`, `Compress`, `Device`, `DeviceExtend` |
| `IAnyVMInfo` | `Title` |
| `IAnyVMInfoPath` | `CurrentVmDataDir`, `CurrentVmSystemDrive`, `CurrentVmDataDrive` |
| `IAnyVMInfoProcess` | `GetProcess`, `GetHeadlessProcess`, `IsProcessRunning` |
| `IAnyVMRun` | `StartVM()`, `StopVM()`, `RestartVm(timeout)` *(not implemented for BlueStacks)* |
| `IAnyVMAdb` | `Hostname`, `Port`, `Su`, `IsSpecificBusybox`, `ConnectAdb()`, `RunAsRoot(cmd)`, `RunAsNoRoot(cmd)`, `OpenShell()`, `GetState()` |
| `IAnyVMCompress` | `ProgressChanged`, `ZeroAdd()`, `Compress()` |
| `IAnyVMDevice` | IMEI / AndroidId / IMSI / SimSerial / PhoneNumber / WifiName get+set, `SetGps`, `SetPhone(model,brand,manufacturer)`, `SetPhoneOperator(...)` |

`VmCreateParam { AndroidVersion = 71, Arch = "x86" }`.
`DevicePropertyKey { imei, androidid, imsi, simserial, phonenumber, wifissid }`, `DevicePropertyState { on, off, both }`.
`SharedFolders { BstSharedFolder, Documents, Pictures, InputMapper, Download, Music, Picture, Movie, Applications, Misc, Others, Apps, Images }` (enum order matters for the file-copy fallback, doc 03).

`Actions` wraps an `IAnyVMAdb` and offers `Open/Close/Clean/Install/InstallS/Uninstall/Hide/UnHide`,
`RunAsRoot/RunAsNoRoot`, `GetState`, `Host` (`"host:port"`), `IsSpecificBusybox` — see doc 03 for commands.

## Engine (`BST.Engine › MainEngine`)

Lazy singleton. Constructor: `FindEmulator` → `AnyVMMain.SetEmulator` → `InitAsm()` (BS5: registers an
`AssemblyResolve` hook that loads `BstkTypeLib.dll` from the BlueStacks program dir).
Every service is created lazily on first access:

| Service | Purpose |
|---|---|
| `AnyVMCollection` | Observable list of `AnyVMDataSet` (one per VM) + state flags + events |
| `AnyVMMonitor` | 1 s timer: `IsRunning` for each VM (parallel), then ADB connectivity for running VMs |
| `AdbServerMonitor` | 1 s timer: adb server alive? auto-restart if dead and any VM running |
| `AnyVMActions` | start/stop (single & batch), shell, raw requests, Force Kill |
| `AnyVMMainDevice` | create / delete instances |
| `AnyVMDevice` | IMEI, Android ID, GPS, phone profile … |
| `AnyVMCompress` | Prepare (zero-fill) and Compress |
| `SpecificVMBSRoot` | Root unlock/lock/patch/unpatch, SuperSU install/update |
| `SpecificVMBSHelper` | Xposed, Factory reset, Premium/Promo patch |
| `SpecificVMBSHiddenFeature` | Hide launcher / NCSoft single-tab UI |
| `WebServer` | HTTP API (doc 05) |
| `AnyVMInfoPath`, `AnyVMMainInfo`, `AnyVMMainInfoPath`, `AnyVMDeviceExtend` | thin read-only facades for the UI |

### `AnyVMDataSet` (grid row)

Fields: `VmName`, `Title` (= `Info.Title`), `IsChecked`, `IsPrimary`, `IsRunning`, `IsConnected`,
`IsBusy`, `IsListening` (HTTP listener up), `Progress` (0–100, default 100). Sub-objects (`Info`, `Run`,
`Adb` …) are created lazily from the `IAnyVM`.

### Concurrency model (copy this exactly)

* **Busy flag per VM.** Every per-VM operation does: `if IsBusy(name) return false; SetIsBusy(true);
  op(); log; SetIsBusy(false)`. Global operations (create/delete, premium/promo) set *all* VMs busy and
  refuse if *any* VM is busy (premium/promo also refuse if any VM is running).
* **Monitors** use `System.Threading.Timer(1000 ms)` + an `Interlocked` re-entrancy guard; a tick that
  overlaps a running check is skipped.
* `AnyVMMonitor.CheckIsConnected`: for each running VM → `adb.GetState() == device && shell "echo chk"`
  succeeds; if not, `ConnectAdb()` and test again. Non-running VMs are set `IsConnected=false`.
* UI events are raised from worker threads; controls marshal with `InvokeEx`.
* Batch start (`MultiStartVM`) starts sequentially with a **5000 ms** delay between instances; batch
  stop has no delay. Only one batch at a time (`SyncBatchOperation`), which also disables the batch buttons.
* `Force Kill`: batch-stop running VMs, poll up to 60 s (re-sending stop every 6 s), then
  `sc stop BlueStacksDrv<oem>`, kill processes starting with `BstkSvc`, `HD-`, `BlueStacks`, plus
  `taskkill /IM HD-*` and `taskkill /IM BlueStacks.*`; finally clears all busy flags.

## Logging

NLog with three targets: console (Debug+), file
`%LOCALAPPDATA%\BSTweaker\Logs\<yyyy-MM-dd>.txt` layout `${longdate} ${UPPER level} ${message}` (Debug+),
and a method target `LogBase.LogMethod(date, level, message)` (Info+) that feeds the UI.
The status-bar shows the latest Info message; the *Logs* tab keeps the newest 1000 Info/Warn/Fatal lines
(newest first). `log.Fatal` is used as "show this to the user" and the list paints lines containing
"CRITICAL" in red. Log *message texts* are part of the UX (e.g. `Root.Unlock.Copy file:Pie64`) — keep them.

## Single instance & startup

Named mutex `BSTweaker2` (retried for 5 s, then "Application has already running" box).
Assemblies are resolved from `.\Bin\` (missing → "Please unpack all files from archive! (x.dll not found)").
Default font Tahoma 10. Splash screen (`SplashScreen1`) while `MainForm` loads.
