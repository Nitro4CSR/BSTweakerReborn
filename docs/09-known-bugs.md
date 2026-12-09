# 09 — Known bugs / quirks in 6.9.2

"Keep" = reproduce for 1:1 behaviour; "Fix" = safe to fix because it never worked or only causes harm.
Default is **Fix** unless it changes visible behaviour users rely on.

| # | Where | Bug | Suggested |
|---|---|---|---|
| 1 | `Actions.Open` | `"am start -n {packageName}/{activityName}"` lacks `$` → sends the literal braces | Fix |
| 2 | `BlueStacksVMBaseMainInfoPath.HdPlayerExe` | getter recurses into itself (stack overflow) and caches into the `blueStacksExe` field | Fix (unused) |
| 3 | `BlueStacksVMBaseMainHelpersBase.ApplyPattern` | ignores `fileName`, always writes `PartnerExePath` | n/a (promo dropped) |
| 4 | `bluestacks.conf` parser | values containing `=` truncated; rewrite drops comments/blank lines and reorders | Fix: line-preserving editor |
| 5 | `WebServer.Convert` | command group chosen from the **primary** VM name; only `Android`/`Nougat` count as BlueStacks → `Pie*`/`Rvc*` primaries cannot use BlueStacks commands | Fix (use URL VM, BlueStacks backend) |
| 6 | `WebServer.StopListener` | `!ContainsKey || IsListening` → `KeyNotFoundException` when key missing | Fix |
| 7 | `WebServer` | query string URL-decoded twice | Keep? (clients may rely on it) — decide |
| 8 | `WebServer` | commands run synchronously inside the accept loop → one slow command blocks that VM's listener | Fix |
| 9 | `BSHiddenFeatureControl` (BS4) | *Patch* calls disable, *UnPatch* calls enable | Keep (BS4 only, matches label meaning in practice?) — verify |
| 10 | `BlueStacksVMXposed` | `PATTERN_PATCHED`/`PATTERN_NOT_PATCHED` names swapped (logic consistent: patched byte = `9c`) | cosmetic |
| 11 | `IsVersionSupport` | prefix `5.2` matches 5.20–5.29; 5.11–5.19 flagged unsupported | Fix (explicit version ranges) |
| 12 | `AnyVMPhoneControl.sbPhoneApply_Click` | LDPlayer branch tests `LDPlayer4` twice (LDPlayer64 falls into BlueStacks branch) | Fix |
| 13 | `BlueStacksVMBaseCompress.ZeroAdd` | `dd if=dev/zero` (relative; works only because shell cwd is `/`) | Fix (`/dev/zero`) |
| 14 | `AdbServer.Kill` | `netstat -ano | findStr "5037"` also matches unrelated sockets/PIDs | Fix (exact local-port match) |
| 15 | `AnyVMDevice.GetProperty` | does not check busy but sets/clears the busy flag (can clear another op's flag) | Fix |
| 16 | `BlueStacksVMBaseRootDriveVBox` ctor | throws (NRE) if master dir has no `Root.*` | Fix (error message) |
| 17 | `AnyVMActions.MultiStartVM` | `names` is a deferred LINQ query re-evaluated during the loop (`Last()` changes as VMs start) | Fix (materialise list) |
| 18 | `BlueStacksVMBaseMainDevice.CreateVM` | ignores `VmCreateParam` (version/arch) | n/a on 5.22 (needs new create path) |
| 19 | `RegistryManager.InitKey` | opens HKLM writable; as non-admin falls back to read-only silently → writes fail silently | Fix: surface "run as admin" |
| 20 | `BlueStacksVMBaseInfoProcess` | lock name cached per object; `Oem==""` maps to `bgp` | Keep |
| 21 | `CheckUpdate` | plain-HTTP third-party endpoint | Replace (GitHub releases) |
| 22 | `ForceKill` | kills every process whose name starts with `HD-`/`BlueStacks` (including non-BlueStacks tools) | Keep but scope to BlueStacks install dir |
| 23 | `Settings` default emulator `BlueStacks4` | first run on a BS5-only PC goes through the fallback scan | Fix (default `BlueStacks5_nxt`) |
| 24 | `TitleInit` | title hard-codes "Support BlueStacks 4.150 - 5.10" | Update text |
| 25 | `BlueStacks5VMFactoryReset.ReplaceDrive` | deletes the attached data drive, extracts `Data.vhd`, then opens the old path; on 5.22 the drive is `Data.vhdx` ⇒ data disk deleted and reset fails (doc 07 §5.1) | **Fix (critical)** — done and verified on a live instance: `disks::plan_data_reset` / `execute_data_reset` (doc 13 §6) |
| 26 | `BlueStacksVMBaseHiddenFeature.BlueStacksHomeHide` | hides `com.bluestacks.launcher`, which does not exist on 5.22 (home = `com.uncube.launcher3`); `pm hide` on an unknown package prints `hidden state: true` ⇒ reported success for a no-op | Fix (resolve HOME package) |
| 27 | `RunAsRoot` | `su 0 <cmd>` only elevates the first command of a `;`/`&&` chain | Keep for 1:1 commands; new code uses one command per call |
| 28 | `setProp` (IMEI / Android ID) | on 5.22 `/system` is the shared read-only `Root.vhd` ⇒ `init.sh` edit fails silently, value is runtime-only, still reported as success | Fix: warn; Android ID via conf (doc 07 §5.2) |
| 29 | `Bitness` / title / `IsMaster` / root-unlock master lookup | only know `Nougat\|Pie\|Rvc`: Android 13 `Tiramisu64*` gets bitness 32, tag `(R)`, is never master, and Unlock looks for `Engine\Android` (missing) ⇒ exception (doc 13 §3) | Fix (`ENGINE_FAMILIES`, tag `(T)`) |
| 30 | `IsVersionSupport` | string-prefix compare: `"5.2"` matches 5.20–5.29, so builds 6.9.2 never saw get no warning | Fix (numeric `BsVersion`, doc 13 §1) |
