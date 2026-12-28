# ADBoard architecture

ADBoard is a multi-device Android desk. The browser never talks to ADB or USB. A Rust binary owns discovery, sessions, video, and input. The Next.js UI is either served by that binary (Windows pack) or pointed at it in development.

## Processes

| Process | Path | Default port |
|---|---|---|
| Web UI | `src/` | 3847 (`next dev`) |
| Agent / controller | `crates/adboard-agent` | 3848 controller, 3849 agent |
| Shared types | `crates/adboard-protocol` | — |

The same binary is a **controller** (default) or an **agent** (`ADBOARD_ROLE=agent`). Controllers serve the API and UI, own local devices, and can aggregate remote agents over `/ws/agent`. Agents register with a controller and advertise an HTTP base for video proxy.

## Layout

```text
Application
├── Entry
│   ├── crates/adboard-agent/src/main.rs
│   └── src/app/page.tsx
├── Core (crates/adboard-agent/src)
│   ├── device_manager/     fleet, commands, input, transfers, virtual displays, QR pairing, mesh merge
│   ├── session/            scrcpy / testpattern lifecycle, one keyframe reset at a time per phone
│   ├── scrcpy_video.rs / video.rs
│   ├── scrcpy_control.rs
│   ├── audio.rs            second scrcpy server (does not restart H264)
│   ├── virtual_display.rs  which operation of a virtual display goes to its phone, to it, or nowhere
│   ├── ios/                iPhones: WebDriverAgent (iOS 26 and older) and ios/native (iOS 27+)
│   ├── hevc/               HEVC from a phone: passed to browsers that decode it, converted for the others
│   └── adb.rs / device_ops.rs / device_info.rs / host_files.rs / app_controls.rs / logcat.rs
├── Automation
│   ├── macro_runner/ + macro_automation.rs   touch macros, queue, schedules
│   ├── macro_triggers.rs / macro_resume.rs   schedules that wait for an event; macros resumed after a restart
│   ├── flow/ + ocr/        macros that react to the screen: text, pictures, the app's elements
│   ├── follow/             leader and followers: each follower gets an input when its screen matches the leader's
│   └── quiet_cycle/        the Quiet Mode Loop
├── Services
│   ├── api/mod.rs          HTTP + WS router, CORS; api/auth.rs checks the token, api/guard.rs who may use a route
│   ├── web_auth.rs / users.rs / access.rs / passkeys.rs / totp.rs / session_file.rs   accounts, sessions, access levels
│   ├── mcp/                MCP server at /mcp (its own token)
│   ├── events.rs / notify/     event history; Discord, ntfy, Telegram, webhook and browser notifications
│   ├── health.rs / auto_rules.rs / script_runner.rs   phone health limits, automatic actions and the scripts they play
│   ├── instance.rs         full backup and restore of the settings, from a fixed list without secrets
│   └── mesh.rs / mesh_client.rs / remote_events.rs / node.rs / controllers.rs / controller_sync.rs
├── UI (src)
│   ├── components/adboard/adboard-app.tsx      desktop page /
│   ├── components/adboard-m/mobile-app.tsx     phone app /m/
│   ├── components/adboard/phone-screen.tsx     the phone picture and its tools, used by both
│   ├── components/adboard/desk/*               the other tabs
│   ├── hooks/use-device-video.ts               one shared stream per phone (lib/video/hub.ts)
│   └── lib/api/{client,auth}.ts
└── Data (data_dir.rs, shared_store.rs, migrate.rs; see docs/storage.md)
    ├── <data folder>/macros                    one .json per touch macro
    ├── …/shell_scripts                         one .json per script
    ├── …/config, logs, backups, files, device, cache, tools, temp
    └── browser storage adboard-*               working copy, mirrored to config/
```

The data folder is `ADBoard` in the repository root for the Windows pack and `adboard-data` beside the executable otherwise; [storage.md](storage.md) has the exact rules.

