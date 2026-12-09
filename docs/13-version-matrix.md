# 13 — BlueStacks 5.10 → 5.22: version matrix and feature impact

BSTweaker 6.9.2 was released against **BlueStacks 5.10**. This document lists what changed in later BlueStacks 5 builds,
how each change hits a 6.9.2 feature, and what the port does about it. Live findings come from 5.22.262.1001 (doc 07);
everything else is from public release notes / support articles and from reading BlueStacks-Root-GUI (doc 12) and is
marked **unverified** until a bench job confirms it.

In code: `bst_bluestacks::version::{BsVersion, Caps}` (`Install::caps()`); every version-dependent branch asks a `Caps` gate.
`bst-cli info` prints the gates for the installed build.

## 1. Timeline

| Build | Change | Source | Gate (`Caps::…`) |
|---|---|---|---|
| ≤ 5.10 | last build 6.9.2 knew (`IsVersionSupport` list ends at `"5.10"`) | 6.9.2 | `officially_supported_by_692()` |
| 5.11 → 5.22.262 | 6.9.2 running mutex `Local\<datadir>/<vm>.bstk` gone; player pipe/mutex `bst_plr_<vm><oem>` is the signal | live on 5.22.262; first build unknown | `player_ipc_detection()` (> 5.10) |
| 5.12 | Android 11 (`Rvc64`) available with Hyper-V | release notes | – |
| ≤ 5.14 | separate "Hyper-V compatible" download; Nougat 32 needs Hyper-V **off** | BlueStacks support | – |
| 5.20 | one build runs with Hyper-V on **or** off, Nougat 32 included; no admin rights needed | BlueStacks support | `milestones::NO_ADMIN` |
| 5.22.0 (Feb 2025) | Android 13 beta engine **`Tiramisu64`** | release notes, Root-GUI | `android13()` |
| ≤ 5.22.130.1019 | "classic" root: `bst.feature.rooting` + `enable_root_access` + `.bstk` disk type Readonly→Normal; app-visible `su` missing (only `/system/xbin/bstk/su`) | Root-GUI, Kitsune guide | `!patch_mode()` |
| 5.22.150.1014 (Nov 2025) | "patch mode": HD-Player verifies system disk, su honours a signed whitelist + developer mode, live `su` sits in `Data.vhdx` bind-mounted on `/system/xbin` | Root-GUI `PATCH_MIN_VERSION` | `patch_mode()`, `su_in_data_disk()` |
| 5.22.288 (Nov 2026) | MIM can no longer **create** Nougat 64 or Android 11 instances; existing ones keep working | BlueStacks support (zh-tw article) | `creatable_engines()` |
| 5.22.291 | latest seen (Nov 17 2026) | release notes | – |

Version strings are compared **numerically** (`5.9 < 5.10 < 5.22`); 6.9.2 compared string prefixes, which is why `"5.2"`
accidentally accepts 5.20–5.29 (doc 07 §1).

## 2. Installations / OEM variants

| Registry key (`HKLM\SOFTWARE\…`) | Product | 6.9.2 | Port |
|---|---|---|---|
| `BlueStacks_nxt` | BlueStacks 5 (global) | yes (`BlueStacks5Nxt`, `…NxtHyperV`) | yes (verified) |
| `BlueStacks_msi5` | MSI App Player 5 | no | `BlueStacks5::KNOWN_OEMS`, `detect_all()` — **unverified**: pipe/mutex suffix assumed `_msi5`; Root-GUI notes classic MSI packs Android under `/android/system` inside `Root.vhd` |
| `BlueStacks_nxt_cn` | BlueStacks 5 China | no | same; suffix assumed `_nxt_cn` (**unverified**) |
| `BlueStacks_arabica` | early BS5 beta | yes (`BlueStacks5Arabica`) | enum kept, not implemented |

`Version` is a REG_SZ `major.minor.build.revision` (e.g. `5.22.262.1001`) in every variant.

## 3. Engines and instance names

| Engine (master name) | Android | API | 6.9.2 knows | Creatable on |
|---|---|---|---|---|
| `Nougat32` | 7.1 32-bit | 25 | yes | all (Hyper-V on only from 5.20) |
| `Nougat64` | 7.1 64-bit | 25 | yes | < 5.22.288 |
| `Pie64` | 9 | 28 | yes | all |
| `Rvc64` | 11 | 30 | yes | < 5.22.288 |
| `Tiramisu64` | 13 (beta) | 33 | **no** | ≥ 5.22.0 |

Clones are `<master>_<n>` (`n` from `bst.next_vm_id`). 6.9.2's naming code and what it does with `Tiramisu64`:

