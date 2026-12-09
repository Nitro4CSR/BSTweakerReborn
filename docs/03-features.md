# 03 — Features (behaviour spec)

Notation: *primary* = primary VM. "ADB-enabled" = primary is running **and** connected **and** not busy.
"Stopped-enabled" = primary is not running and not busy. These two predicates drive almost every button
(`AnyVMBaseControl.IsAdbButtonsEnabled` / `IsStopButtonsEnabled`).
`RunAsRoot(x)` = ADB `shell:/system/xbin/bstk/su 0 x`. When `IsSpecificBusybox`, every `"busybox "` is
removed from the command first. All temporary names are `.tmp.bst.<RandomHEX(n)>` where `RandomHEX`
emits digits 2/3 of the time and `A–F` 1/3 of the time.

**Windows→Android file transfer** (used by many features): write the file to the Windows side of
`BstSharedFolder`, then address it on Android as `/mnt/windows/BstSharedFolder/<name>`.

---

## 1. Instance list & lifecycle (Main panel)

* **Load**: `AnyVMMain.GetListVM()` (doc 02 §3) on a worker thread; grid hidden + progress panel while loading.
  After loading, the **first** row becomes primary.
* **Start / Stop** (row action button or batch buttons): doc 02 §7. Batch start = checked & not running,
  5 s apart. Batch stop = checked & running.
* **Reload** (context menu): reload list; disabled while any VM is busy.
* **Stop All** (context menu, BlueStacks only): batch-stop every running VM.
* **Force Kill** (context menu, BlueStacks only): doc 01 "Concurrency model".
* **Create** (context menu → submenu): items `Android 4.4`, `Android 5.1`, `Android 7.1`, `Android 7.1 x64`
  shown per emulator: `Android 4.4` MEmu, Nox; `Android 5.1` MEmu, Nox, LDPlayer3, BS4 Lollipop;
  `Android 7.1` MEmu, Nox, LDPlayer4, BS4, BS4 msi2; `Android 7.1 x64` BS4 64, BS4 64 Hyper-V, MEmu, LDPlayer64.
  **BlueStacks 5: no item is visible** (the submenu is empty).
  BlueStacks implementation: `HD-VmManager.exe createinstance fresh <DefaultName>_<id> <DefaultName> {}` where
  `id` = first `VmId` (registry) such that `DataDir\<DefaultName>_<id>` does not exist; `VmId` := id+1.
  Exit code 0 = success. Then reload.
* **Delete** (batch trash button; checked & not running): `HD-VmManager.exe deleteinstance <vm>`; refuses the
  default instance. Then reload.
  *(Dead code also exists that reflects into `HD-MultiInstanceManager.exe` → `BGCreateNewInstance_DoWork`;
  not reachable.)*

## 2. Info tab

Shows *Version* (registry `Version`), *Program Dir*, *Data Dir*, *Selected Instance* (`CurrentVmDataDir` of
primary). Paths are hyperlinks → `Process.Start(path)` (Explorer). *File Manager* button opens the file manager window
(doc 04). Unsupported version → red banner.

## 3. Root tab

Visible for all BlueStacks flavours (`Emulator < Memu7`). Two groups (radio selector exists but is hidden at
height 0; only the *manual* group is shown in practice). Label *"You should use modified HD-Player.exe for
additional instances"* is visible only for BlueStacks 5 Hyper-V.

### 3.1 Unlock (Stopped-enabled) — make the system disk writable

Requires `!IsProcessRunning`. Progress goes to the grid row.

**VirtualBox flavours** (`BlueStacksVMBaseRootDriveVBox`, used for BS5 `_nxt`):
* Master directory & UUID by name prefix: `Nougat*` → dir `Nougat<bitness>`, UUID
  `fca296ce-8268-4ed7-a57f-d32ec11ab304` (32) / `8b1f5139-76fc-483d-9b6a-41afed45d21f` (64);
  `Pie*` → `Pie64`, `8e0166f0-8566-4448-a32b-b7142ff58539`; `Rvc*` → `Rvc64`, `85c80f25-92fb-4c74-9a21-d7527e3eedcf`;
  other → dir `Android`, UUID fca296ce….
