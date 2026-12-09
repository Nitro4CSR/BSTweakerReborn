# 08 — Files & formats

## `%LOCALAPPDATA%\BSTweaker\settings.json`

Newtonsoft, indented, nulls omitted. Loaded once (errors logged, defaults kept); saved on: window close,
emulator change, ADB auto-restart toggle, update check, theme/language change.

| Property | Type | Default |
|---|---|---|
| `Emulator` | int (enum, doc 01) | `1` (BlueStacks4) |
| `ApiPort` | int | 8888 |
| `ApiAddress` | string | `127.0.0.1` |
| `ApiKey` | string | `key` |
| `Theme` | string | null → first theme (`Dark 1`) |
| `Language` | string | `English` |
| `StartPosX`, `StartPosY` | int (clamped ≥ 0) | 10, 10 |
| `FmLastPathLeft`, `FmLastPathRight` | string | null |
| `FavouritesFolders` | string[] | [] |
| `AdbAutoRestart` | bool | true |
| `LastCheckUpdate` | DateTime | `0001-01-01T00:00:00` |
| `CheckUpdateIndex` | int | 1 (weekly) |

The Rust port should read this file as-is so users keep their settings (unknown fields preserved).

## Logs
`%LOCALAPPDATA%\BSTweaker\Logs\<yyyy-MM-dd>.txt`, line = `<yyyy-MM-dd HH:mm:ss.ffff> <LEVEL> <message>`.

## `Bin\phones.sqlite`
Untyped SQLite columns (all text).

* `phones` (22 rows): `PhoneName, BuildId, BuildDisplayId, BuildVersionRelease, BuildVersionIncremental,
  BuildVersionSecurity_patch, BuildFlavor, BuildProduct, ProductModel, ProductBrand, ProductName, ProductDevice,
  ProductBoard, ProductManufacturer, BoardPlatform, BuildDescription, BuildFingerprint, ComGoogleClientidbase,
  Hardware, SDK, BuildDate, BuildDateUtc, BuildUser, BuildHost, GsmVersionRilImpl, SpecificProperties`
  — only `PhoneName/ProductModel/ProductBrand/ProductManufacturer` are used for BlueStacks; sorted by `PhoneName`.
* `countries` (25 rows): `CountryCode, CountryName, CountryCodeISO, PhoneCode, Check` — only `Check == 1` shown, sorted by name.
* `operators` (36 rows): `OperatorCode, OperatorName, CountryCode`.

The database is factual data (device identifiers) and can be shipped as-is or regenerated as JSON/TOML.

## `Drives\Data_orig_vhd_<N>.zip`
N ∈ {4, 8, 16, 32, 64, 128, 256, 512}; each contains a single empty, formatted `Data.vhd` (dynamic VHD; 33 KB–1.2 MB zipped).
Needed for *Factory Reset*. They are BlueStacks-derived artefacts — regenerate rather than redistribute
(e.g. create a dynamic VHD of size N and let the guest format it, or capture from a fresh instance).

## `Utils\`
`SuperSU_v2.79.apk` (assets `supersu.x86[.pie].png`, `supersu.x64.png`, `supolicy.*`, `libsupol.*`, `chattr.*`, …),
`XposedInstaller_3.1.5.apk`, `xposed-v89-sdk25-x86.zip` / `-x86_64.zip` (system files + `flash-script.sh`).
Third-party payloads with their own licences — download on demand instead of bundling.

## Embedded resources
* `BST.Engine`: `suX86` (223 218-byte x86 `su` binary used by *Patch*), `example` (API help HTML).
* `BST.VmBlueStacksBase`: `eu_chainfire_supersu_preferences` and `user_info` (SuperSU shared-pref XML).
* `BST.CustomControls`: icons (`start_24x24`, `stop_24x24`, `trash_24x24`, `restart_24x24`, `column_24x24`,
  `link_connected_16x16`, `link_disconnected_16x16`, …) — present in `re/decompiled/v692/BST.CustomControls/*.resx`.

## `Lng\<Language>.resx`
Standard .NET resx XML; `<data name="key"><value>text</value></data>`. See doc 04.

## BlueStacks files touched
`<UserDefinedDir>\bluestacks.conf` (doc 02 §2), `<ClientInstallDir>\bst_config` (XML), `<DataDir>\<vm>\Android.json` /
`HypervVm.json` (Hyper-V), VirtualBox media via COM, guest files `/system/etc/init.sh`, `/system/xbin/su`,
`/data/dalvik-cache/*/system@framework@boot.oat`, `/data/local/tmp/*`, `/data/.zeroTmp/*`.
