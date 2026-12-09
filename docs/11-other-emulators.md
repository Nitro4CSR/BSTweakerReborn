# 11 — Other emulators (brief)

Lower priority; documented to the level needed to plan the port. Full logic is in `re/decompiled/v692/BST.Vm*`.

| | MEmu 7 | LDPlayer 3 / 4 / 4-64 | Nox 6 |
|---|---|---|---|
| Install lookup | `HKLM\SOFTWARE[\Wow6432Node]\Microsoft\Windows\CurrentVersion\Uninstall\MEmu` → `InstallLocation` | Uninstall key `LDPlayer` / `LDPlayer4` / `LDPlayer64` → `DisplayIcon` | Uninstall key `Nox` → `DisplayIcon` (quotes trimmed) |
| Control channel | named pipes `MEmuConsole…` (`CreateVm##MEmu<n>`, `RemoveVm##<vm>##-y`, `ShutdownVm##<vm>##ReturnID:<n>`, `<vm>##ReturnID:<n>` = start) and per-VM `MEmuCPipe-<id>` (raw shell, `setprop gsm.*`) ; `memuc.exe` CLI | `ldconsole.exe` / `dnconsole.exe` (`-s <index> <cmd> <arg>`, `--index <i>`) ; JSON `config\leidian<i>.config` (`statusSettings.playerName`, `sharedPictures/Misc/Applications`) | `NoxConsole.exe` (`add -name:NoxPlayer -systemtype:<n>`, `locate -gps:<lat>,<lon>`, `-index:<i>`) |
| VM store | VirtualBox (`MemuHyperv`, `MEmuManage.exe`, `MemuTypeLib.dll` COM) | VirtualBox (`leidian.vbox`) | VirtualBox (`NoxTypeLib.dll`, `BignoxVMS`) |
| Running detection | mutex `Local\<vmdir with />/<vm>.memu` | mutex `Local\<vmdir>/leidian.vbox` | mutex `Local\<vmdir>/<vm>.vbox` |
| `GetDeviceProperties` | imei, imsi, simserial, phonenumber, wifissid = `both`; androidid = `on` | imei, androidid, imsi, simserial, phonenumber = `both` | imei, androidid, imsi, … = `both` (Device tab hidden for Nox anyway) |
| Phone tab | model + operator via `MEmuCPipe` setprops | model only, VM must be stopped (red dot) | hidden |
| Shared folders | `/mnt/shell/emulated/0/{Download,Music,Pictures,Movies,…}` | `statusSettings.shared*` | `Nox_share` (`AppShare`, `ImageShare`, `OtherShare`) |

UI differences for these emulators: Root & Helpers tabs hidden; Phone/Device hidden for Nox; Create submenu
items per doc 03 §1; HTTP API command groups per doc 05.
