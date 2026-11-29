# iPhone support (work in progress, USB first)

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

## Tools and the web UI

The doctor lists four prerequisites. The agent downloads what it can; the person does the rest.

| Tool | Downloadable | Otherwise |
|---|---|---|
| Apple USB driver (usbmuxd) | No | Install iTunes from apple.com (not the Store version) or the Apple Devices app |
| ffmpeg | Windows only (BtbN build) | Install it with your package manager |
| pymobiledevice3 | Yes, with `pip install --target` when Python 3.11+ is on PATH | Install Python from python.org first |
| WebDriverAgent `.ipa` | Yes (Appium's release, repackaged with a `Payload/` folder) | none |

Downloads go to `tools/ios` in the ADBoard data folder, or to an existing `tools/ios`, `dist/windows/vendor/ios` or `vendor/ios` (`ADBOARD_IOS_TOOLS` overrides). Only https is allowed, from fixed addresses, one download at a time. The downloads follow the *latest* release, so they are not pinned to a checksum.

## Not done yet

- Finding iPhones (usbmuxd), bringing WDA up, and the USB forwards.
- Sending real pointer, key and text input to WDA (the client exists; the input handlers still go to scrcpy).
- Video: MJPEG → ffmpeg → the Annex-B hub, with periodic keyframes so the reset gate works.
- Hiding the Android-only panels (Apps, Files, Shell, Developer) for iPhones in the UI.
- Real-device checks: fps, latency, several phones, a 7-day signature.