* `ext` = extension of the first `Root.*` file in `DataDir\<masterDir>`.
  Original = `DataDir\<masterDir>\Root.<ext>`; unlocked = `DataDir\<vm>\Root_<index>.<ext>`.
* If the VM *is* a master (`Nougat32/Nougat64/Pie64/Rvc64`): OK/Cancel box *"Unlocking the Master instance at your own risk!"*.
* Steps (machine write-locked): detach SATA port 0 → `SaveSettings`; close any registered medium named
  `Root_<index>.<ext>`; delete the unlocked file; open original read-only; `CreateMedium(ext, unlocked, ReadWrite, HardDisk)`;
  `original.CloneToBase(new, [Standard])` with progress; attach new at SATA 0/0; save;
  success = attached medium id == new id.
* **Check unlocked** = SATA 0/0 medium id ≠ master UUID.

**BS4 Hyper-V**: copy `DataDir\Android\Root.vhdx` → `DataDir\<vm>\Root_<index>.vhdx` (FileMonitor progress),
set boot attachment 0 `ReadOnly=false, Path=<copy>`, save `Android.json`. Check = file exists && !ReadOnly.

**BS5 Hyper-V** (non-`Android*` names): original `DataDir\<Default>\Root.vhd`, backup `Root.vhd.bak` (created once),
unlocked `DataDir\<vm>\Root.vhd` (for the master this *is* the original, restored from `.bak` on Lock).
Edits `HypervVm.json`. Check = attachment path == unlocked path && !ReadOnly.

### 3.2 Lock (Stopped-enabled)
VBox: detach port 0, open original read-only, set `Type = Readonly(4)`, attach at 0/0, save, close/delete
`Root_<index>.<ext>`; success = attached id == master UUID. Hyper-V: inverse of unlock.

### 3.3 Patch / UnPatch (ADB-enabled; requires *Check unlocked*)
* `Pie*`/`Rvc*`: `setprop bst.config.bindmount 1` (no root), then up to 10× (100 ms apart)
  `/system/xbin/su -c 'ls -l /system/xbin/su'` until output contains `root`.
  UnPatch: `setprop bst.config.bindmount 0`, then up to 10× (1 s) `ls -la /system/xbin/su` until "No such file".
* Others: write embedded `su` binary (`BST.Engine` resource `suX86`, 223 218 bytes) to the shared folder,
  `mount -o remount,rw /system`, `dd` copy to `/system/xbin/su`, `chown 0.0`, `chmod 6755`; success if
  `/system/xbin/su -c 'ls -l /system/xbin/su'` (no root) contains `root`. UnPatch: remount, `rm -f /system/xbin/su`.

### 3.4 Install SuperSu (ADB-enabled; unlocked)
Copy `Utils\SuperSU_v2.79.apk` to shared folder → `mkdir -m 771 -p /data/local/tmp` → `mv` to `/data/local/tmp/<tmp>` →
uninstall `eu.chainfire.supersu` if listed in `pm list packages -3` → Pie/Rvc: `cat <f> | pm install -S <size>`,
else `pm install -r <f>`; success if output contains `Success`. Temp files removed.

