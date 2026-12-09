# 12 — Coexisting with BlueStacks-Root-GUI

The user's instances were rooted with **[RobThePCGuy/BlueStacks-Root-GUI](https://github.com/RobThePCGuy/BlueStacks-Root-GUI)**
(Python/PyQt5, **GPL-3.0**, read at v3.12.3, commit `a6b5d0d`). It explains every rooting artefact found in doc 07.
Licence note: it is GPL-3.0 — we read it for interoperability only; **no code is copied** into `src/` unless BSTweaker Reborn
itself is GPL-3.0-compatible (decide with the project licence).

## How it roots BlueStacks 5.22.150.1014+ ("patch mode")

| Step | What it does | Artefacts on disk (seen on this PC) |
|---|---|---|
| Engine patch (per install) | `HD-Player.exe`: `_isDiskVerificationRequired()` → returns 0 (disables the "illegally tampered" shutdown **and** enables Developer Mode); `HD-MultiInstanceManager.exe`: NOP the routine that resets `enable_root_access` to 0. Located by byte signature. | `*.prepatch.bak` + `.sha256` next to both exes (doc 07 §2) |
| Root flags | `bst.feature.rooting` / `bst.instance.<vm>.enable_root_access = 1` in `bluestacks.conf` | `enable_root_access="1"` for all instances (doc 07 §5.1) |
| Guest-`su` patch (per instance, offline) | opens `Data.vhdx` directly (own VHDX/ext4 reader), finds every guest `su` ELF, flips its `isDeveloperMode()` gate to always-grant → root for **every app**, not just the signed whitelist | `Engine\<vm>\Data.vhdx.suroot.json` = list of `{offset, orig}` byte patches for undo |
| Optional "root persistence" | sets `bluestacks.conf` **read-only** (FILE_ATTRIBUTE_READONLY) so `BstkSVC` can't reset the root keys | conf attribute (not set on this PC: `attrib` → `A I`) |
| Optional R/W toggle | switches `fastboot.vdi` / `Root.vhd` between `Normal` and `Readonly` in the `.bstk` | `<HardDisk … type=…>` |
| Classic builds (≤ 5.22.130, MSI) | flags only, plus offline `/system/xbin/su` symlink so apps find `su` | |
| Extras | Kitsune/Kyubi Magisk install, module flashing, ad/telemetry switches in the conf, guest hosts-file tracker block | |

Running detection there: `adb connect 127.0.0.1:<status.adb_port>` and "connected" in the output — i.e. by ADB, not by
pipe/mutex (ours is faster and has no side effects, doc 07 §5).

## Consequences for BSTweaker Reborn

> **Ported (2026-12-01).** The three write steps are now re-implemented in Rust in `bst-bluestacks`
> (`patch_exe`, `patch_disk`, `patch_su`) and driven from the Root tab (patch-mode builds) and
> `bst-cli root|unroot|unroot-engine`. Credit: RobThePCGuy/BlueStacks-Root-GUI (GPL-3.0); logic reused under
> the GPL, no bytes copied from BlueStacks. Each step backs up first (`*.prepatch.bak`, `Data.vhdx.suroot.json`)
> and is reversible. This deliberately overrides points 2 and 4 below for the rooting feature only — those
> files are still never touched by any other feature. Verified on Tiramisu64 (see doc 13).

1. **6.9.2's root method is obsolete on 5.22.150+.** *Unlock* (clone `Root.vhd` → `Root_<n>.vhd`, attach at SATA 0) produces a modified
   system disk that only boots with the engine patch; *Patch* (copy `su` into `/system/xbin`) is unnecessary because the guest already
   ships `/system/xbin/su` + `/system/xbin/bstk/su` (doc 07 §5.2). Keep the 6.9.2 Root tab for 1:1 behaviour on older builds, but on
   patch-mode builds show the root state instead (engine patched? `enable_root_access`? `suroot.json` present?) and point to Root GUI.
2. **Never touch** `*.prepatch.bak`, `Data.vhdx.suroot.json`, `root.vhd.bvs`, and BlueStacks' own `Data_orig.vhdx` template (read-only use only); never rewrite `Data.vhdx` offline.
   Compress / Factory Reset replace or rewrite the data disk ⇒ they would **silently drop the guest-`su` patch** (and `suroot.json` would
   then describe bytes that no longer exist). The port must warn and offer to keep root (or refuse) when `suroot.json` exists.
3. **`bluestacks.conf` may be read-only on purpose.** `bst-bluestacks::conf::save` clears the bit only for its own atomic write and restores
   it (same as Root GUI's own editor); it must never leave the file writable.
4. **Writes to `enable_root_access` / `bst.feature.rooting`**: don't — that is Root GUI's domain.
5. **Engine-patch detection** (for the Info tab): compare `HD-Player.exe` with `HD-Player.exe.prepatch.bak` / its `.sha256`; a BlueStacks
   auto-update reverts the patch (`BstHdUpdaterSvc` service, `BlueStacksHelper_nxt` scheduled task) — worth surfacing.
6. Root works today through `/system/xbin/bstk/su 0` (verified `uid=0`), so all ADB-root features (device IDs, Xposed, file manager) run as in 6.9.2.
