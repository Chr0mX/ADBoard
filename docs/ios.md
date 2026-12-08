# iPhone support (work in progress, USB first)

> iOS 27 and later use the native backend described in [ios2.md](./ios2.md). This page describes the pymobiledevice3 + WebDriverAgent backend that older iOS versions still use.

What exists on this branch, and what does not yet. Nothing here has been run on a real iPhone.

## Design

- An iPhone is a `Device` with `platform: "ios"` (Android phones leave the field out, so older agents and pages keep working). `androidVersion` holds the iOS version.
- Control goes through **WebDriverAgent (WDA)**, an app on the phone that takes W3C WebDriver HTTP calls on port 8100, reached over a USB forward. Starting it on the phone needs pymobiledevice3, a signed WDA app (free Apple ID: 7 days) and Developer Mode.
- The picture comes from WDA's MJPEG stream (port 9100): about 10–30 fps JPEG, no audio. The plan is to turn it into H.264 with ffmpeg and feed the existing Annex-B video path.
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
| Finding iPhones on USB (every 3 s, only when Python, pymobiledevice3 and Apple's USB driver are present) | `ios/manager.rs`, `ios/pmd3.rs` |
| Starting WebDriverAgent per phone and keeping it up (Developer Mode, Developer Disk Image, find the app, launch, USB forwards for 8100 and 9100, wait until it answers, check every 5 s, start again if it stops) | `ios/runner.rs` |
| `GET /api/ios/devices`, `POST /api/ios/devices/{id}/restart`, `POST /api/ios/devices/{id}/home` | `api/ios.rs` |
| **Manage → iPhone** tab: a checklist per phone with the fix for the step that is stuck, **Test Home** and **Restart** | `src/components/adboard/desk/ios-phones-card.tsx` |

## Tools and the web UI

The doctor lists four prerequisites. The agent downloads what it can; the person does the rest.

| Tool | Downloadable | Otherwise |
|---|---|---|
| Apple USB driver (usbmuxd) | No | Install iTunes from apple.com (not the Store version) or the Apple Devices app |
| ffmpeg | Windows only (BtbN build) | Install it with your package manager |
| pymobiledevice3 | Yes: creates `tools/ios/venv` and `pip install`s into it when Python 3.11+ (with `venv`) is on PATH. The doctor checks that `import pymobiledevice3` works | Install Python from python.org first |
| WebDriverAgent `.ipa` | Yes (Appium's release, repackaged with a `Payload/` folder) | none |

Downloads go to `tools/ios` in the ADBoard data folder, or to an existing `tools/ios`, `dist/windows/vendor/ios` or `vendor/ios` (`ADBOARD_IOS_TOOLS` overrides). Only https is allowed, from fixed addresses, one download at a time. The downloads follow the *latest* release, so they are not pinned to a checksum.

## How an iPhone comes up

`pymobiledevice3` (from the virtual environment `<tools>/venv`) does the work; the agent runs it as child processes, as the reference project does (ideas only, no code copied).

| Step | Command | If it fails |
|---|---|---|
| Find phones | `usbmux list --usb` | Phone not trusted: listed as *Unauthorized* with "Tap Trust" |
| Developer Mode (iOS 16+) | `amfi developer-mode-status` | "Turn on Developer Mode" |
| Developer Disk Image | `mounter auto-mount` (needs internet the first time) | message with the cause |
| Find WebDriverAgent | `apps list --type User` | "Download it in Settings > iPhone tools, install it with Sideloadly" |
| Start it | `developer dvt xcuitest <bundle>` (`--userspace` from iOS 17.4) | the runner's log, with a hint when the developer is not trusted or the 7-day signature ran out |
| USB forwards | `usbmux forward <port> 8100` and `9100` | "reconnect the cable" |
| Ready | WDA answers `/status` | after 90 s: the last log line |

Things only the person can fix (Trust, Developer Mode, installing WebDriverAgent) are retried every 5 s, so the phone comes up by itself once fixed. Other failures retry with a growing delay. Unplugging the phone stops its children. iOS 17.0–17.3 needs an administrator tunnel and is refused with "update to 17.4 or later". Logs: `<logs>/ios/ios-<udid>-*.log`.

The picture size of an iPhone starts as a placeholder (1170 × 2532) and becomes the WebDriverAgent screen size in points once known: only its shape matters until the video step.

If the agent crashes (not a normal exit), the Python children can keep running until the phone is unplugged.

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
| Home, volume up/down | the buttons; Power locks the phone |
| Back | an edge swipe from the left (iOS has no Back button) |
| Recent | App Switcher: swipe up and hold, or a double Home press on phones with a Home button |

Limits: WebDriverAgent plays a gesture per request, so there is no live drag (an item does not follow the pointer) and each action takes roughly 100-200 ms. A click is sent when the button is released. Multi-finger gestures are refused with a message. Typing needs a focused text field.

## Reaching WebDriverAgent

WebDriverAgent's HTTP server keeps a connection open after it answers, and so does the USB forward. ADBoard therefore reads each answer by its `Content-Length` (or its last chunk) and never waits for the connection to close; waiting for the close made the readiness check time out even though WebDriverAgent was running. If WebDriverAgent still does not answer within 90 s the message says which case it is: the forward cannot reach the phone's port 8100, the connection was accepted but nothing answered, or something that is not WebDriverAgent answered. Each readiness request may take up to 5 s.

## Not done yet

- Checks on a real iPhone: the command output formats come from the reference project and `pymobiledevice3` 11.50+; the parsers are tested on sample text and the whole path on a fake `pymobiledevice3`, not on a phone.
- Sending real pointer, key and text input to WDA (the client exists; the input handlers still go to scrcpy).
- Hiding the Android-only panels (Apps, Files, Shell, Developer) for iPhones in the UI.
- Real-device checks: fps, latency, several phones, a 7-day signature.

## Why a virtual environment

pymobiledevice3 needs pywin32 on Windows, and pywin32 only becomes importable through a `.pth` file. Python ignores `.pth` files in a `pip install --target` folder, so the first version of "Download tools" produced `No module named 'win32security'`. It now installs into `<tools>/venv`, and the doctor runs `import pymobiledevice3` to be sure. To use a Python you set up yourself, set `ADBOARD_IOS_PYTHON` to its `python` (pymobiledevice3 must be installed in it).

If the helper is broken, **Settings > iPhone tools** and **Manage > iPhone** say "Download it again" instead of showing a traceback, and the agent retries listing phones with a delay that grows from 3 s to 30 s instead of every 3 s.