### 3.5 Update Su binary (ADB-enabled; unlocked)
Port of SuperSU's `update-binary` (`SuperSu.SuperSuUpdateBinary`). Facts read via root:
`ro.build.version.sdk` (API) and `ro.product.cpu.abi` from `/system/build.prop`.
API≥17 → SUGOTE, PIE=".pie"; ≥18 → SUMOD 0755 (else 06755); ≥19 → SUPOLICY; ≥21 → APPPROCESS; ≥23 → SUGOTE off;
abi `x86_64` → ARCH `x64`, APPPROCESS64, SYSTEMLIB `/system/lib64`, PIE "".
Steps: verify adb + `echo chk`; remount; touch/remove `/system/chk.<hex4>` (write test); require
`dumpsys package eu.chainfire.supersu | grep versionName` == `versionName=2.79`; `pm clear` it; extract from the APK
`assets/supersu.<ARCH><PIE>.png→su`, `supolicy.<ARCH>.png→supolicy`, `libsupol.<ARCH>.png→libsupol.so`,
`install-recovery.sh`, (+`chattr.<ARCH><PIE>.png→chattr` if not x64), write `.installed_su_daemon` = `1`;
copy all into `/cache/recovery` (verify non-zero sizes); remove old su files (chattr `-ia` list, rm list, rm -rf of
other root apps); install `/system/bin/.ext/.su`, `/system/xbin/su`, `daemonsu`, (`sugote`, `sugote-mksh`),
(`supolicy`, `libsupol.so`), `/system/etc/install-recovery.sh` + symlink in `/system/bin`, app_process
replacement (`app_process` → daemonsu, `app_process64/32_original`, `app_process_init`), `.installed_su_daemon`;
SELinux context `u:object_r:system_file:s0` (sugote `zygote_exec`). Write SuperSU shared prefs
(`eu.chainfire.supersu_preferences.xml`, `user_info.xml` from resources) with the app's uid and context
`u:object_r:app_data_file:s0:c512,c768`; run `/system/xbin/su --install` (no root) → success if empty output;
sleep 5 s; on success the VM is **stopped**. Exact file lists are in `SuperSu.cs` (decompiled).

## 4. Xposed (Root tab, group "Xposed (Nougat 7.1)") — ADB-enabled, unlocked, not Pie/Rvc
* **Patch / UnPatch**: for `/data/dalvik-cache/x86/system@framework@boot.oat` (+ `x86_64/…` when 64-bit):
  `pm hide|unhide com.bluestacks.appmart`; `xxd -p <oat>`; strip whitespace; byte pattern
  `69 ?? ?? ?? 21 ?? d8 ?? ?? (ff|9c) 3d` — Patch rewrites `ff→9c`, UnPatch `9c→ff` (all matches);
  if already in target state → true. Writes hex text to the shared folder and runs
  `cat <shared> | xxd -p -r > /data/local/tmp/<tmp>` → `mv` over the oat → `chmod 644` → `chown 0.0`.
  A fake progress logger prints `Xposed.Please wait ....` every second.
  *(Note: the regex constant names are swapped in the source; behaviour as described.)*
* **Install**: same as SuperSU install with `Utils\XposedInstaller_3.1.5.apk`, package `de.robv.android.xposed.installer`.
* **Flash**: extract `Utils\xposed-v89-sdk25-x86[_64].zip` into the shared folder and run
  `cd <android dir>;pwd;/system/xbin/bstk/su 0 sh flash-script.sh`; success if output ends with `Done`.

## 5. Helpers tab

### 5.1 Hide Launcher / Single Tab mode (ADB-enabled)
BS5 (`Emulator >= BlueStacks5_arabica`): label *Hide Launcher*; Patch = `pm hide com.bluestacks.launcher` (**no-op on 5.22, package absent — bug 26**)
(success if output contains `hidden state: true`), UnPatch = `pm unhide`. Tooltip "Install any Launcher before the patch".
BS4: label *Single Tab mode*; **Patch calls disable and UnPatch calls enable** (wired crosswise in the UI):
enable = `pm hide com.bluestacks.appmart` + `bst_config/IsCustomUIForNCSoft=true`; disable = unhide + `false`.

### 5.2 Factory Reset (BS5 only; Stopped-enabled)
Combo *4/8/16/32/64/128/256/512 Gb* (default 64). Write-lock machine; target = `CurrentVmDataDrive` or
`<vmdir>\Data.vhd`; detach SATA 1, close medium, delete file; unzip `Drives\Data_orig_vhd_<size>.zip`
(contains `Data.vhd`) into the VM dir; `OpenMedium(target, HardDisk, ReadWrite, forceNewUuid=1)`; attach at SATA 1/0; save.
**On 5.22 this deletes `Data.vhdx` and then fails** (bug 25, doc 07 §5.1). Port on 5.22: BlueStacks' own reset (doc 13 §6); the size combo has no effect there (the template has a fixed 128 GiB virtual size).

