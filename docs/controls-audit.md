# Controls audit: phone farm, scrcpy and automation

Every requested control, mapped to the code that implements it. **Existing** controls were left as they were; **Added** ones are new.

Testing used the mock fleet (`ADBOARD_FORCE_MOCK=1`) in Chromium at desktop and phone widths. Items marked **device** still need a check on real phones.

## 1. Bottom taskbar (phone layout)

| Control | Status | Where / how |
| --- | --- | --- |
| Back, Home, Recent Apps | Existing | Android keys via `adb shell input keyevent` (`device-nav-bar.tsx`) |
| Minimize | Existing | Folds the phone Tools to the side key. Android has no minimize key. |
| Volume Down, Volume Up, Power | Existing | Android keys |
| Pinned tools | Existing + 4 added | Rotate, Fullscreen, Pop out and Quiet mode can now be pinned. The limit is 19, so every tool fits. The bar stays centred and scrolls when full. |

## 2. Phone-farm management

| Control | Status | Where / how |
| --- | --- | --- |
| Select All / Deselect All | Existing | Devices sidebar: "Select all" / "Clear" |
| Group Control | Existing | Saved groups (Shell Automation → Groups) as chips |
| Broadcast Input | Existing | Selected / Multi / All |
| Device Manager | Existing | Manage |
| Connect / Disconnect | Existing | Manage → Wireless: `adb pair`, `adb connect` and `adb disconnect`, plus QR pairing |
| Reconnect video, Restart ADB | Existing | Sidebar, Device actions (⋮), the phone's ⋯ menu and Manage, under the same two names and always after a question. In the sidebar, offline phones get `adb reconnect`. |
| Restart Device | Existing | Reboot, with confirmation |
| Install APK | Existing | APK tool, Apps drop zone, device menu |
| Uninstall APK | Existing | Apps → Packages → Uninstall (`pm uninstall`), after a question |
| File Transfer | Existing | Files panel: `adb push` / `pull`, browse, rename, delete |
| Sync Control | Existing (as fan-out) | Multi / All send one input to every target, and grid tiles mirror to the group. There is no master→follower mode, and none was added. |

## 3. Scrcpy screen and input

