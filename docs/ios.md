# iPhone support (work in progress, USB first)

> iOS 27 and later use the native backend described in [ios2.md](./ios2.md). This page describes the pymobiledevice3 + WebDriverAgent backend that older iOS versions still use.

What exists, and what does not yet. **Nothing here has been run on a real iPhone.**

## Design

- An iPhone is a `Device` with `platform: "ios"` (Android phones leave the field out, so older agents and pages keep working). `androidVersion` holds the iOS version.
- Control goes through **WebDriverAgent (WDA)**, an app on the phone that takes W3C WebDriver HTTP calls on port 8100, reached over a USB forward. Starting it on the phone needs pymobiledevice3, a signed WDA app (free Apple ID: 7 days) and Developer Mode.
- The picture comes from WDA's MJPEG stream (port 9100): about 10–30 fps JPEG, no audio. ffmpeg turns it into H.264 for the video path the Android phones use.
- Wireless AirPlay mirroring is not part of this: the reference project (`Chr0mX/iphone-mirror-windows`) is GPL-3.0 and ADBoard is MIT.

## Done

| Part | Where |
|---|---|
| `platform` on `Device` (Rust and TypeScript) | `crates/adboard-protocol/src/lib.rs`, `src/lib/devices/types.ts` |
| Mock iPhone, `ADBOARD_MOCK_IOS=1` adds it to the mock fleet | `crates/adboard-agent/src/mock.rs` |
| WDA client: session, size, tap, long press, swipe, text, Home, volume, lock, screenshot, with a retry when the session is lost | `crates/adboard-agent/src/ios/wda.rs` |
| Tools doctor and downloads | `crates/adboard-agent/src/ios/tools.rs`, `fetch.rs` |
| `GET /api/ios/tools`, `POST /api/ios/tools/{tool}/download` | `crates/adboard-agent/src/api/ios.rs` |
| **Settings → iPhone tools** card with a Download button per tool | `src/components/adboard/desk/ios-tools-card.tsx` |
| Android-only commands refuse an iPhone with a clear message | `crates/adboard-agent/src/device_manager/commands.rs` |
| Finding iPhones on USB: Apple's USB service is asked directly every 3 s, so a phone shows up without Python; a missing tool is reported in the phone's own status | `ios/manager.rs`, `ios/native/discover.rs` |
| Starting WebDriverAgent per phone and keeping it up (Developer Mode, Developer Disk Image, find the app, launch, USB forwards for 8100 and 9100, wait until it answers, check every 2 s, start again if it stops) | `ios/runner.rs` |
| The picture: MJPEG to H.264, started when a page watches | `ios/video.rs` |
| Taps, swipes, typing and buttons from the same routes as for Android phones | `ios/input.rs`, called by `session/mod.rs` |
| Helpers end with the phone and with ADBoard, also when it is killed | `ios/runner.rs`, `ios/tie.rs` |
| Android-only panels and controls are hidden or leave iPhones out, in both apps | `src/lib/devices/phone-kind.ts` (which phone can do what) |
| `GET /api/ios/devices`, `POST /api/ios/devices/{id}/restart`, `POST /api/ios/devices/{id}/home` | `api/ios.rs` |
| **Manage → iPhone** tab: a checklist per phone with the fix for the step that is stuck, **Test Home** and **Restart** | `src/components/adboard/desk/ios-phones-card.tsx` |

## Tools and the web UI

The doctor lists four prerequisites. The agent downloads what it can; the person does the rest.

