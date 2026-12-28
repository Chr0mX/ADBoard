# ADBoard — Windows USB host pack

Drop-in folder for running the **controller** on a Windows PC that has phones on USB.
Same Rust binary as Linux `adboard-agent`; here it is named `ADBoard.exe`.

This is **not** a signed installer / MSI. Copy the folder, drop in ADB + scrcpy, run the script.

## Layout

```text
ADBoard.exe           # controller (or agent) binary
ui/                        # control page served at http://127.0.0.1:3848/
run.bat                    # double-click: starts ADBoard.exe, vendor tools only
Start-ADBoard.ps1     # same launch, with -Mock / -Bind switches
.env.example               # copy to .env and edit (optional; script also sets defaults)
README.md                  # this file
vendor/
  adb/                     # put adb.exe (+ AdbWinApi.dll, AdbWinUsbApi.dll) here
  scrcpy/                  # put scrcpy.exe + scrcpy-server here
  ocr/                     # OCR models for macro text steps (optional)
```

Your macros, scripts, settings and logs are **not** in this folder: they live in
`%LOCALAPPDATA%\ADBoard` (Settings → Data & storage opens it), so updating or
replacing this folder never touches them. Data from older versions that sat here
(`adboard-data`, `data\phonecontrol-files`) is moved there on first start, with the
originals kept in `%LOCALAPPDATA%\ADBoard\backups\legacy-<date>`. Portable mode:
`.\Start-ADBoard.ps1 -DataDir "$PSScriptRoot\adboard-data"` or set `ADBOARD_DATA_DIR`.
See [docs/storage.md](../../docs/storage.md).

## One-time setup

1. **ADB + scrcpy (automated)** from the repo root:

```powershell
.\scripts\fetch-deps.ps1
# or from WSL/Linux: make fetch-deps FETCH_TARGET=windows
```

Caches under `./temp/`; installs into `vendor/adb/`, `vendor/scrcpy/` and `vendor/ocr/` (the models macro text steps read the screen with; touch macros work without them). See those READMEs for a manual download fallback.

2. Enable **USB debugging** on each phone and accept the RSA prompt.

## Run (controller on this PC)

Double-click `run.bat` in this folder, or from the repo root. It starts `ADBoard.exe` and uses `vendor\adb` and `vendor\scrcpy` beside it. The same process serves the control page from `ui/` — open that URL in a browser. A separate Node server is not required.

```text
http://127.0.0.1:3848/
```

PowerShell, when you need `-Mock` or a different bind address:

```powershell
.\Start-ADBoard.ps1
# → http://127.0.0.1:3848
```

Or manually:

```powershell
$env:ADBOARD_ROLE = "controller"
$env:ADBOARD_BIND = "127.0.0.1"   # UI on this machine only
$env:ADBOARD_PORT = "3848"
$env:ADBOARD_HOST = "windows-host"
$env:ADB_PATH = "$PWD\vendor\adb\adb.exe"
$env:SCRCPY_PATH = "$PWD\vendor\scrcpy\scrcpy.exe"
.\ADBoard.exe
```

The page at `/` talks to this process on the same origin. A dev checkout can still point a separate Next server at the agent with `NEXT_PUBLIC_AGENT_URL=http://127.0.0.1:3848`.

## Bind address: `127.0.0.1` vs `0.0.0.0`

| Bind | When |
|---|---|
| `127.0.0.1` | Browser UI runs on this Windows PC. Not reachable from the LAN. |
| `0.0.0.0` (`run.bat`) | Another machine’s browser, or a remote agent, can open this controller. Allow TCP 3848 in Windows Firewall. |

Set via `ADBOARD_BIND` (also accepts any IPv4 literal).

## Pair a Linux LXC agent

On the Windows controller, bind all interfaces so the LXC can connect:

```powershell
$env:ADBOARD_BIND = "0.0.0.0"
.\ADBoard.exe
```

On the Linux agent (same binary, agent role):

```bash
ADBOARD_ROLE=agent \
ADBOARD_PORT=3849 \
ADBOARD_HOST=lxc-agent-01 \
ADBOARD_HOST_ID=lxc-agent-01 \
ADBOARD_CONTROLLER_URL=ws://<windows-lan-ip>:3848/ws/agent \
ADBOARD_HTTP_BASE=http://<lxc-lan-ip>:3849 \
cargo run -p adboard-agent --release
# or: ./adboard-agent
```

- `ADBOARD_CONTROLLER_URL` — Windows host LAN IP (not `127.0.0.1` from the LXC’s perspective).
- `ADBOARD_HTTP_BASE` — URL the **controller** can use to proxy video WS back to this agent.

UI always talks to the **controller** only.

## Mock / no phones

```powershell
$env:ADBOARD_FORCE_MOCK = "1"
$env:ADBOARD_VIDEO_SOURCE = "testpattern"
$env:ADBOARD_MOCK_PROFILE = "windows"
.\Start-ADBoard.ps1
```

## Building this folder (from Linux / CI)

```bash
make package-windows
# → dist/windows/ADBoard.exe + docs (cross-compiled x86_64-pc-windows-gnu)
```

Do not commit real `adb.exe` / scrcpy redistributables into git — download them onto the Windows host as above.

`make package-windows` builds the UI and the exe, writes `BUILD.txt` (commit, date, compiler versions, exe checksum) and then runs `scripts/verify-pack.sh`, which fails if a file is missing, the exe is older than the agent source, or the UI is not the one in `public/`. It also refuses to pack an old `target/` exe unless `ADBOARD_ALLOW_STALE_EXE=1` is set. The same build runs in CI as the `windows-pack` workflow (Actions tab, run by hand or on a `v*` tag) and attaches the folder as an artifact. A run by hand also commits the new pack to `dist/windows` on the branch it was started from; untick **commit** to get the artifact only.