| Control | Status | Where / how |
| --- | --- | --- |
| Keyboard, Mouse / Cursor, Touch | Existing | Tools, toolbar, taskbar pins |
| Screen Rotation | **Added** | scrcpy `ROTATE_DEVICE` control message, op `rotate`. In More tools, the phone Tools, and as a pin. Needs the live screen to be running. (**device**) |
| Force portrait | **Added** | Op `forcePortrait`, Full Admin. Standard: `accelerometer_rotation 0` and `user_rotation 0`. Strict adds `wm fixed-to-user-rotation -d 0 enabled` (Android 12+) or `wm set-fix-to-user-rotation -d 0 enabled` (Android 10 and 11). Off puts back what the phone had. In the phone Tools, More tools and Manage → Actions; not a taskbar pin, like Stay awake. Android phones only, not virtual displays. (**device**) |
| Fullscreen | **Added** | Browser fullscreen; Esc leaves. Separate from Fill window, which is unchanged. Hidden where the browser has no element fullscreen (iPhone Safari). |
| Stay Awake | **Added** | `svc power stayon true/false`. The state is read back from `stay_on_while_plugged_in`. It does not change Screen off. (**device**) |
| Screen Off | Existing | scrcpy `SET_DISPLAY_POWER`. Different from Power off (`reboot -p`). |
| Quiet mode (all phones) | **Added** | One toggle for every online phone, whatever Selected / Multi / All says: screens off (scrcpy `SET_DISPLAY_POWER`; the mirror keeps working) and each phone's media sound muted (`cmd media_session volume --stream 3`). Turning it off restores each phone's previous volume. In floating Tools, More tools, Settings, and as a pin. Screen off needs that phone's live screen to be running. (**device**) |
| Screenshot, Screen Recording | Existing (no button on Control any more) | Shell Automation steps, and the operations `screenshot`, `recordStart` and `recordStop` ([reference](reference.md#device-operations-and-files)) |
| Quality Settings | Existing presets + **Custom added** | Now **Stream preset** in Settings → Stream, apart from the phones' display. Each preset shows its long edge, bitrate and FPS. Custom sends max stream resolution (120–4096, or 0 = the phone's current size), bitrate (0.25–40 Mbps) and FPS (5–120) to scrcpy-server, and the stream restarts. (**device**) |
| Clipboard Sync | Manual existing + **auto added** | "Sync clipboard" switch:<br>• Phone copies go to the PC clipboard.<br>• Ctrl/Cmd+V pastes the PC clipboard on the targets (scrcpy `SET_CLIPBOARD` with paste).<br>The browser must allow clipboard access (HTTPS or localhost); otherwise it says so and Ctrl+V goes through as a key. |
| Always on Top | **Added (touch control in Chrome and Edge on a computer)** | "Pop out", on the desktop page and in the phone app (`/m/`). Chrome and Edge on a computer open their own window for the big picture, which takes taps and drags. Everywhere else the live canvas goes into the system's view-only picture-in-picture window: `requestPictureInPicture` in Chrome on Android and from the grid, `webkitSetPresentationMode` in Safari on iPhone, iPad and Mac. Sound is not part of it. It opens from a Safari tab on a real iPhone; iOS refuses it to Home Screen apps, which continue in Safari. (**device** for the rest: see [the list](mobile-app.md#pop-out)) |

## 4. Automation and macros (one engine, running on the agent)

| Control | Status | Where / how |
| --- | --- | --- |
| Macro, Run / Play, Stop | Existing | Macros panel and dock |
| Pause | **Added** | Pauses before the next step. Phones stay reserved, and time limits don't count paused time. Stop works while paused. |
| Record Macro | Existing | "Record touches" / "Replay touches" |
| Auto | Existing | The Shell Automation section, Auto Clicker import/export, and Arrangement "Fit all" |
| Arrangement | Existing | Grid Arrangement strip, opened from the grid bar (the Tools-panel Arrangement button duplicated Grid view and was removed) |
| Stats | Changed | Shows or hides the stats line under the phone (Tools, taskbar pin, Settings). The floating Stats widget is gone. On a phone-width screen the line scrolls across; from 640px up it is static |
| Import / Export Config | Existing | `.adboard-macros.json` and Auto Clicker |
| Loop | Existing | Forever / cycles / time limit |
| Task Queue | **Added** | Macros → **Queue** (a page of its own beside Macros). Plays macros in order through the same runner. A failed tab is noted and the queue moves on. Stop ends the queue. Saved as tab ids only. |
| Scheduler | **Added** | Macros → **Schedules** (a page of its own). Plays a macro or the queue once, every N minutes, by a cron expression, or when a phone connects, an app crashes or a webhook is called. Runs on the agent, even with no browser open. A Once or Every slot missed while the agent was off runs once when it is back; a cron time missed by more than 5 minutes is skipped. |
| Shared macros | **Added** | Macros, the Shell Automation library (groups, variables), the queue, schedules and per-phone macro choices are kept on the agent (`adboard-data/` next to the executable, `/api/store/{name}`). Every browser on the same ADBoard sees and edits the same copy; each browser's storage is only a cache. When a browser's copy and the agent's differ, both are kept: tabs are joined by id, and the newer edit of the same tab wins. A browser holding only an empty starter never uploads it over real macros. |
| Versions | **Added** | Macros → Versions. The agent keeps the last 20 saved copies (`backups\history` in the data folder), and each browser keeps its last 5 copies from before a shared copy replaced them. Either can be restored; a restore is itself a new version, so it can be undone. Import / Export are unchanged. |
| Runs per phone | **Added** | Macros → **Phones** (a page of its own; also in the Macro dock). Each phone has its own macro (saved on the agent), its own Start / Pause / Stop and its own live status. Runs live on the agent (`/api/macro/runs`, `/api/macro/devices/{id}/start\|stop\|pause\|resume`), one per phone: a second start on a busy phone is refused. Different phones can play different macros at once. A run keeps going when every browser closes. Stopping, pausing, failing or disconnecting one phone leaves the others running. Before each step a run checks that its phone is still connected; if not, only that run ends ("Phone disconnected"). The tab Run card still works, and now starts one run per ticked phone, skipping busy ones. Runs end when ADBoard itself closes; the choices are kept, and runs are started again by hand. (**device**: real cable unplug) |
| Density matching | **Added** | Touch positions scale with resolution, so dpi does not move them; but games lay out their buttons in dp. **Phone display size & DPI** → "900 × 1600, 320 dpi" sets `wm size` and `wm density` on every online Android phone. A macro tab can store the dpi it was made at, with "Set this macro's phones to …". "Reset to each phone's own display size" resets both. Each asks first. (**device**) |

## iPhone Home Screen app

- **Installing:** iOS never shows an install prompt. Open the site in Safari, then Share → **Add to Home Screen** → keep **Open as Web App** on (iOS 26) → Add. Chrome/Edge on iOS 16.4+ have the same item in their Share menu. The item does not exist inside an already-installed Home Screen app, which has no browser bars. Settings → **Install on iPhone** shows these steps on iPhones.
- **Configuration:**
  - Manifest: `display: standalone`, `id`, `start_url` / `scope` "/". Served as `application/manifest+json` without sign-in.
  - Page: `apple-mobile-web-app-capable` with the black-translucent status bar, `viewport-fit=cover` and the theme colour.
  - Icon: an opaque 180×180 `apple-touch-icon.png`, also at the site root.
- **Bottom taskbar not responding in the Home Screen app (fixed).** Root cause: the floating Tools / Stats panels (Stats was a floating panel then; it is now a line under the phone) kept clear of the taskbar by a fixed 56 px reserve. In the Home Screen app the taskbar also sits above the home-indicator inset, so it is taller than that. A panel placed or dropped near the bottom then lay over the taskbar buttons and took their taps (reproduced in a simulated layout: Stats over Home, Recent, Minimize and the volume buttons). The panels now measure the taskbar itself, treat it as an obstacle, re-place when it changes size, and read safe-area insets from a probe element.
- **Touch diagnostics** (Settings → Control, or `?touchdebug=1`): marks each tap and shows which control received it, the events fired, and the viewport numbers iOS reports.

## 5. Floating UI and taskbar

Tools, taskbar customization, Stats, the Macro panel, Settings, Pin / Unpin, Collapse / Expand, Device Grid, Device Information, Device actions (⋮: Reconnect video, Restart ADB, Power off; formerly "Quick actions"), and the Fill / Minimize layout controls already existed and are unchanged.

In the phone Tools, Rotate, Fullscreen and Pop out sit with the other view tools, and Stay awake with the stream switches.

## Not verifiable here

- Real-phone behaviour of rotate, Force portrait (above all Strict, which phone makers may change), stay awake, custom bitrate / FPS and clipboard. The mock fleet returns mock results.
- Pop out on real devices. `scripts/pop-out-check.mjs` presses it in headless Chromium with the live test pattern, in Chromium's own way and with Safari's calls made up. That shows ADBoard's side only, not that iOS opens the window or keeps it running.
- Fullscreen on iOS (hidden there).
- A real cable unplug during a run. Tests simulate it with a phone going offline and with failing gestures.
- Macro runs after ADBoard (the agent) has closed: they stop with it, and nothing runs until it is started again.

## Lost macros after the shared-macros update (fixed)

**Root cause** (commit e5bcd89, `src/lib/sync/agent-store.ts`):
- On first load, a browser replaced its own macros with the agent's copy whenever the agent had any copy.
- After that, every save was shared, including saves of an untouched "Tab 1" starter. Switching the Macro dock's tab picker counts as a save.
- So a phone with an empty starter could make the starter the shared copy, and the PC then adopted it in place of its real macros.

**Fix:** sync merges instead of replacing; a starter is never uploaded over real macros; a browser backs up its copy before a shared copy replaces it; and the agent keeps earlier versions (Macros → Versions).

Macros already lost before the fix were browser data, not code, so they are re-imported from a saved `.adboard-macros.json` file (Macros → Import).