| 6.9.2 routine | Rule | `Tiramisu64_2` in 6.9.2 | Port |
|---|---|---|---|
| `Bitness` | `(?<=Nougat\|Pie\|Rvc)(\d+)`, default 32 | **32** (wrong) | `ENGINE_FAMILIES` includes `Tiramisu` → 64 |
| `Index` | `_(\d{1,3})` | 2 | unchanged |
| grid title tag | Nougat → `N <b>`, Pie → `Pie`, else `(R)` | `(R)` (wrong) | `(T)` |
| `IsMaster` | `Nougat<b>/Pie<b>/Rvc<b>` | false for `Tiramisu64` | true |
| `IsSpecificBusybox` (BS5) | `b==64 && !Pie* && !Rvc*` | false (because b=32 by accident) | false (treated like Rvc) — **verify busybox in an A13 guest** |
| Root unlock master dir/UUID | by prefix, else dir `Android` + Nougat32 UUID | dir `Engine\Android` does not exist → **Unlock throws** (bug 29) | Root tab disabled in patch mode anyway (§4); A13 UUID to collect |

`AndroidGen` (`instance.rs`) carries the generation + API level so features can gate on it instead of re-matching names.

## 4. Feature impact (6.9.2 feature → newer builds)

✓ works unchanged · ⚠ works with a change in the port · ✗ broken/obsolete · ? unverified

| Feature (doc 03) | 5.11–5.21 | 5.22 < .150 | 5.22 ≥ .150 | Port behaviour |
|---|---|---|---|---|
| Instance list | ✓ | ⚠ Tiramisu names | ⚠ | §3 naming |
| Running detection | ✗ (mutex gone, build unknown) | ✗ | ✗ | pipe + `Global\bst_plr_<vm><oem>` (doc 07 §5) |
| Start / Stop | ✓ | ✓ | ✓ | unchanged, `CreateProcessW` without handle inheritance |
| Create / Delete | ✗ `HD-VmManager.exe` gone (exact build ?) | ✗ | ✗ | MIM does it in-process (§6); port to follow; respect `creatable_engines()` |
| BS5 Hyper-V flavour | ? 6.9.2 lists only `Nougat64*` | ✗ | ✗ | **verified on 5.22.262:** Hyper-V on (`bst.status.hypervisor="hyperv"`, `HypervisorPresent=True`) and instances are still `.bstk`, no `HypervVm.json` ⇒ 6.9.2's BS5 Hyper-V backend is dead; treat as `_nxt` |
| Root: Unlock / Lock | ? | ⚠ classic root uses in-place `type="Normal"` instead of a clone | ✗ engine rejects modified `Root.vhd` unless HD-Player patched | 1:1 below 5.22.150; on `patch_mode()` show root status (engine patched? `enable_root_access`? `suroot.json`?) instead of the buttons |
| Root: Patch su | ✓ | ⚠ `/system/xbin/su` absent; `bstk/su` present | ✗ unnecessary, su in `Data.vhdx` | same gate |
| SuperSU install / update | ? (API 30 untested by 6.9.2) | ✗ for Tiramisu (SuperSU 2.79 predates A10) | ✗ | hide on Rvc/Tiramisu |
| Xposed | Nougat only | Nougat only | Nougat only | unchanged; note Nougat64 not creatable ≥ 5.22.288 |
| Hide Launcher | ✗ package `com.bluestacks.launcher` gone (bug 26; build ?) | ✗ | ✗ | resolve HOME package |
| Factory Reset | ⚠ data disk may still be `Data.vhd`/`.vdi` until BlueStacks migrates it | ✗ deletes `Data.vhdx` (bug 25) | ✗ + drops guest-su patch | BlueStacks' own method (§6): `Data_orig` template + `sethduuid`, swap-in last; warns about `suroot.json`; `bst-cli reset-data` |
| Compress | ? | ⚠ `BstkVMMgr modifymedium disk <p> --compact` (what `HD-DiskCompaction.exe` runs) | ⚠ same; whether compaction moves the Root-GUI patch offsets is **open** | `bst-cli compact` |
| IMEI / Android ID | ⚠ runtime only (`/system` ro) | ⚠ | ⚠ | Android ID via conf (`set_android_id_persistent`); IMEI has no persistent key (bug 28) |
| GPS | ✓ | ✓ | ✓ | unchanged (verified on Rvc; Tiramisu ?) |
| Shared folder / file manager | ⚠ shares transient, not in `.bstk` | ⚠ | ⚠ | `Engine\UserData\SharedFolder` ↔ `/mnt/windows/BstSharedFolder` (verified) |
| ADB / Terminal | ✓ (must `host:connect` first) | ✓ | ✓ | timeouts added |
| Version banner | `"5.2"` quirk hides warning for 5.2x | | | show "newer than 6.9.2 tested" from `Caps` instead |

