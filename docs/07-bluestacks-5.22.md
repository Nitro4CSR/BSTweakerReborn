# 07 — BlueStacks 5.22 (`_nxt`) findings

Install analysed: `C:\Program Files\BlueStacks_nxt` (`tag.txt` = `_nxt`). The data directory
(`C:\ProgramData\BlueStacks_nxt`: `bluestacks.conf`, `Engine\<vm>\*.bstk`, disks) and the registry were **not**
available in this pass — see "Next steps".

## 1. What changed vs. what BSTweaker 6.9.2 expects

| BSTweaker expects | 5.22 reality | Impact |
|---|---|---|
| `HD-VmManager.exe createinstance/deleteinstance` | **file does not exist** | Create / Delete VM silently fail (exit code path throws, logged) |
| `HD-Agent.exe` (started before MIM reflection) | does not exist | dead code anyway |
| `HD-MultiInstanceManager.exe` is .NET (reflection into `BGCreateNewInstance_DoWork`) | **native x64 Qt 6** | dead code anyway |
| Running = mutex `Local\` + `<DataDir>\<vm>` (slashes) + `/<vm>.bstk` (VBox session lock) | **confirmed: never created** (§5) | **`IsRunning` always false ⇒ ADB never checked ⇒ every ADB-gated button stays disabled; Root/Compress/Factory-reset think the VM is stopped** |
| VMs registered in Bstk VirtualBox (`IVirtualBox.Machines`) | **confirmed registered** (`BstkVMMgr list vms` shows all instances, §5) | VBox-based disk ops should still work; not the cause |
| Shared folders from `Machines.First().SharedFolders` | to verify (`showvminfo`) | if empty, root/SuperSU/Xposed/file-manager transfers fail |
| Root disk not integrity-checked | HD-Player verifies disk integrity (`plrDiskCheckThreadEntry`, `PlrSecurity::_isDiskVerificationRequired`, `unlock_player.bin`, "Shutting down: disk file have been illegally tampered with!") | an unlocked/modified Root disk needs a patched HD-Player |
| `IsVersionSupport` list ends at 5.10 | `"5.2"` prefix also matches 5.22 | no warning shown (accidentally "supported") |
| `bst.instance.<vm>.status.adb_port` | still present (string in MIM/Player) | ADB port lookup OK |
| Start `HD-Player.exe --instance <vm>` | still supported (`--instance`, `--cmd`, `--package`, `--hidden`, `--sid`, …) | OK |
| Stop via pipe `bst_plr_<vm>_nxt` opcode 2000 | **confirmed working** on 5.22.262 (§5) | OK |

Still .NET in 5.22: `HD-Common.dll`, `BstkTypeLib.dll` (VirtualBox COM interop), `HD-DataManager.exe`,
`HD-LogCollector.exe`, `HD-EnableHyperV.exe`, `HD-ComRegistrar.exe`, `BlueStacksHelper.exe`, `BlueStacksUninstaller.exe`.
Native: `HD-Player.exe` (32 MB, Qt 6), `HD-MultiInstanceManager.exe` (4.8 MB, Qt 6 / QML), `BstkSVC.exe`
(COM server), `BstkVMMgr.exe` (VBoxManage fork), `HD-Adb.exe`, `VBoxCAPI.dll` (VirtualBox C API).

## 2. Patches applied by the rooting project

Both binaries have `*.prepatch.bak` + `.sha256` next to them.

* `HD-Player.exe` (8 bytes changed): at RVA `0xBEE31` the call `sub_1d0370` (disk-integrity verification,
  function strings "Verified the disk integrity!", "Shutting down: disk file have been illegally tampered with!")
  is replaced by `mov al,1; nop×3`; and the prologue of `0x1CD3C0` (`_isDiskVerificationRequired`,
  `PlrSecurity.cpp`, `unlock_player.bin`) is patched.
* `HD-MultiInstanceManager.exe` (5 bytes): inside `mimUpdateConfForInstanceForNewImage` (RVA `0x5727F`) a
  `call sub_e72c0(conf, key, false)` — a conf bool *set* during instance creation — is NOP-ed, so a new
  instance keeps the value inherited from its source.

BSTweaker Reborn should detect these patches (compare against `.prepatch.bak`/sha) and report them in the Info tab,
but must not ship or apply them itself.

## 3. How the Multi-Instance Manager tracks running instances (static analysis)

Evidence from `HD-MultiInstanceManager.exe` (`MimBackend.cpp`):

* `MimBackend::initInstanceList` (`sub_456b0`) loops over `bst.instance.*` from the conf, reads
  `.display_name`, and for each instance builds an IPC **server name**:
  `"bst_" + "plr_" + <vm> + "_nxt"` (`sub_125ac0` prepends `bst_` and appends `_nxt`) — e.g. `bst_plr_Pie64_nxt` —
  logs `"%s creating ipcClient with serverName: %s for instance %s"`, creates an `IpcClient`, and then sets the
  row status to `Start` / `Stop` / `Stopped`.
* The IPC client is a **`QLocalSocket`** (imports `connectToServer`, `waitForConnected`, `state`, …).
  On Windows, `QLocalSocket::connectToServer("bst_plr_Pie64_nxt")` opens the named pipe
  **`\\.\pipe\bst_plr_Pie64_nxt`**.
* `HD-Player.exe` imports `QLocalServer::listen` and contains the same `IpcServer.cpp` code ⇒ each running
  player hosts that pipe. MIM's stop path logs `"stop instance vmname= {}: no IPC client, skipping"`, i.e.
  *no IPC connection ⇔ not running*.
* Other per-instance status lives in `bluestacks.conf`: `bst.instance.<vm>.status.session_id`, `.status.adb_port`,
  `.status.ip_guest_addr`, `.status.ip_gateway_addr`, `.status.ip_addr_prefix_len`, … (written by the player).
  `.status.session_id` is cleared by MIM when an instance is created/cloned.
* Both binaries also use a shared `XmutexNamed` helper (`CreateMutexW`/`OpenMutexW`, `Global\` prefix,
  "named mutex '{}' is held by another process"). The 6.9.2 Hyper-V backend's `Global\bst_plr_<vm>_nxt` mutex is
  a strong candidate for that name, but this is **unconfirmed**.
* Process-level helpers: `utlIsProcessRunning` (`EnumProcesses` + `OpenProcess` + `QueryFullProcessImageNameW`) —
  used for image-name checks (BlueAI, installers), not per instance.

**Detection for the port (confirmed live, §5):**
1. named pipe `\\.\pipe\bst_plr_<vm><oem>` exists — enumerate `\\.\pipe\` (FindFirstFileW) instead of connecting,
   so the player's pipe instance is never consumed;
2. fallback: mutex `Global\bst_plr_<vm><oem>` opens (`OpenMutexW(SYNCHRONIZE)`);
3. last resort: `BstkVMMgr list runningvms` (process command lines are not readable without admin).

## 4. The user's 5.22 compatibility mod (diff of `orig/` vs `patched/`)

Only `BST.VmBlueStacksBase.dll` logic changed (the other three DLLs differ only by re-serialisation):

1. `BlueStacksVMBaseInfoProcess.IsProcessRunning`: keep the original mutex test, and if it fails, try to open
   `Data.vhdx`, `Data.vhd`, `Root.vhd` in `CurrentVmDataDir` with `FileShare.None`; an `IOException` ⇒ "running".
2. `BlueStacksVMBaseMainInfoPath.GetSharedFolderWindows`: if the VirtualBox lookup yields nothing or a non-existent
   directory, fall back to `<DataDir>\UserData\SharedFolder` (BstSharedFolder), `<DataDir>\UserData\InputMapper`,
   `My Documents`, `My Pictures`.
3. Static string initialisers moved into a static constructor (no behaviour change).

Why it is only "half working" (hypotheses to verify):
* the VHD-lock heuristic is racy and slow (opens disk files every second for every VM), gives false positives when
  anything else holds the file (BstkSVC after stop, backup tools, AV) and false negatives for instances whose disks
  live elsewhere / are `.vdi`;
* `Root.vhd` lives in the *master* directory for clones, so a clone's own folder may not contain it;
* ~~VMs not registered in VirtualBox~~ — ruled out (§5); but the base `IsProcessRunning` mutex never exists, so the result rests entirely on the VHD heuristic;
* `HD-VmManager.exe` is gone ⇒ Create/Delete remain broken.

## 5. Dynamic verification (bench jobs 0001–0004, 2026-11-28)

Environment: BlueStacks **5.22.262.1001**; registry `HKLM\SOFTWARE\BlueStacks_nxt` has `DataDir=C:\ProgramData\BlueStacks_nxt\Engine\`,
`UserDefinedDir=C:\ProgramData\BlueStacks_nxt`, `InstallDir`, `LogDir`, `Version`, `USER_GUID` — **no `Config`, `Guests`, `Client` or `User` subkeys**
(all BS4-era registry values BSTweaker reads are absent; `PartnerServerPort` etc. fall back to defaults).
`BstkVMMgr list vms`: `Rvc64`, `Rvc64_1` … `Rvc64_4`, all registered. Media: `Engine\Rvc64\Root.vhd` (UUID `85c80f25-…`, readonly — matches the
6.9.2 `UUID_ROOT_VDI_RVC` constant), `Engine\Rvc64\fastboot.vdi` (readonly), `Engine\<vm>\Data.vhdx` per instance.

Started `Rvc64_4` with `HD-Player.exe --instance Rvc64_4` (no admin) and enumerated the object manager (`\BaseNamedObjects`, `\Sessions\1\BaseNamedObjects`) and `\\.\pipe\`:

| Object | stopped | running | after stop |
|---|---|---|---|
| pipe `\\.\pipe\bst_plr_Rvc64_4_nxt` | – | **present** | – |
| mutex `Global\bst_plr_Rvc64_4_nxt` | – | **present** | – |
| mutex `Global\VBoxSession-<user SID>-nxt-VM-<vm uuid>` | – | present | – |
| mutexes `Global\bst_plr_Rvc64_4_{ready,takeover,dontHandover}_nxt`, `Global\bst_appc_Rvc64_4_nxt` | – | present | – |
| mutexes `Global\bst_plr_<every vm>_status_nxt` | – | present **for all instances, incl. stopped ones** → not a running signal | – |
| global `bst_conf_nxt`, `bst_auth_nxt`, `bst_plrStartInstance_nxt`, `bst_plr{AutoRecording,DisplayAds,…}_nxt` | – | present | – |
| `Local\C:/ProgramData/BlueStacks_nxt/Engine/Rvc64_4/Rvc64_4.bstk` (6.9.2 check) | – | **absent** | – |
| `Global\BlueStacks_Client_Instance_Rvc64_4nxt_Lock` (BS4 check) | – | absent | – |
| `BstkVMMgr list runningvms` | empty | `Rvc64_4` | empty |
| processes | `HD-Adb` | + `HD-Player`, `BstkSVC -Embedding` | `HD-Adb` |

`Win32_Process.CommandLine` of `HD-Player.exe` came back **empty** for the non-elevated bench, so the command-line fallback needs admin rights.

Stop: writing the 6.9.2 frame `D0 07 00 00 0C 00 00 00 00 64 3F B6` to `\\.\pipe\bst_plr_Rvc64_4_nxt` → player exited within 2 s and every object above disappeared.

**Result:** running detection for 5.22 = pipe `\\.\pipe\bst_plr_<vm>_nxt` (primary) or mutex `Global\bst_plr_<vm>_nxt` (secondary; exact name,
not the `_status_` variant). Both are cheap, need no admin and have no side effects. `list runningvms` is a slow third option.
Stop via the existing pipe frame works unchanged. Probe script: `bench/probes/snapshot.ps1`.

Timing seen with `bst-cli` (jobs 0008/0009): the `Global\bst_plr_<vm>_nxt` mutex appears ~1 s **before** the pipe while the player starts; the pipe is up
after ~1.5–1.8 s; after the stop frame both are gone after ~2.3 s. BlueStacks itself rewrites `bluestacks.conf` while an instance runs (hash changed
between start and stop), so writers must re-read the file immediately before editing (`bst-bluestacks::conf` does load→set→save in one step).

### 5.1 Data directory (`C:\ProgramData\BlueStacks_nxt`, read 2026-11-28)

**`bluestacks.conf`** (589 lines, all `key="value"`, no comments): instances `Rvc64`, `Rvc64_1`…`Rvc64_4`.
* Per instance (`bst.instance.<vm>.*`): `adb_port` **and** `status.adb_port` (5555, 5565, 5575, 5585, 5595 = 5555 + 10·index; stable while stopped),
  `display_name` (e.g. `#5 Shifting`), `android_id`, `enable_root_access=1` (all instances), `status.ip_guest_addr`, `status.ip_gateway_addr`,
  `status.ip_addr_prefix_len`, `status.session_id` (**stays filled after stop → not a running signal**), `device_carrier_code`, `device_country_code`,
  `device_profile_code`, `device_custom_brand/manufacturer/model` (empty = profile), `cpus`, `ram`, `dpi`, `fb_width/height`, `abi_list`, … (~70 keys).
