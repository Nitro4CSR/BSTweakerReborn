# 00 — Overview & method

## Target

| File | Kind | Notes |
|------|------|-------|
| `BlueStacksTweaker.exe` | .NET Framework 4.5.2 WinForms, x86, `asInvoker` | GUI. Version 6.9.2.0. DevExpress 18.2 UI. |
| `BSTweakerConsole.exe` | .NET console | Headless: loads VMs, starts monitors and the HTTP API, waits for a key. |
| `Bin\BST.Engine.dll` | engine | `MainEngine` singleton, monitors, web server, settings, phone DB. |
| `Bin\BST.CustomControls.dll` | UI | All user controls, file manager forms, themes, languages. |
| `Bin\BST.VirtualMachines.dll` | contracts | `IAnyVM*` interfaces, `Emulator` enum, `Actions` (Android shell helpers). |
| `Bin\BST.VmBlueStacksBase.dll` | backend | Everything BlueStacks: registry, conf, VBox COM, root, SuperSU, Xposed, patchers. |
| `Bin\BST.VmBlueStacks{4x86,4x64,4x64Hyper,4x86Lollipop,5Arabica,5x64Hyper}.dll` | backends | Thin per-flavour subclasses. **`5Arabica` is used for BlueStacks 5 (`_nxt`).** |
| `Bin\BST.VmMemu7 / VmLDPlayer* / VmNox6.dll` | backends | Other emulators (see doc 11). |
| `Bin\BST.Helpers.dll` | util | ADB client, HTTP, process helpers, zip, ACL, CurrPorts wrapper. |
| `Bin\BST.FileEx.dll` | util | Unified Windows/Android file API (`*ExW` = Windows, `*ExA` = Android via shell). |
| `Bin\BST.FileManager.dll` | util | Dual-pane file-manager engine. |
| `Bin\MemuTypeLib.dll`, `NoxTypeLib.dll` | COM interop | VirtualBox type libraries for MEmu/Nox. BlueStacks' `BstkTypeLib.dll` is loaded **from the BlueStacks install dir** at runtime. |
| `Bin\cports_x64.exe / cports_x86.exe` | NirSoft CurrPorts | Used to close stale TCP connections before `adb connect`. |
| `Bin\phones.sqlite` | data | Phone/country/operator presets (doc 08). |
| `Drives\Data_orig_vhd_{4..512}.zip` | data | Empty data disks for *Factory Reset*. |
| `Utils\SuperSU_v2.79.apk`, `XposedInstaller_3.1.5.apk`, `xposed-v89-sdk25-x86(_64).zip` | payloads | Root / Xposed installers. |
| `Lng\*.resx` | i18n | English, Hungarian, Polish, Russian, Spanish, Türkçe, 繁體中文. |

Third-party libraries: DevExpress 18.2, NLog, Newtonsoft.Json, DotNetZip, Mono.Cecil, System.Data.SQLite.

## Obfuscation

All first-party assemblies are protected with **ConfuserEx v0.5.0**, but only with the
*anti-ILDasm / invalid metadata* family of tricks. Names, strings and IL are intact (no renaming,
no constant encryption, no control-flow obfuscation, no anti-tamper section). Tricks found:

* duplicate `#Strings` / `#Blob` heaps (4-byte fakes placed after the real ones) and a fake `#Schema` stream;
* `HeapSizes` bit `0x40` (extra dword after the row counts);
* bogus extra rows: `Module` = 2, `Assembly` = 2, a fake `DeclSecurity` row, plus `ENCLog`/`ENCMap` tables in a `#~` stream.

`System.Reflection.Metadata` (and therefore ILSpy) rejects these files with
*"Illegal tables in compressed metadata stream"*. The fix is purely cosmetic and leaves IL untouched
(`re/tools/cex_mdfix.py`):

1. rename the `#~` stream to `#-` (uncompressed/ENC stream — allows ENC tables),
2. rename every *later* duplicate heap and `#Schema` to a dummy name so the first (real) heap wins.

The four DLLs in the compat mod's `patched/` folder were already re-saved by a .NET editor and load without the fix.

## Reproducing the decompile

Everything ran in a Linux container; no Windows tooling required.

1. .NET SDK 11.0.100 + runtime 11.0.0 from conda-forge (`dotnet-sdk`, `dotnet-runtime` `.conda` packages, unpacked into `/opt/dotnet`).
2. `ICSharpCode.Decompiler.dll` taken from the ILSpy 11.2 Linux release zip.
3. `re/tools/decomp/` — 15-line console app around `WholeProjectDecompiler` (`dotnet build` works offline, no NuGet).
4. `python3 re/tools/cex_mdfix.py in.dll out.dll` for every first-party assembly, then
   `dotnet decomp.dll out.dll <outdir> <refdir>` with the cleaned set as reference directory.

Output lives in `re/decompiled/v692/` (stock) and `re/decompiled/patched/` (compat mod), plus
`re/decompiled/compat_mod.diff`. ~22 k lines of first-party C# (excluding the two COM type libraries).
Remaining `//IL_xxxx: Unknown result type` comments are only for WinForms/System.Drawing types that
have no reference assemblies on Linux; they do not affect logic.

## Native BlueStacks binaries

BlueStacks 5.22 is mostly native x64 (Qt 6). For those, `re/tools/x64re.py` (pefile + capstone) gives
string→xref lookup, `.pdata`-based function bounds and annotated disassembly. Findings are in doc 07.