## Critical paths

- **Video:** `WS /ws/devices/{serial}/video` sends text `VideoStatusFrame` then binary Annex-B access units. Handshake order for scrcpy is video socket, control socket, then the dummy byte. No `send_frame_meta` on the video path. Late subscribers request one keyframe (`RESET_VIDEO`) and drop P-frames until an IDR arrives.
- **Touch:** UI posts normalized points to `POST /api/input/pointer`. The agent maps each target with that device's decoded frame size and writes scrcpy `INJECT_TOUCH_EVENT`.
- **Auth:** Every `/api/*` and `/ws*` route requires `x-adboard-token` (on `/ws` paths the token travels as a WebSocket subprotocol, or as `?token=`). Without it only these answer: `/health`, `/api/health`, `/api/bootstrap`, `/api/session`, `/api/logout`, `/api/login` and everything under `/api/login/` (passkey sign-in, setup links), `/api/account/` (own password, passkeys, other sessions) and `/api/auth/` (sign-in log, access and MCP settings). They check for themselves who is asking: a session, a direct visit from this computer, the password, and `x-adboard-csrf` for changes. Three read-only downloads (`/api/host/files/raw`, `/api/device/pull`, `/api/apps/icon`) also accept a signed-in browser's cookie, so a plain link or `<video>` works. `/mcp` has its own bearer token ([mcp.md](mcp.md)). What a signed-in person may use is decided per route in one table (`api/guard.rs`), and a test fails for a route that is not in it. The UI reads its own token from `GET /api/bootstrap`; with no account yet that works only from the ADBoard computer itself (see [Sign-in](auth.md)). A WebSocket from another origin is refused. CORS allows `http://127.0.0.1:3847` and `http://localhost:3847` by default (`ADBOARD_DEV_ORIGINS`). `ADBOARD_TOKEN` is the shared token for remote agents.
- **Wireless:** Address pairing and QR pairing (`WIFI:T:ADB;…`) live under `/api/devices/wireless`. Saved endpoints restore on startup.

## Connection detection and recovery

- **Phones:** the agent keeps one record of which phones are connected, with a connection generation per phone (`device_manager/connections.rs`). Two sources feed it and it counts each change once: the `adb track-devices` stream, read straight from the adb server (`device_manager/tracker.rs`), and the `adb devices -l` poll (`watcher.rs`), which stays the authority and the fallback (every 2 s, every 6 s while the stream delivers). A change wakes the poll at once. A phone that dropped and returned between two polls moves its generation, so its stream is restarted once; retries and restarts begun for an older generation stop when they find the generation changed. The Quiet Mode Loop is told about the same events.
- **Agent to controller:** the agent retries with a growing, jittered delay (1 s up to 30 s, `backoff.rs`), resets it after a connection that held, closes a controller that has gone silent for 20 s, and runs one connection worker only. `GET /health` shows the state. The controller closes an agent connection silent for 45 s, cancels a connection that was replaced, and a replaced connection cannot remove its successor.
- **Browser:** the page never replaces a real phone list with sample phones. When the agent cannot be reached it keeps the last list, shows the phones that were online as `stale`, and says when the list was last confirmed; it retries with a jittered backoff and an out-of-order answer never overwrites a newer one (`src/lib/devices/fleet-state.ts`).

- **Events of an agent:** its hello says it can send them (`latestEvent`); the controller answers with the last one it has, the agent sends what came after and then each new one (`remote_events.rs`). An older controller never asks and an older agent never offers, so neither gets a frame it does not know.

## Operator vs developer

- Operators run `dist/windows/run.bat` (or Linux `adboard-agent` with `dist/windows/ui` beside it). The binary serves the static UI from disk and does not embed it or load `.env`.
- Developers run the agent and `NEXT_PUBLIC_AGENT_URL=… npm run dev` as described in the root README (and, for several computers, [deployment.md](deployment.md)).
