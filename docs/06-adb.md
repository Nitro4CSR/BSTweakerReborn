# 06 — ADB layer (`BST.Helpers.Adb`)

BSTweaker never shells out to `adb shell`; it speaks the ADB **smart-socket protocol** to the local adb
server (BlueStacks' own `HD-Adb.exe`) on `127.0.0.1:5037` (or `%ANDROID_ADB_SERVER_PORT%` if 1–65534).

## Wire format (`TcpCommand.SendCommand`)

Request = 4 upper-case hex digits of the UTF-8 byte length + payload (`"000Chost:version"`).
Response: read 4 bytes; `OKAY` = success, anything else ⇒ after reading the body, throw `"FAIL"`.

| Command | After OKAY |
|---|---|
| `host:transport:<serial>` / `host:kill*` | nothing more read |
| `shell:<cmd>` | read until EOF (raw stream, UTF-8) |
| other host services | read 4-byte length (ignored), then read until EOF |

`Send(timeout, out output, cmds…)` opens **one** TCP connection, sends the commands in sequence on it
and concatenates the replies, then trims. Default receive timeout 0 (infinite); `connect`/`disconnect` use 1000 ms.

## Operations

| Operation | Sequence |
|---|---|
| connect | `CurrPorts /close * * 127.0.0.1 <port>` (kills stale sockets to the device port) → `host:connect:127.0.0.1:<port>` |
| disconnect | `host:disconnect:127.0.0.1:<port>` |
| shell | `host:transport:127.0.0.1:<port>` then `shell:<cmd>` on the same socket (`"shell "` prefix stripped from cmd) |
| get-state | new socket, receive timeout 1000 → `host-serial:127.0.0.1:<port>:get-state` → parse `unknown/offline/device` |
| devices | `host:devices` (unused) |

There is no shell-v2/exit code: success of a command is decided by inspecting stdout text (doc 03).

## Server management (`AdbServer` singleton)

* **CheckConnect(adbPath)**: a process named like the adb exe (upper-case, e.g. `HD-ADB`) must exist, and a
  persistent `TcpClient` to 5037 must be connected (re-created if not); "connected" is tested via
  `Poll(0, SelectRead)` + 1-byte `Peek` (0 bytes ⇒ closed).
* **Kill**: kill processes by that name, then `cmd /c for /f "tokens=5" %a in ('netstat -ano ^| findStr "5037"') do @echo %a`
  and kill every printed PID (note: also matches other sockets containing "5037").
* **Start**: `"<adb>" -P 5037 start-server`.
* **Restart**: Kill → Start, guarded by an `Interlocked` flag; state goes `Restarting` meanwhile.

`AdbServerMonitor` ticks every 1000 ms, sets `Connected/Disconnected`, and restarts if `AutoRestart` and any VM is running.

## CurrPorts

NirSoft `cports_x64.exe` / `cports_x86.exe` from `Bin\` with `Bin\cports.cfg`. Only `/close * * <host> <port>` is used.
The Rust port can replace it with `GetExtendedTcpTable` + `SetTcpEntry(MIB_TCP_STATE_DELETE_TCB)` (needs admin) — or
drop it, since modern adb handles reconnects.
