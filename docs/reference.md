# Reference: environment flags, API and video

Back to the [README](../README.md). The agent is `crates/adboard-agent`; its router is `crates/adboard-agent/src/api/mod.rs`.

## Environment flags

Older `PHONECONTROL_*` names are still read when the `ADBOARD_*` one is not set; the log warns once.

| Variable | Default | Purpose |
|---|---|---|
| `ADBOARD_DATA_DIR` | see [storage.md](storage.md) | Data folder (macros, scripts, settings, logs, backups); set it for portable mode |
| `ADBOARD_ROLE` / `--role` | unset | `controller` or `agent`. Unset: chosen in Settings → Node mode (saved in `config/node.json`, applies at once; controller by default). Set: read-only in the page. The default port stays 3848 unless this is `agent` |
| `ADBOARD_BIND` | `0.0.0.0` | Listen address. Use `127.0.0.1` for this computer only, `0.0.0.0` for LAN and LXC agents |
| `ADBOARD_PORT` | `3848` / `3849` | Listen port (agent defaults to 3849) |
| `ADBOARD_HOST` | OS hostname | Host display label on devices |
| `ADBOARD_HOST_ID` | same as host | Stable mesh id |
| `ADBOARD_CONTROLLER_URL` | unset | Agent → controller. Unset: the first enabled entry of Settings → Controllers (`config/controllers.json`, holds that controller's token); an agent started with `--role`/`ADBOARD_ROLE` and neither uses `ws://127.0.0.1:3848/ws/agent` |
| `ADBOARD_HTTP_BASE` | `http://127.0.0.1:$PORT` | Advertised for controller video proxy |
| `ADBOARD_MOCK_PROFILE` | `all` (agent → `lxc`) | `all` / `windows` / `lxc` |
| `ADBOARD_MCP` and `ADBOARD_MCP_*` | off; set in Settings | MCP server for AI clients; these win over Settings. See [mcp.md](mcp.md) |
| `ADBOARD_VIDEO_SOURCE` | `auto` | `auto`, `testpattern`, `scrcpy` or `off`. `auto` uses scrcpy when ADB and scrcpy-server are ready |
| `ADBOARD_LOGS_DIR` | `logs` in the data folder | Folder for `adboard.log`, the event history and video snapshots. `run.bat` and `Start-ADBoard.ps1` set it to `logs` in the repository root |
| `ADBOARD_RESET_DEADLINE_MS` | `3000` | How long a keyframe reset waits for its keyframe before it is sent once more (500 to 30000). The agent logs each reset's `latency_ms`; set this from those values |
| `FFMPEG_PATH` | `which ffmpeg` | Live testsrc encoder for testpattern |
| `ADB_PATH` | vendored `tools/…` / `vendor/…`, else `which adb` | Override ADB binary |
| `SCRCPY_PATH` | vendored scrcpy, else `which scrcpy` | Optional scrcpy CLI (version probe / sibling server jar) |
| `SCRCPY_SERVER_PATH` | next to the binary, vendored, or distro paths | **Required for real frames.** The standalone server jar |
| `SCRCPY_SERVER_VERSION` | from filename / `scrcpy --version` | First arg to `com.genymobile.scrcpy.Server` |
| `SCRCPY_MAX_SIZE` | `1280` | Server `max_size=` |
| `SCRCPY_SERVER_OPTS` | none | Extra `key=value` server options |
| `SCRCPY_EXTRA_ARGS` | none | Also maps `--max-size`, `-b` and `--max-fps` to server options |
| `ADBOARD_SCRCPY_FIXTURE` | unset | `1` → mock scrcpy backend with embedded H264 (no USB) |
| `ADBOARD_FORCE_MOCK` | unset | `1`/`true` → ignore ADB, use mock fleet |
| `ADBOARD_AUTO_SESSION` | unset | Auto-start session when a device comes online |
| `ADBOARD_ALLOWED_HOSTS` | unset | Comma-separated host names (for example `adboard.local`) allowed to load the token without a password. IP addresses and `localhost` are always allowed |
| `ADBOARD_MAX_VIRTUAL_DISPLAYS` | `1` | Extra Android displays (virtual displays) allowed per phone, 1 to 4. Can also be set in Settings, which takes priority. See [virtual-display.md](virtual-display.md) |
| `ADBOARD_OCR_MODELS` | vendored `tools/ocr` / `vendor/ocr` | Folder with `text-detection.onnx` and `text-recognition.onnx` (or the older `.rten` pair) for macro text steps |
| `ADBOARD_OCR_ENGINE` | unset | `ocrs` or `paddle`: the text engine to use. Unset, it is chosen in Settings. See [Text engines](macros.md#text-engines) |
| `ADBOARD_PADDLE_MODELS` | vendored `tools/ocr-paddle` / `vendor/ocr-paddle` | Folder with PaddleOCR's `detection.onnx`, `recognition.onnx` and `recognition.yml` |
| `NEXT_PUBLIC_AGENT_URL` | unset | UI → **controller** base URL |
| `HTTPS_PROXY` / `NO_PROXY` | unset | Proxy for outgoing notifications (`http://` proxies), and the hosts to reach without it. See [monitoring.md](monitoring.md#delivery) |

More flags the agent reads (checked against `crates/adboard-agent/src`):

| Variable | Default | Purpose |
|---|---|---|
| `ADBOARD_TOKEN` | unset | The shared token that remote agents and scripts send (`x-adboard-token`); it is full control, so keep it secret and use it with a password. It does not protect an install that has no account (that is what the "only this computer" rule does) |
| `ADBOARD_ALLOW_OPEN_LAN` | unset | `1` lets other computers on the network fetch a token and set the first password while no account exists (the old behaviour) |
| `ADBOARD_ALLOW_PLAINTEXT_MESH` | unset | `1` lets the agent token cross a non-private network over `ws://` / `http://` |
| `ADBOARD_SESSION_IDLE_HOURS` | `168` | A sign-in nobody uses for this long ends |
| `ADBOARD_PASSWORD` / `ADBOARD_USERNAME` | unset / `admin` | First account; see [Remote access](remote-access.md) |
| `ADBOARD_RESET_PASSWORD` | unset | `1` with `ADBOARD_PASSWORD` replaces a forgotten password |
| `ADBOARD_AUTH_FILE` | `config\auth.json` in the data folder | Where the accounts are stored. The other `auth.*` files sit next to it and move with it |
| `ADBOARD_ALLOW_PROXY_WITHOUT_PASSWORD` | unset | `1` skips the password requirement behind a proxy (for example Cloudflare Access) |
| `ADBOARD_PUBLIC_ORIGIN` / `ADBOARD_WEBAUTHN_RP_ID` | unset | The public address (passkey origin and RP ID, `Secure` cookies, redirects); see [Sign-in](auth.md) |
| `ADBOARD_TRUST_PROXY` | `off` | Whose `X-Forwarded-*` headers are believed: `off`, a number of proxies, or IPs/CIDRs (`loopback`) |
| `ADBOARD_AUTH_BYPASS_LOCALHOST` | on (off when a public origin or trusted proxy is set) | No sign-in for direct visits from the ADBoard computer |
| `ADBOARD_SESSION_TTL_HOURS` | `720` | Sign-in lifetime |
| `ADBOARD_PERSIST_SESSIONS` | `1` | `0` keeps sign-ins in memory only, so every restart signs everyone out ([auth.md](auth.md#sessions-and-cookies)) |
| `ADBOARD_BASE_PATH` | unset | Prefix for the login redirect and cookie path |
| `ADBOARD_AUTH_LOG_FILE` / `_MAX_MB` / `_KEEP` / `_BYPASS_WINDOW_SECS` | `logs/auth.jsonl` / `5` / `5` / `600` | The sign-in log and its rotation |
| `ADBOARD_DEV_ORIGINS` | `http://127.0.0.1:3847,http://localhost:3847` | Comma-separated origins allowed by CORS (the dev UI) |
| `ADBOARD_CONNECT_DISPLAY_SIZE` | unset | `WxH` (for example `1080x1920`) set with `wm size` when a phone comes online; `native` or `reset` leaves phones alone. The agent resets it when the phone disconnects |
| `ADBOARD_WIRELESS` | `config\wireless_devices.json` | File of saved wireless endpoints restored at start |
| `ADBOARD_FILES` | `files` in the data folder | Folder for Downloads, APKs, Recordings and Screenshots |
| `ADBOARD_MACRO_SCREENSHOT_LIMIT` | `5000` | Files a phone's Screenshots folder may hold before a macro's screenshot step refuses to add one; 0 is no limit. Nothing is deleted |
| `ADBOARD_TEMP` | `temp` in the data folder | Staged APKs, file transfers and upload chunks |
| `ADBOARD_APP_DATA_DIR` | `adboard-data` beside the executable | The app folder: the default data location and the target of the Switch button ([storage.md](storage.md)) |
| `ADBOARD_ADB_TRACK` | on | `0` / `off` turns off the `adb track-devices` stream (the poll then runs alone, every 2 s) |
| `ADBOARD_ADB_TRACK_ADDR` | `127.0.0.1:5037` (or `ANDROID_ADB_SERVER_PORT`) | Where the adb server listens, for the `track-devices` stream |
| `ADBOARD_IOS_BACKEND` | by iOS version | `native` or `legacy` forces how every iPhone is driven ([ios2.md](ios2.md)) |
| `ADBOARD_IOS_PASSTHROUGH` | on | `0` converts every iPhone's video to H.264, also for browsers that can decode its HEVC ([ios2.md](ios2.md#hevc-in-the-browser)) |
| `ADBOARD_IOS_FPS` / `_SCALE` / `_QUALITY` | `30` / `70` / `60` | The picture WebDriverAgent is asked for ([ios.md](ios.md#the-picture)) |
| `ADBOARD_IOS_TOOLS` / `ADBOARD_IOS_PYTHON` | `tools/ios` in the data folder / its own environment | Folder of the iPhone tools; a Python of your own with pymobiledevice3 |
| `ADBOARD_USBMUXD_ADDRESS` | `/var/run/usbmuxd`, on Windows `127.0.0.1:27015` | Where the **Settings → iPhone tools** check looks for Apple's USB service (`unix:/path` or `ip:port`). It changes that check only |

Testing only: `ADBOARD_MOCK_COUNT` (number of mock phones), `ADBOARD_MOCK_IOS=1` (add a mock iPhone; `hevc` gives it the video of one on iOS 27, needs an ffmpeg with x265), `ADBOARD_ICON_FIXTURE_APK` (read every app's icon and name from this APK), `ADBOARD_MOCK_VITALS=1` (change one mock phone's CPU every 2 s), `ADBOARD_TESTPATTERN_FPS` (test pattern frame rate), `ADBOARD_QUIET_MIN_SECS` and `ADBOARD_QUIET_TICK_MS` (shorten the Quiet Mode Loop's minimum quiet time and its check period).

## API surface

Every route needs the token in `x-adboard-token` (a WebSocket sends it as the subprotocol `adboard-token.<hex>`, or `?token=`), except the ones marked *open* and the account routes at the end. **Who** is the least a person needs: *signed in* (the answer holds only phones they may see), *View*, *Control* or *Full Admin* on each phone named, or *Global Admin*. The shared `ADBOARD_TOKEN` counts as a Global Admin. The levels are explained in [Sign-in](auth.md#users-groups-and-access); the rules are one table in `crates/adboard-agent/src/api/guard.rs`, and a test fails for a route that is missing from it.

`{id}` is a phone's `id` or serial. A [virtual display](virtual-display.md) has its own, such as `R5CW90ABC1#vd1`; write the `#` as `%23`. What is asked of a phone on another computer is passed on to that computer's agent, except copying files (`/api/device/push`, `/api/device/pull`) and app icons and names (`/api/apps/…`): those work for phones on this computer only.

### Phones and streams

| Method | Path | Who | Notes |
|---|---|---|---|
| GET | `/health` · `/api/health` | *open* | Role, host id, adb/scrcpy/inject, registered agent count, `instance` (new at every start), `uptimeSecs`, `ready` (the first look at the phones is done); on an agent also `controllerLink` (`state` connecting / connected / retrying, `failures`, `connections`, `lastError`, `lastConnectedMs`, `nextAttemptMs`) |
| GET | `/api/devices` | signed in | Merged fleet (local + agents) |
| GET | `/api/devices/{id}/info` | signed in | Device management → Information for one phone; `?refresh=1` reads it again. Also answers for an unplugged phone, from its last snapshot |
| GET | `/api/device-info` | signed in | The snapshots of phones that are not connected now |
| GET | `/api/hosts` | signed in | Local + registered agents |
| GET | `/api/sessions` · `/api/sessions/{id}` | signed in · View | State of the live streams, or of one (the page reads only the whole list) |
| POST | `/api/sessions/{id}/start` | View | Start the phone's stream. The page has no call for it: opening the video socket starts it |
| POST | `/api/sessions/{id}/stop` · `/api/sessions/{id}/restart` | Control | Stop it, or start it again. The page has no call for these either: **Reconnect video** sends the `reconnect` operation |
| GET / POST | `/api/scrcpy/options` | signed in / Full Admin | Quality, audio and screen-off: `{targetIds, quality, audio, screenOff, maxSize?, videoBitRate?, maxFps?, codec?}` (`codec` is `h264` or `h265`; absent keeps it). The agent keeps one set for all its phones; the ones named restart or change at once, the others follow at their next start |

### Input

All `POST`, with `{mode, targetIds, …}` (`mode` is `selected`, `multi` or `all` and only labels the request: `targetIds` decides who gets it). Positions are 0 to 1 across the screen.

| Path | Who | Body |
|---|---|---|
| `/api/input/tap` | Control | `normalized: {x, y}` |
| `/api/input/pointer` | Control | One finger or mouse event: `phase` (`down`, `move`, `up`, `cancel`, `hover`, `leave`), `normalized`, `frameWidth`, `frameHeight` (the decoded picture), `tool` (`finger` or `mouse`) |
| `/api/input/gesture` | Control | `strokes`: timed single or multi-touch (`pointer` 0–9, `startMs`, `durationMs`, `points`), played on the agent; every finger is released |
| `/api/input/nav` | Control | `action: {type}`: `back`, `home`, `recent`, `volume_up`, `volume_down`, `power`, `mute`, `wake` |
| `/api/input/text` | Control | `text`, typed into the focused field |
| `/api/input/key` | Control | `action` (`down` or `up`), `keycode` (Android), `repeat`, `metastate` |
| `/api/input/clipboard` | Control | `text`, and `paste: true` to paste it as well |
| `/api/input/clipboard/pull` | Control | Answers with each phone's clipboard |
| `/api/input/refresh` | View | Asks for a new keyframe; optional `reason` for the log (see [Keyframe requests](#keyframe-requests-retries-and-the-storm-brake)) |
| `/api/input/install` | Full Admin | The APK as the request body, a staged upload (below), or a file already in Files: `x-adboard-host-file` with its percent-encoded path and no body (Global Admin only, up to 256 MB). Headers: `x-adboard-filename` (not with a file in Files), `x-adboard-targets` (comma-separated ids), `x-adboard-mode` |

### Leader and followers

The page drives the leader over the routes above and hands each input to the agent as a step (see [Leader and followers](guide/control.md#leader-and-followers)). A session belongs to the account that started it; others get 404.

| Method and path | Who | Body |
|---|---|---|
| `GET /api/follow` | Signed in | Answers `{session}`: the caller's session, or `null` |
| `POST /api/follow` | Control on every phone named | `leader`, `targetIds` (the leader and the followers), optional `timeoutSecs` (3–120, default 15) and `similarity` (0.5–0.95, default 0.8). Ends the caller's earlier session |
| `POST /api/follow/{id}/steps` | Its owner, with Control on the leader | `kind`: `gesture` (`strokes`), `nav` (`action`), `text` (`text`) or `key` (`keycode`, `metastate`); `references`: up to 4 pictures of the leader's screen, best first (`image` PNG base64, `screenWidth`, `screenHeight`, `roi`, optional `anchor`). No pictures: every follower stops at the step |
| `POST /api/follow/{id}/followers/{deviceId}` | Its owner, with Control on that phone (not needed to remove) | `action`: `retry`, `send`, `skip` or `remove` |
| `DELETE /api/follow/{id}` | Its owner | Ends the session |

A follower's right to the phone is checked again before each step is sent to it. A follower more than 200 steps behind is dropped.

### Device operations and files

| Method | Path | Who | Notes |
|---|---|---|---|
| POST | `/api/device/command` | by operation | `{targetIds, op, arg?, arg2?}`: one result per phone. The operations are below |
| POST | `/api/device/push` | Full Admin | A file to phones: the body or a staged upload. Headers `x-adboard-filename`, `x-adboard-targets`, `x-adboard-dest` (folder, default `/sdcard/Download/`), `x-adboard-conflict` (`rename`, `overwrite` or `skip`) |
| GET | `/api/device/pull` | Full Admin | `?deviceId=&path=`: a file from a phone |
| PUT | `/api/uploads/{id}` | Full Admin of a phone | One chunk of a large upload (the page sends 32 MB, at most 64 MB) at `x-adboard-offset`. The real call follows with `x-adboard-upload: {id}` and an empty body. At most 256 MB a file; staged files are removed after an hour |
| GET / POST / DELETE | `/api/host/files` | Global Admin | The Files folder on the ADBoard computer: list `?path=`, upload (`x-adboard-filename`, `x-adboard-dir`, `x-adboard-conflict`), delete `?path=` |
| POST | `/api/host/files/op` | Global Admin | `{op, path, dest}`: `mkdir`, `rename`, `move` or `copy` (the page sends only the first two) |
| GET | `/api/host/files/raw` | Global Admin | `?path=`: one file, with `Range`. A phone's own screenshots (`Screenshots/<serial>/`, with up to 3 folders below) and recordings (`Recordings/<serial>/`) also for Control on that phone |
| GET | `/api/apps/icon` · `/api/apps/meta` | View | An app's icon and name, read from the phone's APK and cached (`?serial=&package=`) |
| POST | `/api/shizuku/release` | Full Admin of a phone | Fetch or confirm the Shizuku-Next APK before installing it |
| GET / POST / DELETE | `/api/devices/wireless` | Global Admin | Saved Wi-Fi phones: list, connect `{address, port?, pairingPort?, pairingCode?}`, forget `{address}` |
| POST | `/api/devices/wireless/qr` | Global Admin | Start pairing by QR code; answers `{id, payload, svg}` |
| GET / DELETE | `/api/devices/wireless/qr/{id}` | Global Admin | How far that pairing is (`state`, `message`, `endpoint`), or cancel it |

Operations of `/api/device/command`:

| Who | Operations |
|---|---|
| View | `info`, `deviceInfo` (`full`), `packages` (`user`), `packageList`, `appDetail`, `activities` |
| Control | `launch`, `assistLaunch`, `forceStop`, `text`, `mute` (`on`, `off`, `status`), `rotate`, `screenshot`, `recordStart`, `recordStop`, `tap`, `swipe`, `longPress` |
| Full Admin | `reconnect`, `restartAdb`, `reboot`, `shutdown`, `stayAwake`, `forcePortrait` (`on`, `off`, `status`; with `on`, `arg2` is `lock`, the default, or `strict`), `displaySize`, `shell`, `intent`, `diag`, `files`, `filesDetail`, `mkdir`, `rename`, `copy`, `delete`, `uninstall`, `clearData`, `appState`, `appop`, `permission`, `standby`, `batteryExempt`, `netBlock`, `shizuku`, `tweak`, and anything unknown |

- **A custom ROM that names another phone.** For Samsung phones the model shown is the hardware's, read from `ro.boot.em.model`, the factory product code (`ril.product_code`) or the start of the bootloader version, not `ro.product.model`. Device → Information then shows "(spoofed)" and what the ROM reports, and the model name in lists ends in "(spoofed)". For other makers the model is left as the ROM says, and is only marked when both vendor partitions agree on a different one; that is a sign, not proof. The chip and RAM are also held against the [Open Phone Database](https://github.com/mahiepit/open-phone-database) (MIT; its chip and RAM come from the Google Play device catalog by way of an Apache-2.0 parser), for any maker: a chip the claimed model does not have, or RAM far outside what it was sold with, marks the phone "(spoofed)". ADBoard downloads the database (about 9 MB) from `cdn.jsdelivr.net` at its first start and weekly, and keeps what it needs in `device/phone-specs.json`; without it only the property checks run. Screen size is not compared, since the catalog often lists a lower one than the panel's. **Real hardware** on the same page lists what the kernel and drivers show: chip, CPU clusters, panel size, camera sensors, battery capacity and product code. A bootloader cannot tell a dual-SIM variant apart (`SM-G935F` for an `SM-G935FD`).
- `packageList` answers with JSON: each app's `package`, `versionName`, `versionCode`, `enabled` and `system`. The MCP tool `list_packages` uses it.
- `appDetail` to `tweak` (**Apps → Controls**, **Manage → Tweaks**) are described in [phone-controls.md](phone-controls.md). The phone app `/m/` has no Controls tab, so there they are reachable only through this route.
- `text`, `screenshot`, `recordStart` and `recordStop` have no button on Control; Shell Automation steps use them.
- Nothing in ADBoard sends `copy`, `tap`, `swipe` or `longPress`. `copy` copies a file on the phone (`arg` to `arg2`); the other three take fractions of the screen (`"0.5,0.5"`, swipe `"0.5,0.8,0.5,0.2"`), and the page uses `/api/input/*` instead. They are kept for scripts.

### Virtual displays

| Method | Path | Who | Notes |
|---|---|---|---|
| GET / POST | `/api/devices/{id}/virtual-display` | Full Admin | The phone's displays and limit; add one `{width?, height?, dpi?, startApp?, keepContent?, recreate?}` |
| GET / PUT | `/api/virtual-display` | Global Admin | Every display here and on the agents, each computer's limit in `hosts`; set this computer's limit `{maxPerPhone}` (`null` for the default) |
| PATCH / DELETE | `/api/virtual-display/{key}` | Global Admin | Open it again after a reconnect or not: `{recreate}`; close it |
| POST | `/api/virtual-display/{key}/launch` | Global Admin | Start an app on it: `{component: "package/.Activity"}` |

### Macros, screen text and shared data

| Method | Path | Who | Notes |
|---|---|---|---|
| GET / POST | `/api/macro/runs` | signed in / Control | Live runs and the queue; play a tab. Bodies and the other run routes are in [macros.md](macros.md#running) |
| POST | `/api/macro/runs/{tabId}/{stop\|pause\|resume\|forget}` | Global Admin | Every phone running that tab |
| POST | `/api/macro/devices/{id}/{start\|stop\|pause\|resume}` | Control | One phone |
| POST | `/api/macro/queue/{run\|stop}` | Global Admin | Play the saved queue from the start (409 while it is running), or end it |
| GET | `/api/macro/cron` | Global Admin | `?expr=&count=`: check a schedule and list its next runs |
| POST | `/api/macro/validate` · `/api/macro/convert` · `/api/macro/snapshot` · `/api/macro/preview` · `/api/macro/template` · `/api/macro/locate` | Global Admin | The flow studio, and a controller looking for pictures and elements on an agent's phones |
| GET | `/api/macro/hooks` | Global Admin | The schedules that have a web address |
| POST / DELETE | `/api/macro/hooks/{scheduleId}` | Global Admin | A new web address (the key is in this answer only); remove it |
| POST | `/hooks/macro/{scheduleId}` | the key | Start what that schedule plays: `Authorization: Bearer …` or `?key=`. See [macros.md](macros.md#when-something-happens) |
| GET | `/api/ocr/status` | signed in | Whether text steps can read screens here, and the text engines there are |
| PUT | `/api/ocr/settings` | Global Admin | `{engine}`: `ocrs` or `paddle` |
| POST | `/api/ocr/read` | View | The text on a phone's screen now: `{deviceId, area?, query?}` → lines with 0–1 boxes, and the query's matches |
| GET / PUT | `/api/store/{name}` | Global Admin | Shared macros, scripts, queue, schedules and settings (revisions; a stale save gets 409 with the current copy). Anyone signed in may read `macros` |
| GET | `/api/store/{name}/history` | Global Admin | Earlier saved versions |
| POST | `/api/store/{name}/restore` | Global Admin | Restore one: `{rev}` |

### This computer

| Method | Path | Who | Notes |
|---|---|---|---|
| GET | `/api/system/storage` | Global Admin | Data folder paths, saved files, migration result |
| POST | `/api/system/open-folder` | Global Admin | Open a data folder on the ADBoard PC: `{which}` |
| POST | `/api/system/backup` | Global Admin | Copy the data folder to `backups` |
| GET | `/api/system/instance` | Global Admin | The settings part of a [full backup](storage.md#full-backup), without secrets |
| POST | `/api/system/instance/check` | Global Admin | What restoring `{settings, mode}` would change (`mode`: `merge` or `replace`); changes nothing |
| POST | `/api/system/instance/restore` | Global Admin | Back up, then restore: the same body, with `confirm: "REPLACE"` for `replace` |
| POST | `/api/system/location` | Global Admin | Another data folder from the next start: `{path, mode}` (`use`, `move` or `switch`) |
| GET / PUT | `/api/node` | signed in / Global Admin | Controller or agent, and the address this agent gives its controller |
| GET / POST | `/api/controllers` | Global Admin | Saved controllers; add one |
| PATCH / DELETE | `/api/controllers/{id}` | Global Admin | Change or remove one |
| POST | `/api/controllers/{id}/test` | Global Admin | Try to reach it |
| POST | `/api/controllers/{id}/compare` | Global Admin | Its macros, scripts, apps and script groups beside the ones here ([storage.md](storage.md#moving-macros-between-controllers)) |
| POST | `/api/controllers/{id}/sync` | Global Admin | Move some: `{direction: "pull" or "push", items}`, with each item as `compare` listed it |
| GET | `/api/events` · `/api/events/summary` · `/api/events/macros` | Global Admin | Event history (filters, paging), 24-hour counts, results per macro ([monitoring.md](monitoring.md)) |
| POST | `/api/events/clear` | Global Admin | Delete it, or what is older than `{before}` |
| GET / PUT | `/api/notifications` | Global Admin | Channels, rules, quiet hours, health limits and delivery status (addresses and tokens are never returned) |
| POST | `/api/notifications/test` | Global Admin | Send a test message on one channel |
| GET / POST | `/api/notifications/push` | Global Admin | The browsers that get notifications; add this one |
| DELETE | `/api/notifications/push/{id}` | Global Admin | Remove one |
| GET / PUT | `/api/rules` | Global Admin | Automatic actions: what to do when something happens to a phone ([monitoring.md](monitoring.md#automatic-actions)) |
| GET / PUT | `/api/quiet-cycle` | Global Admin | The Quiet Mode Loop: `{intervalSecs, peekSecs}`, the quiet time and the 1 to 5 seconds the screen then comes on |
| POST | `/api/quiet-cycle/stop` | Global Admin | End it and put the phones back |
| GET | `/api/ios/devices` | signed in | iPhones and the step each one is at |
| POST | `/api/ios/devices/{id}/restart` · `/api/ios/devices/{id}/home` | Control | Start the phone's helper again; press Home as a test |
| GET | `/api/ios/tools` | Global Admin | What iPhones need on this computer |
| POST | `/api/ios/tools/{tool}/download` | Global Admin | Fetch one of them |
| POST | `/api/diagnostics/video` | signed in | A page's [report of a video problem](#control-socket-and-page-reports) |
| POST | `/api/diagnostics/video-snapshot` | Global Admin | A longer one, saved to a file. Nothing in ADBoard sends it any more |

### Sign-in and accounts

Details are in [auth.md](auth.md).

| Method | Path | Who | Notes |
|---|---|---|---|
| GET | `/api/bootstrap` | *open* | The page's token: only for a signed-in browser or a direct visit from this computer |
| GET | `/api/session` | *open* | Who is signed in, what they may open, the CSRF value |
| POST | `/api/login` | *open* | `{username, password}`. With two-step sign-in on: `401` with `codeRequired` and a `challenge` |
| POST | `/api/login/code` | *open* | `{challenge, code}`: the second step, with a code from the app or a recovery code |
| POST | `/api/login/passkey/options` · `/api/login/passkey/verify` | *open* | Sign in with a passkey: the challenge, then the answer |
| POST | `/api/login/setup` | *open* | A new person's one-time link: `{token, password}` |
| POST | `/api/logout` | *open* | Ends this browser's session |
| POST | `/api/account/password` | own account | `{currentPassword, newPassword, username?}`. With no account yet: sets the first one, from the ADBoard computer |
| POST | `/api/account/sessions/revoke-others` | own account | Sign out the person's other browsers |
| GET / POST | `/api/account/passkeys` | own account | List; add one, after `POST /api/account/passkeys/options` |
| PATCH / DELETE | `/api/account/passkeys/{id}` | own account | Rename or remove one |
| GET | `/api/account/two-step` | own account | Whether two-step sign-in is on, since when, and how many recovery codes are left |
| POST | `/api/account/two-step/setup` · `/api/account/two-step/enable` | own account | `{currentPassword}` gives a key and QR code; `{setupId, code}` turns it on and answers with the recovery codes, once |
| POST | `/api/account/two-step/disable` · `/api/account/two-step/recovery-codes` | own account | `{currentPassword}`: turn it off, or make new recovery codes |
| GET | `/api/auth/log` | Global Admin | The sign-in log |
| GET / PUT | `/api/auth/settings` · `/api/auth/mcp` | Global Admin | Access and proxy; the MCP server |
| POST | `/api/auth/mcp/token` | Global Admin | A new MCP token, shown once |
| GET / POST | `/api/users` | Global Admin | Accounts; add one |
| PATCH / DELETE | `/api/users/{id}` | Global Admin | Change or delete one |
| POST | `/api/users/{id}/password` · `/api/users/{id}/setup-link` | Global Admin | Set a password, or make a new one-time link |
| GET | `/api/users/{id}/access` | Global Admin | The person's level on every phone, and where it comes from |
| GET | `/api/users/{id}/passkeys` | Global Admin | Their passkeys; `DELETE /api/users/{id}/passkeys/{passkey}` revokes one |
| DELETE | `/api/users/{id}/two-step` | Global Admin | Turn two-step sign-in off for somebody who is locked out |
| GET | `/api/users/directory` | Full Admin of a phone or group | Names for building an access list. Nothing in ADBoard calls it |
| GET / POST | `/api/groups` | signed in / Global Admin | The groups the person administers; add one |
| PATCH / DELETE | `/api/groups/{id}` | Full Admin of the group / Global Admin | Name and colour; delete |
| PUT | `/api/groups/{id}/members` | Full Admin of the group | `{add, remove}` |
| GET / PUT | `/api/groups/{id}/access` | Full Admin of the group | Who has which level through it |
| GET / PUT | `/api/phones/{id}/access` | Full Admin | Who has which level on the phone |
| PUT | `/api/phones/{id}/meta` · `/api/phones/{id}/groups` | Full Admin | The phone's name, notes and tags; the groups it is in |

`/api/account/*` and `/api/auth/*` do not use the token: they go by the session cookie or a direct visit from this computer, and a change there also needs the `x-adboard-csrf` value from `/api/session` and a request from the same origin. The shared token alone gets 401 on them.

### WebSockets

| Path | Who | Notes |
|---|---|---|
| `/ws` | signed in | The page's live feed, JSON with a `type`: `devices`, `device_updated`, `hosts`, `session_updated`, `clipboard`, `macro_flow`, and for admins `tap_result`, `nav_result`, `notice`. `/ws/events` is the same socket under an older name; nothing in ADBoard opens it |
| `/ws/agent` | `ADBOARD_TOKEN` | Agent registration / heartbeats / command proxy |
| `/ws/devices/{id}/video` | View | Status JSON + Annex-B H264, or an iPhone's own HEVC with `?codecs=hevc` ([ios2.md](ios2.md#hevc-in-the-browser)); remote proxied via agent `http_base` ([below](#video-h264-over-websocket)) |
| `/ws/devices/{id}/audio` | View | The phone's sound while **Audio** is on. Text: status JSON (`stream`, `note`, `codec`, `sampleRate`, `channels`, `framing`, `description` with the Opus header). Binary: 8 bytes big-endian time in µs, then one Opus packet |
| `/ws/devices/{id}/logcat` | Full Admin | Live logcat: first message `{package, level}`, then `{lines}` batches (proxied) |

`/mcp` (POST) is the [MCP server](mcp.md); it has its own bearer token.

## Video (H264 over WebSocket)

`WS /ws/devices/{serial}/video`:

| Frame | Meaning |
|---|---|
| **Text** JSON | `VideoStatusFrame`: `stream`, `backend`, and optional `codec`, `codecString`, `width`, `height`, `framing` and `catchUp` (HEVC only: how many of the next pictures lead up to the current one) |
| **Binary** | One **Annex-B** access unit (start-code NALs; keyframes carry their parameter sets): H264, or HEVC when `codec` says so |

HEVC is only sent for an iPhone on iOS 27 or an Android phone whose stream options say `codec: h265`, and only to a page that opened the socket with `?codecs=hevc`; see [ios2.md](ios2.md#hevc-in-the-browser).

The UI decodes the frames with **WebCodecs** `VideoDecoder` and draws them on a canvas. Switching the active device only changes the video subscription, so agent sessions stay up.

### Keyframe requests, retries and the storm brake

`POST /api/input/refresh` takes an optional `reason` (`connect`, `decode-backlog`, `stall`, ...). The agent shares one scrcpy `RESET_VIDEO` between requests that arrive before its keyframe has come out, spaces resets of one phone at least 0.8 s apart, and answers a storm (four or more resets of one phone in ten seconds) by slowing that phone to one every 4 s and logging who asked. A reset is never sent before a new stream's first frame, because scrcpy-server dies on one. A socket still holding back delta frames after 2 s asks again only while the phone's session is `streaming`; while it is `starting` or `error` it logs why, at most every 10 s. A phone whose start failed is retried by the agent after 3, 6, 12 and 24 s and then every 30 s, only while it is online and has a viewer; each retry first runs `pkill -f com.genymobile.scrcpy.Server` on the phone.

### Control socket and page reports

Each phone's scrcpy control socket carries touches, keys, text, clipboard and keyframe requests. Keyframe requests go ahead of everything queued. A finger or mouse move that finds the queue full is dropped (the next one supersedes it); a down, up or cancel waits. A message that waited a second or more is logged once per 10 s as `scrcpy control socket is backed up`. The page also sends one request at a time and, while one is on its way, keeps only the newest move.

`POST /api/diagnostics/video-snapshot` takes a page's rolling video history (`trigger`, `page`, `link`, `pageEvents`, `perf`, `streams` with `samples` and `events`, at most 512 KB), adds the agent's side (`agent.sockets`: every open video socket or controller relay with `framesSent`, `lastFrameAgoMs`, `waitingForKeyframe`, `heldBack`, `lagged`; `agent.phones`: per phone the current producer and session state and a 15 s history), writes it to `logs/video-diagnostics-<UTC>-<trigger>.json`, next to `adboard.log` (the newest 50 snapshots are kept; other files in `logs/` are not touched) and answers `{"path": ...}`. Nothing in the page sends it any more (the automatic all-tiles-stalled save and `__adboardVideoDiagnostics()` were removed), so no new snapshot files are written.

`POST /api/diagnostics/video` takes a page's report of a video problem (`serial`, `event`, `pipeline`, `counters`, `lastClose`, ...). The agent logs it as one `WARN` line, `page reports a video problem`, at most 4000 bytes with the pipeline first, and does nothing else with it. Events: `pictures-arrive-none-shown`, `decode-backlog`, `decoder-rebuilt`, `decoder-fallback`, `hevc-given-up` (with `why`), `mse-stalled`, `no-heartbeat`, `socket-closed`, and `health-not-rendering`, `health-page-dropping`, `health-agent-holding` (the page's picture check found that stage stopped and repaired it); each at most once per phone every 15 s.

The video heartbeat (a status frame every 5 s) also carries `instance` (the agent process), `sourceFrames` (pictures the phone has produced), `sourceIdleMs` (since the last one), `sentFrames` (pictures sent on this socket), `heldBack`, `waitingForKeyframe`, and `resets`: the phone's keyframe resets (`sent`, `merged` into one outstanding, `expired` deadlines, `escalated` stream restarts, the `outstandingAttempt`, and `lastLatencyMs` from a reset to its keyframe). The page uses them to tell a still screen from an agent that holds a socket back.

### An idle viewer (not used by the current page)

The agent still understands this message, but the current page never sends it. A page whose viewer wanted no pictures would send `{"type":"viewer","active":false}` on the video socket. The agent then stops sending pictures on that socket; status frames, the 5 s heartbeat and WebSocket pings continue, so the connection is still watched. `{"type":"viewer","active":true}` brings the pictures back, starting with the cached SPS/PPS and keyframe and a request for a fresh one. An agent that does not know the message ignores it and the page drops the pictures itself. The connection is closed only when the viewer closes, the phone goes away, or the connection fails: no pictures, a still screen or an idle viewer never count as failure.

### How a video socket ends

The agent closes a video socket with an application close code and a short reason whenever it ends it itself, so the page can tell which layer failed. A close with no code (1005, 1006) means the connection itself failed. The page keeps the last close, a count per kind, the number of sockets opened and how long the last recovery took in `window.__adboardPerf.snapshot()` (open the page with `?perf=1`).

| Code | Reason | Layer |
|---|---|---|
| 4004 | unknown device | the phone is not known to this agent |
| 4005 | stream could not start | the phone's stream failed to start (the reason is in the status frame before it) |
| 4008 | client stopped reading | this browser did not take data for 30 s (a frozen tab) |
| 4009 | client sent nothing, not even a pong | this browser was silent for 70 s |
| 4010 | remote agent video unreachable | the controller could not open the remote agent's video socket (8 s limit) |
| 4011 | remote agent video link ended | the remote agent's video socket ended while the browser was connected |
| 4012 | video channel shut down | the agent stopped the phone's video channel |

The page itself closes a socket (the viewer closed, a refresh, a replaced connection) without any of these, and records why in `lastIntentionalClose`. A socket that stops sending its heartbeat for 15 s is closed by the page and recorded as `stale` (code 0). Each unexpected close is recorded with the phone, how long it was open, the code and reason, who ended it (`page`, `controller`, `remote-agent`, `network`, `server`), how long before it the last heartbeat and last picture arrived, whether the decoder had been rebuilt and that a reconnect follows. After 4004 (unknown phone) the page waits at least 10 s before asking again, and after 4005 at least 3 s. The agent logs the same facts when a video socket ends: seconds open, pictures sent, time since the last picture and heartbeat, whether the viewer was idle, and the close code the browser sent.

Keyframes: scrcpy's `RESET_VIDEO` restarts the phone's encoder, so the agent spaces requests for one phone at least 0.8 s apart. The first goes out at once; the others inside that time are sent as one request afterwards, so each viewer still gets a keyframe made after it asked. A socket opened after a phone's stream stopped or restarted is not replayed the earlier stream's cached SPS/PPS or keyframe.

### Synthetic test pattern (no phones / no scrcpy)

Default when scrcpy is missing (`ADBOARD_VIDEO_SOURCE=auto`):

```bash
ADBOARD_FORCE_MOCK=1 \
ADBOARD_VIDEO_SOURCE=testpattern \
cargo run -p adboard-agent
```

- Prefers live **ffmpeg** `testsrc` → raw H264 on stdout when `ffmpeg` is on `PATH` (or `FFMPEG_PATH`)
- Falls back to embedded fixture `crates/adboard-agent/fixtures/testpattern.h264` (360×640 loop)
- The session reports `backend` = `testpattern` and `stream` = `streaming`. It is a real video stream, not a placeholder image.

Opening the phone screen (or any client on the video WS) auto-starts the pump; closing the WS does **not** stop the session.

### Real scrcpy (raw H264 → WebSocket)

When **ADB** and **scrcpy-server** are available and `ADBOARD_VIDEO_SOURCE=auto|scrcpy`, session start:

1. `adb push` the server jar to the device  
2. `adb forward tcp:PORT localabstract:scrcpy`  
3. Runs the **standalone server** (not the GUI client) with:

```bash
CLASSPATH=/data/local/tmp/adboard-scrcpy-server.jar \
  app_process / com.genymobile.scrcpy.Server <version> \
  tunnel_forward=true audio=false control=true cleanup=false \
  raw_stream=true send_dummy_byte=true video_codec=h264 max_size=1280
```

4. TCP-connects the video socket and the control socket, then reads the one-byte handshake on the video socket (`adb forward` accepts before the device is listening, and scrcpy writes that byte only after both sockets are accepted). The bytes after that are **Annex-B access units**, published on the video hub (`backend: scrcpy`). Finger down, move, and up on the page are written to the control socket as scrcpy touch messages, in the decoded video's pixel size.

`raw_stream=true` is the current scrcpy-supported way to get a bare H264 socket (the client no longer supports `--record-format=h264`). Override version with `SCRCPY_SERVER_VERSION` if the jar filename does not include `vX.Y.Z`.

**USB host verify:**

```bash
# on a machine with adb + a phone + scrcpy release extracted
export ADB_PATH=$(which adb)
export SCRCPY_PATH=/path/to/scrcpy
export SCRCPY_SERVER_PATH=/path/to/scrcpy-server   # or scrcpy-server-v4.1
export ADBOARD_VIDEO_SOURCE=auto
cargo run -p adboard-agent
# UI → open online device → status shows backend: scrcpy / streaming + canvas frames
```

Without phones in this VM, CI uses the Annex-B reader + fixture path (`ADBOARD_SCRCPY_FIXTURE=1` forces `backend: scrcpy` with the embedded H264 loop).

## Temporary files and APK installs

Staged APKs, file pushes/pulls and upload chunks go to `temp/` in the data folder. Set `ADBOARD_TEMP` to use another folder.

APK installs use adb's normal (streamed) install first. If a phone rejects that (`splice failed: EINVAL … Performing Streamed Install`), ADBoard retries with `--no-streaming`, then with push + `pm install`.