* Global: `bst.enable_adb_access=1`, `bst.enable_adb_remote_access=1`, `bst.feature.rooting=0`, `bst.next_vm_id=5`,
  `bst.shared_folders=Documents,Pictures,InputMapper,BstSharedFolder`, `bst.media_folder=<path>`, `bst.launcher_version=10.42.262.1001`.
* Values with `=` do not occur here, so 6.9.2's parser works, but its full rewrite would reorder the ~590 lines — the port must edit in place.

**`Engine\<vm>\<vm>.bstk`** (VirtualBox XML): controller **`IDE` port 0 = `fastboot.vdi`** (readonly), **`SATA` port 0 = `Root.vhd`**
(UUID `85c80f25-…`, readonly, lives only in the master dir `Engine\Rvc64\`), **`SATA` port 1 = `Data.vhdx`** (per instance, "Normal").
So the 6.9.2 SATA 0/1 assumptions and the Rvc root UUID still hold. There are **no `<SharedFolder>` entries** in any `.bstk` →
6.9.2's `GetSharedFolder` (VirtualBox shared folders) always returns nothing on 5.22; the Windows side of `BstSharedFolder` is
`Engine\UserData\SharedFolder` (+ `Engine\UserData\InputMapper`), which is exactly the compat mod's fallback. Android-side mount path still to confirm via ADB.
`Engine\Manager\BstkGlobal.xml` = the Bstk VirtualBox global registry (machine list) + `BstkServer.log*`.

**Rooting project artefacts:** `Engine\<vm>\Data.vhdx.suroot.json` lists byte patches applied **inside the data disk** (two offsets, original bytes `53 48 8d`
recorded for undo); `root.vhd.bvs` (binary, likely a disk signature checked by HD-Player) sits next to the master. *(Correction, doc 13 §6: `Engine\Rvc64\Data_orig.vhdx` (80 MB) is **BlueStacks' own** pristine data-disk template, used for fresh instances and data resets — not a rooting artefact.)*
Root on this install therefore does not use BSTweaker's "unlock Root.vhd" method at all; both methods must coexist without breaking each other.

**⚠ Factory Reset is destructive on 5.22:** 6.9.2 deletes the current data drive (`Data.vhdx`), extracts `Data.vhd` from
`Drives\Data_orig_vhd_<N>.zip`, then tries to open the *old* path (`Data.vhdx`) → fails, leaving the instance **without a data disk**.
Do not use it with 6.9.2 + compat mod; the port needs a VHDX-aware reset — implemented the way BlueStacks does it (`Data_orig.vhdx` + `sethduuid`, doc 13 §6).

### 5.2 Guest side (Rvc64_4 running, bench job 0013)

* Shared folders are **`vboxsf` mounts**: `BstSharedFolder` → `/mnt/windows/BstSharedFolder` (rw), `InputMapper` → `/mnt/windows/InputMapper` (rw),
  `Documents` / `Pictures` → `/mnt/windows/{Documents,Pictures}` (**ro**). A file written to `Engine\UserData\SharedFolder` on Windows appeared in
  `/mnt/windows/BstSharedFolder` → the 6.9.2 Windows→Android transfer path works with the compat-mod mapping. The shares are added by the player at
  runtime (transient), which is why `IMachine.SharedFolders` (6.9.2) is empty.
* Root: `/system/xbin/bstk/su` and `/system/xbin/su` both exist (setuid, 41 192 bytes); `bstk/su 0 id` → `uid=0`.
* Tools: `/system/xbin/busybox` (BusyBox 1.22.1), `toybox`, `xxd`, `dd` → `IsSpecificBusybox=false` for `Rvc*` is right; file manager / Xposed commands work.
* `ro.product.cpu.abi=x86_64`, `ro.build.version.sdk=30` (Android 11), `getprop bst.imei_id` and `bst.android_id` present (android_id equals the conf value).
* ADB: the device is not in the server's list until `host:connect:127.0.0.1:<port>`; a `shell:` request before that may block — always connect first
  and use read timeouts (6.9.2 had none).
* Timing: running (mutex) after ~1 s, ADB responsive after ~8 s (monitor run, job 0010).
* **Device IDs (jobs 0016/0019):** `/system` is `/dev/sda1` = the shared `Root.vhd`, mounted **ro**; `mount -o remount,rw /system` cannot make it
  writable (readonly medium, integrity-checked). So 6.9.2's *Apply IMEI / Android ID* (persist a `setprop` line in `/system/etc/init.sh`, then run it)
  only changes the **runtime** property on 5.22 — `sed -i` fails silently, the final `setprop` prints nothing, 6.9.2 reports success, and the value is
  gone after a reboot. (Even if `/system` were writable, `init.sh` is shared by every instance.) The edit logic itself is fine: on a temp copy, toybox
  `sed` inserted the line (with 6.9.2's embedded newline) and then replaced it.
  `bst.imei_id` / `bst.android_id` are set **late in boot by `/system/bin/report_daemon`** (absent right after ADB comes up); the persistent Android ID is
  `bst.instance.<vm>.android_id` in `bluestacks.conf` (equal to the guest value); `ro.serialno` is derived from it (each hex digit +1, e.g. `89d8…`→`89e8…`).
  No IMEI key exists in the conf or in `HD-Player.exe`.
  **Verified (job 0026, with the user's consent, restored afterwards):** setting `bst.instance.Rvc64_4.android_id` in the conf while the instance is stopped
  → next boot the guest reports the new value for `bst.android_id`, `settings get secure android_id` **and** `ro.serialno` (derived), and BlueStacks keeps
  the conf value. Side effect: BlueStacks issues a new `bst.instance.<vm>.android_google_ad_id` (restored from backup in job 0027).
  → port: `Engine::set_android_id_persistent` (conf write, instance stopped); the 6.9.2 runtime method is kept for 1:1.
* **GPS (job 0020):** the 6.9.2 BS5 command works unchanged: `dumpsys location` `last location` switched to the set coordinates; restored afterwards.
* **Hide Launcher (jobs 0020–0023):** `com.bluestacks.launcher` **does not exist** on 5.22 (`pm path`/`pm list packages -u` empty); the HOME activity is
  `com.uncube.launcher3/com.bluestacks.launcher.activity.HomeActivity`. `pm hide <unknown pkg>` as root still prints `new hidden state: true`, so 6.9.2's
  *Patch* reports success for a no-op (its *UnPatch* reports failure). Port resolves the real launcher (`pm path` check, else HOME via
  `cmd package resolve-activity --brief -c android.intent.category.HOME -a android.intent.action.MAIN`). Hiding the real launcher was not tested.
* `RunAsRoot("a; b")` only elevates `a` (`su 0 a; b` — `b` runs as `shell`, uid 2000); same in 6.9.2.
* Starting `HD-Player` with `std::process::Command` lets it inherit the caller's inheritable handles (e.g. a PowerShell pipe), so the caller can block until
  the instance exits; `bst-bluestacks` uses `CreateProcessW(bInheritHandles=FALSE)`.

## 6. Next steps (dynamic verification, needs the bench agent)

Done: (1), (2), (3), (6) and the `list vms`/`runningvms` part of (5) — see §5. Remaining:

With one instance running and one stopped, collect:
1. `[IO.Directory]::GetFiles('\\.\pipe\') | ? { $_ -match 'bst|plr' }`;
2. `[Threading.Mutex]::TryOpenExisting` for `Global\bst_plr_<vm>_nxt`, `Local\…/<vm>.bstk`, `Global\BlueStacks_Client_Instance_<vm>nxt_Lock`;
3. `Get-CimInstance Win32_Process -Filter "Name='HD-Player.exe'"` command lines;
4. `reg export HKLM\SOFTWARE\BlueStacks_nxt` and `bluestacks.conf` (`bst.instance.*.status.*` before/after start);
5. `BstkVMMgr.exe list vms` / `list runningvms` / `showvminfo <vm> --machinereadable` (SATA attachments, shared folders);
6. send the 12-byte stop frame to the pipe and confirm shutdown;
7. HD-Player `--help`/strings for create/clone/delete paths now owned by MIM (`MimBackend::createInstance`, `BstkVMMgr registervm`).

Data directory read in §5.1 (access granted later in the session). Android side done in §5.2. Still open: create/clone/delete instances without `HD-VmManager.exe` (MIM / `BstkVMMgr`).

Version-by-version impact (5.11 → 5.22.291), Android 13 naming and the remaining bench items: doc 13.