### 5.3 Compress drives (all BlueStacks except Hyper-V)
* **Prepare** (ADB-enabled) = zero-fill: `n = floor(max(sum of medium chain sizes, Data file length) / 64 MiB)`;
  `mkdir /data/.zeroTmp`; n× `dd if=dev/zero of="/data/.zeroTmp/.zeroBlock_<hex8>" count=1 bs=67108864`;
  `rm -rf /data/.zeroTmp`. Progress per block.
* **Compress** (Stopped-enabled): if data drive ends with `vhd` → *Clone*: open data medium; create VHD
  `<name>.<hex6>.compressed.vhd`; `CloneToBase`; detach port 1; `SetLocation` original → `<name>.<hex6>.bak.vhd`;
  `SetLocation` clone → original path; attach; check id; close original; delete `.bak`. Otherwise `IMedium.Compact()`.
* A `Merging()` routine (merge differencing child into `Data.vdi`) exists but is not wired to the UI.

### 5.4 Premium / Promo (BS4 only; all VMs stopped)
**Flagged — not planned for the open-source port.**
* *Premium*: Force Kill, then Mono.Cecil-patch `HD-Common.dll` (next to `PartnerExePath`):
  `RegistryManager.get_IsPremium` last `ldc.i4.0` → `ldc.i4.1`; sets registry `User\IsPremium=1`. This defeats
  BlueStacks' paid-subscription check.
* *Promo*: Cecil-patch `BlueStacksUIUtils.GetHtmlHomeUrl` in `PartnerExePath` to impersonate the `msi2`
  partner (`#Library#&1=1&firstLaunchedVmName=`, `&partner=msi2&vmId=`, `&country=msi2&vmName=`, oem replace);
  hex-replace UTF-16 `myapps_cross_promotion` → `oyapps_…`; deny `CreateFiles` ACL on `ClientInstallDir\Promo`.
  Note `ApplyPattern` always writes to `PartnerExePath` regardless of its `fileName` argument.
  Both are only shown for BS4 (`AddBSHelperControl` skipped for BS5).

## 6. Device tab

For BlueStacks: rows **IMEI** (mask `\d*`, max 15, *Random* = `RandomImei`) and **Android ID**
(mask `[0-9A-Fa-f]*`, max 16, *Random* = 16 hex). Each row: *Random*, *Read*, *Apply*. If the property state is
`on` (all BlueStacks properties) Read/Apply are bound to ADB-enabled and show a green dot; state `both` (other
emulators) leaves them always enabled. Rows are generated from `GetDeviceProperties()` (BlueStacks: imei, androidid).
(An `IsPrimaryChanged → Read` handler exists but is never subscribed.) Then a GPS row.

* Read: `getprop <prop>`; BS5: IMEI `bst.imei_id`, Android ID `bst.android_id`; BS4: `persist.sys.devId`, `ro.bst.device.android_id`.
* Apply (`setProp`): `grep -c '<prop>' /system/etc/init.sh` → remount → if count 0:
  `sed -i '1s/^/<cmd> <prop> <value>\n/' /system/etc/init.sh` else
  `sed -i 's/<cmd> <prop>.*/<cmd> <prop> <value>/g' /system/etc/init.sh`; then run `<cmd> <prop> <value>`;
  success = empty output. Android ID applies twice: `settings put secure android_id` and `setprop <prop>`.
  (Requires a writable /system → effectively requires *Unlock*. **On 5.22 `/system` is the shared read-only `Root.vhd`: the change is runtime-only** — doc 07 §5.2.)
* **RandomImei**: prefix from {35,01,33,44,45,49,50,51,52,53,54,86,91,98,99} + 13 random digits, retried up to
  1000× until the Luhn check passes.