Also seen on 5.22.262: a fifth image name **`BClaw`** ("OpenClaw AI Runtime", `Engine\AppImagePreference.json`, MIM strings),
registered by the MIM with `BstkVMMgr.exe registervm BClaw`, refuses to run with Hyper-V on. `AndroidGen::AiRuntime`, tag `(AI)`.
`AppImagePreference.json` maps app packages to the images they should run on (`android_image` + `abi_value`), e.g. most new games → `Tiramisu64`.

## 5. Open items (need the bench PC)

Status 2026-12-01: item 1 answered (§7), item 3 answered (Hyper-V on, `.bstk` layout — §4), item 4 partly answered by
static RE (§6) and by the conf of a MIM-created instance (§7).


1. A13 guest: `ls /system/xbin` (busybox present?), `getprop ro.build.version.sdk`, `bst.imei_id` / `bst.android_id`, GPS command, HOME package.
   Needs a `Tiramisu64` instance — **ask before creating one** (MIM creates it; we only read).
2. `Root.vhd` UUID of the `Tiramisu64` / `Pie64` / `Nougat32` masters if present (`BstkGlobal.xml` `<MediaRegistry>`), read-only.
3. Is Hyper-V enabled on the bench PC (`bcdedit /enum {current}` → `hypervisorlaunchtype`, `Get-WindowsOptionalFeature`)? If yes, the
   `.bstk` layout is what 5.22 uses under Hyper-V too, and 6.9.2's `HypervVm.json` path is dead for ≥ 5.20.
4. Create/clone/delete: strings/xrefs in `HD-MultiInstanceManager.exe` for `BstkVMMgr` / `registervm` / `clonevm`, and the conf keys
   written for a new instance (diff `bluestacks.conf` before/after a MIM clone — needs consent).
5. MSI / CN suffix for pipes and mutexes: only checkable on a machine with those installs; until then `detect_all()` lists them and
   `run_state` uses `bst_plr_<vm><oem>`.

## 6. Data disks, fresh/clone instances (static RE of 5.22.262, `VmmgrVbox.cpp` / `Utl.cpp` in MIM and HD-Player)

* **Templates.** Every master directory holds `Data_orig.<ext>` (80 MB dynamic VHDX on 5.22, virtual size 128 GiB). It is BlueStacks'
  own file (referenced by MIM, HD-Player and HD-DiskCompaction), not a rooting artefact.
