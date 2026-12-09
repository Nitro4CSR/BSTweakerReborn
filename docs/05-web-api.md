# 05 — HTTP API (`BST.Engine › WebServer`)

Started from *Settings → Start HTTP Server* (GUI) or automatically by `BSTweakerConsole.exe`.
Settings: `ApiAddress` (default `127.0.0.1`), `ApiPort` (8888), `ApiKey` (`key`).

## Listeners

One `HttpListener` per prefix `http://<addr>:<port>/api/<name>/` for `<name>` ∈ {`All`, `AllRunning`, `Main`,
every VM name}. `All`/`AllRunning` always answer `[{"name":"<All|AllRunning>","error":"not implemented yet"}]`.
`Main` is treated like a VM called "Main" (commands fail). Listener state is mirrored into `AnyVMDataSet.IsListening`.
Note: binding a non-localhost prefix with `HttpListener` needs a URL ACL or admin rights.

## Request

`GET /api/<vm>/?apiKey=<key>&command=<Command>&param1=<p1>&param2=<p2>`
The *whole query string* is URL-decoded once and then parsed again (`ParseQueryString(UrlDecode(query))`) —
double-decoding quirk.

1. If `ApiKey` is non-empty and `apiKey` ≠ it → `[{"name":"<vm>","error":"apiKey Error"}]`.
2. `command=Reload` → reload VM list, (re)start listeners, drop listeners of vanished VMs →
   `[{"name":"Reload","result":"true"}]`.
3. Command lookup (case-insensitive enum parse), gated by the **primary** VM name prefix
   (`Android`/`Nougat` ⇒ BlueStacks, `Memu`, `LdPlayer`, `Nox`):

| Group | Commands | Allowed when |
|---|---|---|
| CommandAny | `StartVM`, `StopVM`, `CreateVM` (param1 = Android version e.g. `71`, param2 = arch e.g. `x64`), `DeleteVM` (param1 = name) | always |
| CommandBstk | `BstkPremiumEnable`, `BstkPremiumDisable`, `BstkPromoEnable`, `BstkPromoDisable`, `BstkRootLock`, `BstkRootUnlock`, `BstkRootPatch`, `BstkRootUnPatch`, `BstkRootInstallSuperSu`, `BstkRootUpdateSuperSu`, `DriveCompress`, `DriveZeroFill` | BlueStacks |
| CommandMemu | `DeviceSetWiFiName` (param1) | MEmu |
| CommandBstkMemu | `DeviceSetIMEI` (p1), `DeviceSetAndroidId` (p1), `DeviceSetGps` (p1 = lat, p2 = lon) | BlueStacks or MEmu |
| CommandMemuLdplayer | `DeviceSetIMSI`, `DeviceSetSimSerial`, `DeviceSetPhoneNumber` (p1) | MEmu or LDPlayer |

   *Note:* the gate looks at the **primary** VM, not the VM in the URL; BlueStacks 5 names start with `Pie`/`Nougat`/`Rvc`,
   so for `Pie64`/`Rvc64` primaries the BlueStacks-only commands are rejected (bug, doc 09).
4. Unknown command → HTML help page listing the command groups and the example block
   (`BST.Engine` resource `example`, e.g. `http://127.0.0.1:8888/api/Android/?apiKey=key&command=BstkRootUnlock`).
5. Known command → executed **synchronously** on the listener loop → `[{"name":"<vm>","result":"True|False"}]`
   (`bool.ToString()`; `"Something wrong"` if an exception escaped).

JSON is produced with `DataContractJsonSerializer` over `Info[]` (`name`, optional `error`, optional `result`)
and then passed through `Regex.Unescape`.

The Settings link opens `<LinkTitle>?apiKey=<key>&command=&param1=&param2=` in the browser.

## Port (bst-engine `web.rs`, 2026-12-01)

Settings → *Start HTTP Server* or `bst-cli serve [seconds] [port]`. Same URLs, keys and JSON shapes as above.
Implemented commands: `Reload`, `StartVM`, `StopVM`, `DeviceSetIMEI`, `DeviceSetAndroidId`, `DeviceSetGps`,
`DriveCompress`; `CreateVM`, `DeleteVM`, the other `Bstk*` commands and `DriveZeroFill` answer `"False"`;
`DeviceSetWiFiName` / `DeviceSetIMSI` / `DeviceSetSimSerial` / `DeviceSetPhoneNumber` get the help page
(not allowed for BlueStacks). Unknown prefix → 404. Fixes: bugs 5, 6 (no listener map), 7 (decode once), 8 (thread
per request). Bench check (job 0071): bad key, All, Main/StopVM → False, Reload → true, MEmu command → help, 404.
