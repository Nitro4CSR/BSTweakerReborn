# 02 — BlueStacks backends

All BlueStacks flavours share `BST.VmBlueStacksBase`; the per-flavour DLLs only override a few members.
`Oem` = suffix from the table in doc 01 (`_nxt` for BlueStacks 5). `RegistryManager.Oem` is a static
copy used everywhere.

## 1. Registry (`RegistryManager`, `InstanceRegistry`, `WinRegistry`)

Always `HKLM`, **64-bit view**, opened writable (falls back to read-only on error).
Base key `SOFTWARE\BlueStacks<Oem>` (→ `SOFTWARE\BlueStacks_nxt`).

| Value | Key | Default | Used for |
|---|---|---|---|
| `DataDir` | base | `""` | `UserDataDir`; per-VM dir = `DataDir\<vm>` |
| `UserDefinedDir` | base | `""` | location of `bluestacks.conf` |
| `InstallDir` | base | `""` | `ProgramDir` (empty ⇒ emulator "not found") |
| `Version` | base | `""` | version label + `IsVersionSupport` |
| `ApiToken` | base | `""` | header `x_api_token` on HTTP calls to the guest/agent |
| `PartnerExePath` | `\Config` | `""` | BS4 launcher; promo patch target; dir holds `HD-Common.dll` |
| `PartnerServerPort` | `\Config` | 2871 | BS4 agent HTTP (`stopInstance`) |
| `VmList` (REG_MULTI_SZ) | `\Config` | `[DefaultName]` | BS4 instance list |
| `VmId` | `\Config` | 1 | next instance index (BS4 create) |
| `Base64GuidString`, `IsIncludeMachineGUID`, `InstallationType` | `\Config` | | read/write, unused by features |
| `IsPremium` | `\User` | 0 | set by Premium patch |
| `ClientInstallDir` | `\Client` (fallback `SOFTWARE\Wow6432Node\BlueStacksGP` or `SOFTWARE\BlueStacksGP`) | | `bst_config` (FeatureManager), `Promo` folder |
| per VM: `BstAdbPort` / `BstAndroidPort` / `FrontendServerPort` / `DisplayName` | `\Guests\<vm>\Config` | 5555 / 9999 / 2881 / `"BlueStacks"` | BS4 ports & title |
| per VM: `GuestWidth`, `GuestHeight` | `\Guests\<vm>\FrameBuffer\0` | 0 | unused |

`RegistryManager.Instance` is a lazily-initialised singleton; `ResetInit()` drops it (called on every
`GetList()` for BS4, and when the main object is constructed). Its `Init()` builds an `InstanceRegistry`
for every name in `VmList` — for BlueStacks 5 that list is usually just the default, so per-VM registry
lookups fall back to `Guest[DefaultName]`.

## 2. `bluestacks.conf` (BlueStacks 5) — `BlueStacksVMBaseMainDevice`

Path: `<UserDefinedDir>\bluestacks.conf`. Format: one `key="value"` per line.

* **Read** (`UpdateBlueStacksConf`, re-read on *every* lookup): split each non-empty line containing
  `=` on `=` and take `[0]` → key, `[1].Trim('"')` → value. (Values containing `=` are truncated — bug, doc 09.)
* **Write** (`SetBlueStacksConf`): set key, then rewrite the *whole file* as `key="value"` joined with
  `\n`, UTF-8 without BOM (line order = dictionary order, comments/blank lines lost).

Keys used:

| Key | Use |
|---|---|
| `bst.instance.<vm>.android_id` | **instance discovery**: every key matching `bst\.instance\.(.*)\.android_id` is an instance |
| `bst.instance.<vm>.display_name` | title; sort key of the VM list |
| `bst.instance.<vm>.status.adb_port` | ADB port (only used if > 0) |
| `bst.enable_adb_access` | if not `1`, BSTweaker writes `1` on every `GetList()` |

## 3. Instance names, list and titles

* BlueStacks 5 (`Arabica`/`_nxt`): `DefaultName = "Nougat"`; list = all discovered names, sorted by
  `display_name` (ordinal string compare).
* BlueStacks 5 Hyper-V: `DefaultName = "Nougat64"`; list filtered to names starting with `Nougat64`.
* BlueStacks 4: `DefaultName = "Android"`; list = registry `VmList`, sorted.
* **Bitness** (BS5): regex `(?<=Nougat|Pie|Rvc)(\d+)` on the name, default 32 (`Pie64_2` → 64).
* **Index**: regex `_(\d{1,3})` on the name, default 0 (`Pie64_2` → 2). Used for root-disk file names.
* **Title** (BS5): `"<display_name> <tag><star>"`, `tag` = `N <bitness>` for Nougat, `Pie` for Pie,
  `(R)` otherwise; `star` = `" *"` when the VM is a *master* (`Nougat<b>`, `Pie<b>` or `Rvc<b>` exactly).
  No display_name → raw name.
