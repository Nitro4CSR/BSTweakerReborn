<p align="center">
  <img src="crates/bst-gui/assets/app-icon.svg" alt="BSTweaker Reborn" width="180">
</p>

<h1 align="center">BSTweaker Reborn</h1>

An open-source Rust re-implementation of **BlueStacks Tweaker 6** (BSTweaker, last release 6.9.2) — the Windows
utility for managing, rooting and tweaking Android emulator instances.

> ⚠️ **Pre-release.** This is an early, functional preview. Expect rough edges and breaking changes.
>
> ⚠️ **BlueStacks only, for now.** Everything here has been developed and tested against **BlueStacks 5.22**.
> The original BSTweaker also supported MEmu, LDPlayer and Nox; **compatibility with any emulator other than
> BlueStacks is untested so far** and may not work at all. Support for other emulators may come later.

## What works (BlueStacks 5.22)

* Instance list with live running / ADB-connected monitors; start & stop (single and batch)
* Info, device IDs (IMEI / Android ID) and GPS, Hide Launcher
* **Factory Reset** and **Compress / Prepare** done the BlueStacks 5.22 way
* **Root / Un-root** (patch-mode 5.22.150.1014+), ported from BlueStacks-Root-GUI
* **Xposed** for Nougat 7.1 instances: Patch / UnPatch / Install (Flash needs a writable `/system`, which 5.22
  does not have)
* **File Manager** (Windows ⇄ Android), in a separate window or embedded in the main window
* HTTP API (`bst-cli serve`) and a headless CLI (`bst-cli`)

See [`docs/`](docs/README.md) for the full design notes, the BlueStacks 5.22 findings and the known-bug list.

## Screenshots

<p align="center">
  <img src="docs/images/main-info.png" alt="Main window: instance list and Info tab" width="820">
</p>

| Root | Helpers |
|:---:|:---:|
| <img src="docs/images/main-root.png" alt="Root tab" width="400"> | <img src="docs/images/main-helpers.png" alt="Helpers tab" width="400"> |
| **Device** | **Settings** |
| <img src="docs/images/main-device.png" alt="Device tab" width="400"> | <img src="docs/images/main-settings.png" alt="Settings tab" width="400"> |

**File Manager** (Windows ⇄ Android), here embedded in the main window:

<p align="center">
  <img src="docs/images/file-manager.png" alt="File Manager" width="820">
</p>

Several dark and light themes are built in, e.g. *Dark 3*:

<p align="center">
  <img src="docs/images/theme-dark3.png" alt="Root tab in the Dark 3 theme" width="600">
</p>

<sub>Screenshots taken with the built-in `--demo` mode (sample instances, no BlueStacks needed).</sub>

## Build

* **Quick:** run **`build.bat`** at the repo root (double-click, or `build.bat run` to launch after building).
  It builds the GUI and CLI in release and copies both into `dist\`. Needs only the Rust toolchain
  (<https://rustup.rs>).
* **Manual:** `cargo build --release` →
  * `target\release\BSTweakerReborn.exe` — the GUI, a single-file exe (the Visual C++ runtime is linked
    statically via `static_vcruntime`; needs only Windows 10+, no redistributable).
  * `target\release\bst-cli.exe` — the command line; run it with no arguments for the full list.

The GUI ships its **own icon set** (vector icons drawn at runtime plus two bundled PNGs under
`crates\bst-gui\assets`, Font Awesome Free / original). No external assets are required. Optionally, PNGs named
`start.png`, `stop.png`, `trash.png`, `restart.png`, `star_empty.png`, `star_filled.png`, `column.png`,
`link_connected.png`, `link_disconnected.png` placed in `crates\bst-gui\icons\` are **baked into the exe at build
time** and override the built-ins; that folder is git-ignored.

## Repository layout

```
BSTweakerReborn/
├── Cargo.toml, Cargo.lock   Rust workspace
├── crates/
│   ├── bst-core        shared types: emulator ids, VM traits, settings, errors
│   ├── bst-adb         ADB smart-socket client + adb server monitor
│   ├── bst-android     guest-side helpers (shell file ops, root, Xposed)
│   ├── bst-bluestacks  BlueStacks backend (bluestacks.conf, disks, pipes, exe/disk patches)
│   ├── bst-engine      orchestration: VM collection, monitors, busy flags, web API
│   ├── bst-gui         desktop UI (egui/eframe) → BSTweakerReborn.exe
│   └── bst-cli         headless runner → bst-cli.exe
├── docs/               design notes, BlueStacks 5.22 findings, known bugs, version matrix
├── build.bat
├── README.md
└── LICENSE
```

## Overlays (RTSS / MSI Afterburner / GeForce overlay)

BSTweaker Reborn draws its UI with the GPU (egui/eframe over OpenGL), so framerate-overlay tools that hook
Direct3D/OpenGL/Vulkan apps — RivaTuner Statistics Server (RTSS), MSI Afterburner, the NVIDIA overlay — may
treat it like a game and draw their overlay on top. There is no in-application flag to opt out. To stop it for
this app only, add it to the tool's exclusion list, e.g. in **RTSS**: bring RTSS to the foreground,
`Shift`+click **Add**, pick `BSTweakerReborn.exe`, and set that profile's **Application detection level** to
**None** (globally, detection level **Low** also helps). This is a one-time setting on your machine.

## License

BSTweaker Reborn is free software under the **GNU General Public License v3.0 or later** ([`LICENSE`](LICENSE)).

* It is an independent re-implementation. It contains no code, icons or other assets from BSTweaker 6.9.2, whose
  author is not involved; the UI's English labels match 6.9.2's so its `Lng\*.resx` translations can be loaded.
* Not affiliated with or endorsed by BlueStacks (now.gg). BlueStacks is a trademark of its owner.
* Third-party Rust crates keep their own (GPL-compatible) licences.
* **Rooting** (patch-mode BlueStacks 5.22.150.1014+) is ported from
  [BlueStacks-Root-GUI](https://github.com/RobThePCGuy/BlueStacks-Root-GUI) by RobThePCGuy (GPL-3.0): the
  `HD-Player.exe` / `HD-MultiInstanceManager.exe` byte patches, the VHDX/VHD reader and the guest-`su`
  `isDeveloperMode` patch (`bst-bluestacks::patch_exe` / `patch_disk` / `patch_su`). Its logic is reused under the
  GPL, not copied from BlueStacks. The Root tab and this README credit it.
* **Xposed Installer** and the **Xposed framework** are rovo89's (GPL-3.0); **SuperSU** is Chainfire's. These
  third-party binaries are not distributed with this project — supply them locally (see `docs/`).