* **Format probe order** everywhere: `vhdx`, `vhd`, `vdi` (`DATA_EXTS`).
* **Fresh instance** (`createInstance`): mkdir `Engine\<new>`, copy the master's `.bstk`, copy `Engine\<master>\Data_orig.<ext>` →
  `Engine\<new>\Data.<ext>` (clone: copy the source's `Data.<ext>`), "Editing the vm file {} to {}" (machine name/UUIDs), "Registering the VM".
  The MIM also keeps `Engine\UserData\MimMetaData.json` (`Organization[]`: `ID`, `Name`, `IsFolder`, `ParentFolder`, `IsOpen`, `IsVisible`,
  `InstanceName`) and `bst.next_vm_id` in sync — a port that creates/deletes instances has to update both.
* **New image** (`createInstanceForNewImage`): instantiates `Android.bstk.in` (placeholders `@@HD_VDES_SERVICE_DLL_PATH@@`, `@@BST_VM_MEMORY_SIZE@@`).
* **Data reset** (`utlResetDataDisk`, reached from HD-Player's corruption prompt "Reset data and restart"): UUID of `Data.vhdx` from the `.bstk`
  → delete `Data.vhdx` → copy `Data_orig.vhdx` → `BstkVMMgr.exe internalcommands sethduuid <Data.vhdx> <uuid>`.
  Bench job 0032: `sethduuid` on a copy of `Data_orig.vhdx` → exit 0, "UUID changed to: …", UUID present in the VHDX metadata,
  template unchanged, nothing added to `BstkGlobal.xml`.
  Port (`bst_bluestacks::disks`): same steps but copy + re-stamp under `Data.vhdx.bstr-reset` first and swap in last, so a failure keeps the old disk.
  Template lookup uses the master (`master_name("Rvc64_4") = "Rvc64"`), because clones have no `Data_orig` of their own.
* **Migration** of older installs: `BstkVMMgr.exe clonemedium <Data.vdi|Data.vhd> <Data.vhdx> --format VHDX`, `sethduuid` to the old UUID,
  rewrite `<HardDisk location format>` in the `.bstk` (QSaveFile), delete the old file.
* **Compaction** (`HD-DiskCompaction.exe`, global lock, closes all instances first): `BstkVMMgr.exe modifymedium disk <path> --compact`.

**Verified 2026-12-01 on a throw-away `Tiramisu64` instance (jobs 0046–0049):**
* `reset-data --yes`: `Data.vhdx` 3.86 GB → 80 MB (template), same UUID, `.bstk` untouched, no leftover temp file;
  next boot behaves like a first boot (30 s), marker file in `/data/local/tmp` gone, `/system/xbin` (busybox, su)
  repopulated, root works; IMEI/Android ID come back from `bluestacks.conf`.
* `compact --yes` after zero-filling 600 MB and deleting it: 2.04 → 1.44 GiB in ~1 s, boots (12 s), root works.
  ⇒ 6.9.2's *Prepare* (zero-fill free space in the guest) + *Compress* maps 1:1 onto `dd if=/dev/zero … ; rm` + `--compact`.
* `BstkGlobal.xml` unchanged by both (no medium registration).
* Still open: whether `--compact` keeps the Root-GUI su patch (`suroot.json` offsets) — test on a patched throw-away clone.

## 7. Android 13 (`Tiramisu64`) on 5.22.262 — live findings (jobs 0038–0045)

Instance created by the user in the MIM as a new image (master `Tiramisu64`, display name "BlueStacks App Player 5").

* **Creation footprint:** `Engine\Tiramisu64\` gets `Root.vhd` (2.5 GB, downloaded), `fastboot.vdi`, `Data_orig.vhdx` (80 MB),
  `Data.vhdx`, `Android.bstk.in`, `Tiramisu64.bstk(+-prev)`, `Tiramisu64.dsgn`, `oem_Tiramisu64.cfg`; `BstkGlobal.xml` gets a
  `MachineEntry`; `MimMetaData.json` an `Organization` entry; conf: `bst.installed_images="Rvc64,Tiramisu64"`,
  `bst.fresh_cpu_core/ram`, `bst.next_vm_id` unchanged (6) for a new image, and ~70 `bst.instance.Tiramisu64.*` keys
  (`enable_root_access="1"` by default here, `adb_port`/`status.adb_port="5555"` — same as `Rvc64`, so ADB ports are
  assigned per boot, not unique per instance; the engine already re-reads the port on reconnect).
* **Guest:** API 33 / Android 13, ABIs `x86_64,x86,arm64-v8a,armeabi-v7a,armeabi`, `/system` read-only ext4 (`/dev/sda1`),
  `/system/xbin` bind-mounted rw from the data disk (`/dev/block/sdb1`) holding `busybox` (1.22.1), `su` and `bstk/su`
  ⇒ `specific_busybox()` = false is right. `/system/xbin/su -c id` from the shell user → uid 0 even without the Root-GUI
  guest patch; `/dev/bstvmsg`, `/system/etc/.swl.cfg(.sig)` present (patch-mode build).
* **HOME** = `com.uncube.launcher3/com.bluestacks.launcher.activity.HomeActivity` (also installed: `com.android.launcher3`,
  `com.bluestacks.home`, `com.bluestacks.bsxlauncher`). Hide Launcher (freeze HOME package) → `FallbackHome`; unhide restores. ✓
* **IMEI / Android ID** read + 6.9.2 set (runtime) ✓. `ro.serialno` = first 12 chars of the Android ID with each hex letter
  shifted by one (`d517587785d1…` → `e517587785e1`); digits unchanged.
* **GPS:** the 6.9.2 command reaches `BstCommandProcessorService` (logcat "Saving new location: …"), but `dumpsys location`
  only changes when an app requests a location — none does on a fresh instance, so delivery is unverified on A13.
  `dumpsys location` (`gps provider: last location=Location[gps <lat>,<lon> …]`) can implement the missing GPS *Read*.

**Rooting port — validation (2026-12-01, Tiramisu64, job 0077, read-only `bst-cli root-check`):**
* `HD-Player.exe`: both `_isDiskVerificationRequired -> 0` and the `plrCheckDiskIntegrity` call-site patch
  detected as applied (`is_file_patched` = true) — the ported PE locators/signatures find the real functions.
* `HD-MultiInstanceManager.exe`: `enable_root_access` reset NOP detected as applied.
* `Data.vhdx` VHDX reader + su scan: found 2 gated 64-bit su (`/system/xbin/su`, `/system/xbin/bstk/su`),
  both **unpatched** (this instance is flag-rooted via Root-GUI but not su-patched for all apps). Scan ≈ 4 s.
* Live `root` / `unroot` cycle (jobs 0078–0081): `root` patched both su (`53 48 8d -> b0 01 c3`), wrote
  `Data.vhdx.suroot.json`, set `enable_root_access=1`; re-scan confirmed PATCHED. Booted the rooted disk
  (mounts cleanly, `/system/xbin/su` intact, setuid bit present — no corruption). `unroot` restored both su
  to the exact originals (`b0 01 c3 -> 53 48 8d`), re-scan confirmed unpatched, `suroot.json` removed,
  `enable_root_access=0`. Instance restored to its pre-test state (`enable_root_access=1`); engine exe patches
  (Root-GUI's) were never altered. Round trip is byte-exact and reversible.