* BS4 title: registry `DisplayName`.

## 4. Paths

* `ProgramDir` = `InstallDir`; `AdbExe` = `ProgramDir\HD-Adb.exe`; `VboxMgrExe` = `ProgramDir\BstkVMMgr.exe`.
* `UserDataDir` = `DataDir`; `CurrentVmDataDir` = `DataDir\<vm>`.
* `CurrentVmSystemDrive` / `CurrentVmDataDrive` = `Location` of the medium attached to controller
  **`SATA` port 0 / port 1** of the VirtualBox machine `<vm>` (via COM, no lock). Port 0 = Root (system),
  port 1 = Data.
* Shared folders (Windows side): VirtualBox `Machines.First().SharedFolders`, name parsed as
  `SharedFolders` enum (case-insensitive) → `HostPath`. Hyper-V flavours read `Plan9.Shares` from the
  JSON instead (`Bstk4HyperV("Android")` / `Bstk5HyperV("Nougat64")`).
* Shared folders (Android side, BS4/BS5): `BstSharedFolder → /mnt/windows/BstSharedFolder`,
  `Documents → /mnt/windows/Documents`, `Pictures → /mnt/windows/Pictures`,
  `InputMapper → /mnt/windows/InputMapper` (Lollipop: `/mnt/sdcard/windows/...`).
  The shared folder is the **only** Windows→Android transport for files (root, SuperSU, Xposed, file manager).

## 5. VirtualBox (Bstk) COM

BlueStacks ships a VirtualBox fork: COM server `BstkSVC.exe`, interop `BstkTypeLib.dll`
(`VirtualBoxClientClass`, `IVirtualBox`, `IMachine`, `IMedium`, `ISession`, `IProgress`, …).

* `BstkVBoxBase` keeps one static `VirtualBoxClient`. Three access modes:
  * `BstkVBoxNoLock(name)` – find machine in `VirtualBox.Machines` with `Accessible == 1 && Name == name`;
  * `BstkVBoxShared(name)` – `FindMachine` + `LockMachine(session, Shared=1)`;
  * `BstkVBoxLock(name)` – `FindMachine` + `LockMachine(session, Write=3)` (logs the PID holding a session).
    Lock failure only logs `"Critical. Restart BSTweaker!"`.
  * `InternalCloseMachine()` unlocks if session state ≠ Unlocked.
* `BstkVBox.GetMachines()` – names of accessible machines.
* Medium constants used: `DeviceType 3 = HardDisk`, `AccessMode 1 = ReadOnly / 2 = ReadWrite`,
  `MediumType 4 = Readonly`… (`val2.Type = (MediumType)4` on lock), `LockType 1 = Shared / 3 = Write`.

## 6. Running detection — `IsProcessRunning` (named mutexes)

| Flavour | Mutex name |
|---|---|
| base (BS4) | `Global\BlueStacks_Client_Instance_<vm><oemNoUnderscore>_Lock` where oem `""` → `bgp` |
| **BS5 Arabica / `_nxt`** | `Local\` + `CurrentVmDataDir` with `\`→`/` + `/<vm>.bstk` (e.g. `Local\C:/ProgramData/BlueStacks_nxt/Engine/Pie64/Pie64.bstk` if `DataDir` is `…\Engine`) |
| BS5 Hyper-V | `Global\bst_plr_<vm><oem>` (e.g. `Global\bst_plr_Nougat64_nxt`) |

`IsProcessRunning = Mutex.TryOpenExisting(name)`. The name is cached after the first call.
`GetProcess` / `GetHeadlessProcess` use WMI `Win32_Process` command-line regex (`<vm>$` on `BlueStacks.exe`,
`<vm> -h` on `HD-Player.exe`) — not used by any feature.

See doc 07 for why this breaks on 5.22 and what the compat mod changed.

## 7. Start / Stop

| Flavour | Start | Stop |
|---|---|---|
| BS4 | `PartnerExePath -vmname <vm>` | HTTP GET `http://127.0.0.1:<PartnerServerPort>/stopInstance` (headers below), success if body contains `{"success":true}` |
| **BS5 `_nxt`** | `ProgramDir\HD-Player.exe --instance  <vm>` (note **two** spaces) | named pipe `\\.\pipe\bst_plr_<vm>_nxt`, write 12 bytes `D0 07 00 00 0C 00 00 00 00 64 3F B6`, no read |
| BS5 `_arabica` | `HD-Player.exe --vmname  <vm>` | pipe `\\.\pipe\_arabica` (name = `"" + oem`), write `08 00 00 00 64 00 00 00` |
| BS5 Hyper-V | `HD-Player.exe --instance <vm>` | pipe `\\.\pipe\bst_plr_<vm>_nxt`, write `D0 07 00 00 10 00 00 00` + 8×`00` |

