# BSTweaker 6.9.2 — Reverse-Engineering Notes

Source material: BSTweaker **6.9.2.0** (`BlueStacksTweaker.exe`, `BSTweakerConsole.exe`, `Bin\BST.*.dll`),
the user's *5.22.X Compatibility Mod* (`orig/` = stock 6.9.2 DLLs, `patched/` = modded DLLs, currently
installed in `Bin\`), and a rooted **BlueStacks 5.22 (`_nxt`)** install in `C:\Program Files\BlueStacks_nxt`.

| # | Document | Contents |
|---|----------|----------|
| 00 | [Overview & method](00-overview.md) | what was analysed, obfuscation, how to reproduce the decompile |
| 01 | [Architecture](01-architecture.md) | assemblies, layers, interfaces, engine services, threading model |
| 02 | [BlueStacks backends](02-bluestacks-backends.md) | registry, `bluestacks.conf`, instance naming, start/stop, running detection, ADB, disks, Hyper-V JSON |
| 03 | [Features](03-features.md) | every feature: preconditions, exact steps, shell commands |
| 04 | [UI specification](04-ui.md) | window layout, tabs, controls, captions, enable/visibility rules, themes, languages |
| 05 | [HTTP API](05-web-api.md) | the built-in REST-ish API (`/api/<vm>/?command=`) |
| 06 | [ADB layer](06-adb.md) | smart-socket protocol usage, server monitor, CurrPorts |
| 07 | [BlueStacks 5.22](07-bluestacks-5.22.md) | what changed, what breaks, Multi-Instance-Manager IPC findings, compat-mod analysis, next steps |
| 08 | [Files & formats](08-files-and-formats.md) | settings.json, logs, phones.sqlite, Drives/*.zip, Lng/*.resx, Utils/* |
| 09 | [Known bugs in 6.9.2](09-known-bugs.md) | bugs to keep or fix in the port |
| 10 | [Rust port notes](10-rust-port-notes.md) | crate mapping, Windows API equivalents, open decisions |
| 11 | [Other emulators](11-other-emulators.md) | MEmu 7, LDPlayer 3/4/64, Nox 6 (brief) |
| 12 | [BlueStacks-Root-GUI](12-bluestacks-root-gui.md) | how the user's root tool works and the rules for coexisting with it |
| 13 | [Version matrix 5.10 → 5.22](13-version-matrix.md) | BlueStacks changes after 5.10, OEM variants, Android 13 naming, per-feature impact, open bench items |
| 14 | [Assets](14-assets.md) | the icon set and the local Xposed/SuperSU assets, with reference SHA-256s |

Conventions: `VM`/`instance` = one BlueStacks Android instance (e.g. `Pie64`, `Pie64_1`).
*Primary* instance = the row selected with the radio button in the VM grid; almost every action
targets the primary instance. Code references look like `BST.VmBlueStacksBase › RegistryManager`.