* **GPS** (*Latitude/Longitude*, Random = uniform lat ±90, lon ±180, `N14` formatted):
  BS5: `am startservice -n com.bluestacks.BstCommandProcessor/.BstCommandProcessorService -a setBstLocation --es latitude <lat> --es longitude <lon>`,
  success if output contains `act=setBstLocation cmp=com.bluestacks.BstCommandProcessor/.BstCommandProcessorService`.
  BS4: `am broadcast -a android.action.BST_LOCATION_DATA -e latitude … -e longitude …`, success on `Broadcast completed: result=0`.
  Input: empty → `0`, `,`→`.`, parsed en-US, re-formatted `N14` en-US (14 decimals; values are < 1000 so no group separators).

## 7. Phone tab (hidden for BlueStacks 5)
Combos *Device* (phones.sqlite), *Country*, *Operator* (filtered by country), text *Brand / Manufacturer / Model*,
*Phone Number* + *Random* (only if `phonenumber` property supported). BS4 Apply:
`setprop bst.config.caCode <countryISO>` (no root) then POST `changeDeviceProfile`
`arg={"createcustomprofile":"true","model":"…","brand":"…","manufacturer":"…","caSelector":"se_<operatorCode>"}`,
success on `"result":"ok"`.

## 8. Logs tab
List (newest first, max 1000, filter textbox = substring match, Ctrl+C copies selected lines, lines with
"CRITICAL" in red). Buttons: *Open debug log* (today's NLog file), *Open folder* (`%LOCALAPPDATA%\BSTweaker`),
*Terminal* (ADB-enabled; doc 02 §9), *Request:* textbox + *Send* (tooltip "Direct request"):
input `[GET]` → GET else POST; `[n]` selects `PortType` n (0 BstAdbPort, 1 BstAndroidPort, 2 FrontendServerPort,
3 PartnerServerPort; default 0); all `[…]` removed; `path?data` split; only if the primary name starts with
`DefaultName`. Response is logged. Typing `test` runs `BSTest`.

## 9. Settings tab
*Start HTTP Server* + link (doc 05), *Check update* group (radio: daily / weekly / monthly / never →
`CheckUpdateIndex` 0/1/2/3; POST `version=bst6` to `http://ca82986.tmweb.ru/chkupd.php`, regex
`Latest version:(\d+\.\d+\.\d+\.\d+)`; link opens `https://bstweaker.tk`), *Emulator* combo (restart on change),
*Theme* combo, *Language* combo, *ADB Server Auto Restart* checkbox (persisted).
Both URLs are dead/third-party — the port needs its own update source.

## 10. ADB server control (bottom of Main panel)
Label *ADB Server* + state + restart button. Monitor: adb server process (`HD-Adb`) exists and TCP 5037
(or `ANDROID_ADB_SERVER_PORT`) accepts → Connected. Restart = kill process by name + kill every PID from
`netstat -ano | findstr <port>` + `HD-Adb -P <port> start-server`. Auto-restart when disconnected and any VM running.

## 11. File Manager (separate window)
Two panels (Windows / Android of the primary VM), Total-Commander keys: **F2 Rename, F3 Open, F5 Copy, F6 Move,
F7 Folder (Shift+F7 File), F8/Del Delete**, Tab switches panel, Enter opens, plus context menu *Change owner* /
*Change permissions* (owner list = Android AIDs 0–9999 + `/data/system/packages.list` uids ≥ 10000;
permissions dialog R/W/X × Owner/Group/Others, Set UID/GID, Sticky bit, *Include all subfolders and files*,
*Don't set execute (X) on child files*). Copy dialog *Copy to:* + *Overwrite existing files*; progress dialog.
Android listing: `busybox ls -lAn[L] "<path>" | busybox awk '{OFS="|"; $1=$1}{print}'` (L for `/sdcard`), name from
column 8 (7 with specific busybox), skips char devices and links. Cross-side copies go through the shared folder
(hard link when on the same Windows volume), Android-side copies use
`dd if=… of=… bs=67108864`; progress = destination size polling (100 ms), two 50 % stages.
"Open" on Android: `am start -a android.intent.action.VIEW -d "file://<f>" -t <mime>`, `.apk` → `pm install -r`.
Last paths and favourites persist in settings.