Pipe client: `NamedPipeClientStream(".", name, InOut, WriteThrough, Impersonation)`, connect timeout
1000 ms, write, flush, `WaitForPipeDrain`, close. Stop returns `true` if no exception.
Reading of the 12-byte frame: little-endian `u32 opcode = 0x7D0 (2000)`, `u32 length = 12`, then payload
`00 64 3F B6` (opaque). Hyper-V: opcode 2000, length 16, zero payload.

## 8. HTTP to the guest / agent — `BlueStacksVMBaseHttpEx`

URL `http://127.0.0.1:<port>/<path>`; port chosen by `PortType`:
`BstAdbPort`/`BstAndroidPort`/`FrontendServerPort` from `Guests\<vm>\Config` (fallback to default VM),
`PartnerServerPort` from `\Config`. Headers: `x_api_token: <ApiToken>`, `vmname: <vm>`.
GET appends `?data`; POST sends `application/x-www-form-urlencoded` body. Timeout 15 s, no redirects,
errors swallowed (returns `""`).

Endpoints used: `checkADBStatus`, `connectHost?d=permanent` (BS4 `ConnectAdb`),
`stopInstance` (BS4), `changeDeviceProfile` POST `arg={json}` (Phone tab), anything typed into the
*Logs → Request* box (doc 03).

## 9. ADB per instance

* Host `127.0.0.1`; port BS5 = conf `status.adb_port` (re-read after each `ConnectAdb`), BS4 = registry `BstAdbPort`.
* `Su` = `"/system/xbin/bstk/su 0"`; `RunAsRoot(cmd)` sends `"<Su> <cmd>"` as an ADB `shell:` service.
* `IsSpecificBusybox` (no `busybox` applets, strip `"busybox "` from every command):
  BS5 `_nxt`: `Bitness == 64 && !name.StartsWith("Pie") && !name.StartsWith("Rvc")`; BS5 Hyper-V: always;
  BS4: false.
* `ConnectAdb()`: BS4 = HTTP `connectHost` + `adb connect`; BS5 = reset cached port, `adb connect`.
* `OpenShell()`: `cmd /k "<AdbExe>" -e -s 127.0.0.1:<port> shell`, then sets the console title to
  `Terminal session: <vm>`.

## 10. Hyper-V JSON

* BS4 Hyper-V: `DataDir\<vm>\Android.json` (`Owner`, `SchemaVersion`, `VirtualMachine`, `ShouldTerminateOnLastHandleClosed`).
* BS5 Hyper-V: `DataDir\<vm>\HypervVm.json` (`HcsSystem{…}`, `HcnNetwork`, `HcnEndpoint`).
* Path to the boot disk: `VirtualMachine.Devices.Scsi["Boot Disk Controller"].Attachments["0"]` with
  `Type`, `Path`, `ReadOnly` (only serialised when true), `CachingMode`. Shares: `Devices.Plan9.Shares[]`
  `{Name, Path, AccessName, Flags, Port}`.
* Saved with Newtonsoft (indented, nulls dropped). Unknown sections are typed `object` and round-trip as
  JSON objects — the Rust port must preserve unknown fields (`serde_json::Value` / `#[serde(flatten)]`).

## 11. Version support

`IsVersionSupport` = `Version.StartsWith` any of
`4.150 … 4.280` (4.150, 4.160, 4.170, 4.180, 4.190, 4.200, 4.205, 4.210, 4.215, 4.220, 4.230, 4.240, 4.250,
4.260, 4.270, 4.280), `5.0.`, `5.1.`, `5.2`, `5.3` … `5.9`, `5.10`.
Quirk: `"5.2"` also matches `5.20`–`5.29`, so **5.22 is reported as supported**; `5.11`–`5.19` are not.
Unsupported → red bold label "This version (X) is not supported" injected at the top of the Info tab.

## 12. FeatureManager (`bst_config`)

XML file `<ClientInstallDir>\bst_config`, root `<FeatureManager>`; `IsCustomUIForNCSoft` element set
`true`/`false` by the BS4 "Single Tab mode" feature.