| Tool | Downloadable | Otherwise |
|---|---|---|
| Apple USB driver (usbmuxd) | No | Install iTunes from apple.com (not the Store version) or the Apple Devices app |
| ffmpeg | Windows only (BtbN build) | Install it with your package manager |
| pymobiledevice3 | Yes: creates `tools/ios/venv` and `pip install`s into it when Python 3.11+ (with `venv`) is on PATH. The doctor checks that `import pymobiledevice3` works | Install Python from python.org first |
| WebDriverAgent `.ipa` | Yes (Appium's release in the version recorded in `scripts/deps.versions`, repackaged with a `Payload/` folder) | none |

Downloads go to `tools/ios` in the ADBoard data folder, or to an existing `tools/ios`, `dist/windows/vendor/ios` or `vendor/ios` (`ADBOARD_IOS_TOOLS` overrides). One download runs at a time.

**What a download is held to** (`ios/fetch.rs`): https only, and only from GitHub's own hosts (`github.com`, `release-assets.`, `objects.` and `raw.githubusercontent.com`), whatever a redirect says. The file is written as `<name>.part`, flushed to disk and renamed only when it is complete and right, so a broken download never has the final name.

| Download | Checked against | Why |
|---|---|---|
| WebDriverAgent | version `WDA_PINNED` in `scripts/deps.versions` and its SHA-256 in `scripts/deps.sha256`, built into the agent | Appium's release files do not change. To move on: record the new version and sum, then build the agent again |
| ffmpeg (Windows) | https and host only | BtbN replaces the file under the same address with every build, so a recorded sum would soon refuse every download |
| pymobiledevice3 | pip's own check against the package index | A full list of hashes would differ per system and Python version |
| Developer Disk Image (iOS 27+, [ios2.md](./ios2.md)) | https and host only | The files behind the address change with each Xcode release. The phone only takes them after Apple's signing server has signed them for it |

## How an iPhone comes up

`pymobiledevice3` (from the virtual environment `<tools>/venv`) does the work; the agent runs it as child processes, as the reference project does (ideas only, no code copied).

| Step | Command | If it fails |
|---|---|---|
| Find phones | none: the agent asks Apple's USB service itself | Phone not trusted: listed as *Unauthorized* with "Tap Trust" |
| Developer Mode (iOS 16+) | `amfi developer-mode-status` | "Turn on Developer Mode" |
| Developer Disk Image | `mounter auto-mount` (needs internet the first time) | message with the cause |
| Find WebDriverAgent | `apps list --type User` | "Download it in Settings > iPhone tools, install it with Sideloadly" |
| Start it | `developer dvt xcuitest <bundle>` (`--userspace` from iOS 17.4) | the runner's log, with a hint when the developer is not trusted or the 7-day signature ran out |
| USB forwards | `usbmux forward <port> 8100` and `9100` | "reconnect the cable" |
| Ready | WDA answers `/status` | after 90 s: the last log line |

Things only the person can fix (Trust, Developer Mode, installing WebDriverAgent) are retried every 5 s, so the phone comes up by itself once fixed. Other failures retry with a growing delay. Unplugging the phone stops its children (WebDriverAgent's launcher, both USB forwards and ffmpeg). iOS 17.0–17.3 needs an administrator tunnel and is refused with "update to 17.4 or later". Logs: `<logs>/ios/ios-<udid>-*.log`.

The picture size of an iPhone starts as a placeholder (1170 × 2532) and becomes the WebDriverAgent screen size in points once known: only its shape matters until the video step.

**The children end with ADBoard.** On a normal stop the agent ends them itself. When it crashes or is killed it cannot, so on Linux and macOS each Python helper watches a pipe to the agent and ends when that closes, and ffmpeg ends when its input or output closes. On Windows the helpers are in a Job Object that Windows empties when the agent is gone. The Linux way was checked by killing the agent with stand-in phones; the Windows way is compiled but has not been run.

## The picture

`WebDriverAgent :9100 (USB forward) -> ffmpeg -> ADBoard's H.264 path -> browser`. ffmpeg reads WebDriverAgent's MJPEG stream and encodes H.264 with a keyframe every second (`ios/video.rs`), so a viewer that joins late waits at most a second and no frontend change was needed. The `fps` filter repeats the last picture, so a still screen still produces frames. Encoding uses one thread because `zerolatency` otherwise splits each picture into several slices, which the browser's decoder rejects (it showed as a green picture in the first test; a test now checks one slice per picture).

- WebDriverAgent is asked for 30 fps, 70 % size and JPEG quality 60. Change with `ADBOARD_IOS_FPS`, `ADBOARD_IOS_SCALE`, `ADBOARD_IOS_QUALITY`. These are first guesses: the real rate depends on the phone.
- The stream starts when a page watches the phone and WebDriverAgent is ready. If it is not ready, or ffmpeg is missing, the phone's status says so (for ffmpeg: Settings > iPhone tools > Download) and ADBoard tries again while a page watches.
- WebDriverAgent gets a new port each time it starts, so the stream starts again when it does. When the phone turns between portrait and landscape the stream starts again too (the encoder's size is fixed).
- No audio. Protected (DRM) video may show black.

## While it starts

A step that is still working (finding the phone, mounting the disk image, starting WebDriverAgent) shows on the phone's tile as "Starting the iPhone: ..." and is not an error; the text follows the steps live and the picture starts by itself when WebDriverAgent is ready. Only a stuck step (Trust, Developer Mode, WebDriverAgent missing, expired signature) is shown as an error, with what to do.

The disk image is mounted by `mounter auto-mount`, which downloads the image the first time. Its last output line is shown as progress. If it has not finished after 5 minutes ADBoard stops it and says to unlock the phone and check the internet connection; it is tried again after pressing Restart. Every command and the end of its output is written to `logs\ios\commands.log`, and the mount's full output to `logs\ios\ios-<udid>-mount.log`.

## Taps, swipes and typing

Control sends input to an iPhone through WebDriverAgent (`ios/input.rs`); the same routes, buttons and macros as for Android phones.

| Page action | What the iPhone gets |
|---|---|
| Click | a tap |
| Press and hold for 0.5 s or more without moving | a long press |
| Drag | a swipe, sent when the button is released, taking as long as the drag took (60 ms to 1.5 s) |
| Macro / scroll gesture with one finger | that path, with its timing |
| Typing, paste | typed into the focused field (a paste types the text; the clipboard itself is not shared) |
| Enter, Backspace, Tab, Space | the same key; other special keys are ignored |
| Home, volume up/down | the buttons; Power is shown as **Lock** and locks the phone |
| Back | an edge swipe from the left (iOS has no Back button) |
| Recent | App Switcher: swipe up and hold, or a double Home press on phones with a Home button |
| Rotate, Mute, Wake | not offered: they need iOS 27 ([ios2.md](./ios2.md)) |

Limits: WebDriverAgent plays a gesture per request, so there is no live drag (an item does not follow the pointer) and each action takes roughly 100-200 ms. A click is sent when the button is released. Multi-finger gestures are refused with a message. Typing needs a focused text field.

## Reaching WebDriverAgent

WebDriverAgent's HTTP server keeps a connection open after it answers, and so does the USB forward. ADBoard therefore reads each answer by its `Content-Length` (or its last chunk) and never waits for the connection to close; waiting for the close made the readiness check time out even though WebDriverAgent was running. If WebDriverAgent still does not answer within 90 s the message says which case it is: the forward cannot reach the phone's port 8100, the connection was accepted but nothing answered, or something that is not WebDriverAgent answered. Each readiness request may take up to 5 s.

## Not done yet

- Checks on a real iPhone: the command output formats come from the reference project and `pymobiledevice3` 11.50+; the parsers are tested on sample text and the whole path (including input through `/api/input/*`) on a fake `pymobiledevice3` and a fake WebDriverAgent, not on a phone.
- Real-device checks: fps, latency, several phones, a 7-day signature.
- Apps, files, shell, logcat, screen size, stream options, virtual displays and reading the screen (text steps, flows, the MCP screenshot): they need adb or scrcpy, which an iPhone does not have. The page leaves iPhones out of the lists of the Android-only tabs and says so; the agent refuses them with the reason.

## Why a virtual environment

pymobiledevice3 needs pywin32 on Windows, and pywin32 only becomes importable through a `.pth` file. Python ignores `.pth` files in a `pip install --target` folder, so the first version of "Download tools" produced `No module named 'win32security'`. It now installs into `<tools>/venv`, and the doctor runs `import pymobiledevice3` to be sure. To use a Python you set up yourself, set `ADBOARD_IOS_PYTHON` to its `python` (pymobiledevice3 must be installed in it).

If the helper is broken, **Settings > iPhone tools** and **Manage > iPhone** say "Download it again" instead of showing a traceback. When Apple's USB service does not answer, the agent asks again with a delay that grows from 3 s to 30 s.
