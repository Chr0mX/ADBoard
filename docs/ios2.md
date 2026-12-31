# iOS2: the native iPhone backend

Built on the branch `iOS2`, now part of `main`. **Nothing here has been run on a real iPhone.** Section "What is verified" says exactly what was and was not tested.

## Reference study: iPhone Link

Source: <https://github.com/kelvindaniyar/iphone-link>, **GPL-3.0**. Its current code is the Rust workspace `rust-v4` (Slint/DirectComposition desktop app, ~120 000 lines): `iphone-link-apple` (USB/CoreDevice/RemotePairing/AirPlay), `iphone-link-video` (Media Foundation HEVC decoding, D3D11), `iphone-link-desktop` (UI, OCR, input). What the study found:

- It does **not** implement Apple's protocols from scratch. It builds on the `idevice` crate (`=0.1.68`, pinned, from a `vendor/` folder that is **not in the repository**, so the project cannot be built from a clone), and adds its own large layers on top: a userspace TCP stack (`CdTcpRw`), an HTTP/2 + RemoteXPC `DisplayService` client (`physical_stream.rs`, 7 400 lines), an HEVC depacketiser and `hvcC` builder, native RemotePairing for Wi-Fi (SRP-6a 3072, OPACK, ChaCha20-Poly1305), DDI mounting for iPhone 11–14, an AirPlay receiver for iOS 17–26, and a Windows-only decoder/presenter.
- The screen path is: usbmuxd → lockdown pair record → `CoreDeviceProxy` tunnel → RSD → `com.apple.coredevice.displayservice` (`startmediastream`, audio first, then video on the same session) → plain RTP/HEVC on a UDP port inside the tunnel. Touch and keys use `com.apple.coredevice.hid.universalhidservice` and the Indigo HID events, which the phone only accepts while the media stream is open. It needs **iOS 27**; older phones get AirPlay (view only).
- Upstream `idevice` (MIT, https://github.com/jkcoxson/idevice) already contains the same building blocks as public API: `CoreDeviceProxy`, the software tunnel, `RsdHandshake`, `DisplayServiceClient` with the media negotiation, `HevcDepacketizer`, RTCP builders, `UniversalHidServiceClient` (touch, multitouch, keyboard), `IndigoHidClient` (buttons, keys), `OrientationServiceClient`, remote pairing and tunneld support.

## Licensing decision

ADBoard is MIT (`Cargo.toml`). iPhone Link is GPL-3.0, so **none of its code was copied or ported**: doing so would require ADBoard to be GPL-3.0. It was read to understand how the services fit together, and the same facts (service names, the audio-then-video session order, the HID gate) are documented in the MIT `idevice` crate's own tools, which this backend follows instead.

- **New dependency: `idevice =0.1.68`** (MIT, Jackson Coxson), with features `ring`, `usbmuxd`, `core_device`, `core_device_proxy`, `tunnel_tcp_stack`, `rsd`, `display_stream`, `mobile_image_mounter`, `tss`, `amfi`, `remote_pairing`, `xpc` (the last four are not used yet; they are what Wi-Fi pairing and the disk image need). `ring` is chosen over `aws-lc` so the MinGW Windows build needs no CMake.
- **New dependency: `plist 1`** (MIT, already in the tree through `idevice`).
- 570 crates were audited with `cargo metadata`: every licence is MIT, Apache-2.0, BSD, ISC, Zlib, Unlicense, CDLA-Permissive or a dual licence including one of them. The only licence containing a copyleft option is `r-efi` ("MIT OR Apache-2.0 OR LGPL-2.1-or-later"), used under MIT. No GPL/AGPL/LGPL-only crate is linked.
- `THIRD_PARTY_LICENSES.md` carries idevice's copyright and permission notice. `ios/native/session.rs` credits the `idevice` tools whose set-up sequence it follows.

## What was built

| Part | File | Notes |
|---|---|---|
| USB discovery without Python | `ios/native/discover.rs` | usbmuxd device list; name, model and iOS version through lockdown (readable without pairing); `trusted` = a pair record exists in Apple's USB service |
| Session: tunnel, screen stream, input | `ios/native/session.rs` | CoreDeviceProxy → software tunnel → RSD → DisplayService (audio stream, then video, same session id) → UDP RTP/HEVC → depacketiser; RTCP liveness every second; keyframe request (PLI+FIR); touch (single and multi-contact), keyboard, buttons. Runs on its own thread because `idevice`'s futures are not `Send` |
| HEVC feed | `hevc/feed.rs` | latest VPS/SPS/PPS + the pictures since the last keyframe, so a consumer can start at any time; counts size changes (rotation); ends with the session, so the converter and a recording finish when the phone is unplugged |
| HEVC to the browser | `hevc/passthrough.rs`, `hevc/pictures.rs`, `src/lib/video/hevc.ts` | the phone's NAL units are put together to whole pictures and sent as they are to pages that can decode HEVC ([below](#hevc-in-the-browser)) |
| HEVC → H.264 | `hevc/transcode.rs` | only while a page needs it: ffmpeg (`libx264`, 1 thread, one slice per picture, a keyframe every second) → ADBoard's existing `start_annexb_reader_pump` → `VideoHub` → WebSocket. No parallel streaming system |
| Input | `ios/native/input.rs`, `ios/native/keys.rs` | live touch that follows the pointer, up to five fingers for macros, Home / Power / volume buttons, Back (edge swipe), Recent (swipe up and hold), typing, Android keycodes → HID usages |
| Per-phone state machine | `ios/native/runner.rs` | Trust → connect → wait for the first picture → Ready; reconnects with backoff; same `PhoneState` as the WebDriverAgent runner, so **Manage → iPhone** and the tile text work unchanged |
| Backend choice | `ios/manager.rs` | iOS 27+ (or a version not known yet) → native; older → the earlier pymobiledevice3 + WebDriverAgent backend. `ADBOARD_IOS_BACKEND=native\|legacy` forces one |

Integration points reused as they were: `SessionManager::start` / `ensure_streaming` / `reap`, `VideoHub`, the WebSocket video route, `/api/input/*`, macros (`play_gesture_local`), the Manage → iPhone card, the Android-only command guard. Android code was not touched.

## Replaced, kept, removed

| Component | Decision |
|---|---|
| pymobiledevice3 subprocesses, WebDriverAgent, MJPEG | **Kept for iOS 26 and older**, where the native screen service does not exist. Not used on iOS 27+. Nothing was deleted, because the native path is unverified on hardware |
| ffmpeg | Still used for pages that cannot decode HEVC, and for screenshots and recordings. The Windows pack still does not bundle it (Settings → iPhone tools → Download) |
| Phone discovery | **Replaced**: the 3-second poll now uses usbmuxd directly for every phone (no Python needed to see a phone) |
| Python / pymobiledevice3 install | Only needed for iOS ≤ 26 phones |

## HEVC in the browser

The same path serves Android phones set to **H.265** (Settings → Stream, `codec` in `/api/scrcpy/options`): scrcpy runs with `video_codec=h265`, and its byte stream is cut into pictures here. An Android phone that turns goes on in the same stream; an iPhone's stream ends and starts again. The code is in `crates/adboard-agent/src/hevc/`. A phone that sends no H.265 picture within 8 seconds is given H.264 and is not asked again until the codec setting changes.

An iPhone on iOS 27 sends its screen as HEVC. Converting that to H.264 costs the ADBoard computer an encode for every phone: 17% of a processor core for the mock iPhone (590 × 1278 at 30 pictures a second), about a whole core for a test clip of 1290 × 2796 at 60. A page that can decode HEVC therefore gets the phone's own pictures, and nothing is converted for it.

- **Asking.** The page asks its browser once (`VideoDecoder.isConfigSupported`) and then opens the video socket with `?codecs=hevc`. An older agent ignores that and sends H.264. A controller passes it on to the computer the phone is plugged into. The status frame says what is sent: `codec` is `hevc` or `h264`.
- **No `hvcC`.** Without a `description`, WebCodecs takes HEVC in Annex B, as the phone sends it, when every keyframe carries its parameter sets. `pictures.rs` sees to that, and puts the slices of one picture together: the phone marks the last packet of a picture; without the mark, the next picture or 40 ms of silence ends it.
- **Joining late.** The phone sends keyframes when it likes, so the agent keeps the pictures since the last one (up to 300, or 16 MB). A page that joins gets those first, announced by `catchUp` in the status frame, and is then where the others are, also on a still screen. With none kept, the phone is asked for a keyframe.
- **Starting over.** A page whose decoder fails or falls behind sends `{"type":"viewer","resync":true}` and gets a new beginning on its own socket. The other pages are not touched.
- **Falling back.** The page opens the stream again as H.264 when its browser refuses the codec, when no picture shows within 4 s, when no keyframe comes within 7 s, or after three decoder problems within 20 s. It then stays with H.264 for that phone until the page is loaded again, and says why in the browser's console.
- **ffmpeg** starts when a page needs H.264 and stops 10 s after the last one left. Without ffmpeg, pages that decode HEVC still work, and the others are told what is missing.

WebCodecs needs `https://` or `localhost`. Over plain `http://` in the network, and in browsers without an HEVC decoder, everything is as before. The stats line under the phone shows `hevc` or `h264`.

To turn it off: `ADBOARD_IOS_PASSTHROUGH=0` for every page of an agent, or **Settings → Stream → Decode HEVC directly** (`localStorage["adboard-video-hevc"] = "off"`) in one browser.

## System controls (HID)

`ios/native/controls.rs`. Two separate dispatch paths: **Consumer Control** keys (usage page `0x0C`) and **touchscreen** gestures. Each control is a pure plan, run one at a time inside the session thread (so two never interleave), through a `HidSink` that releases the finger or key on every exit path (failed write, half-sent swipe, timeout).

| Control | Sent as |
|---|---|
| Home | touch: centred swipe from y 65500 to y 26000, 6 steps of 12 ms (about 80 ms, fast so it is not read as the App Switcher) |
| Back | touch: left-edge swipe from x 2200 to x 38000 at mid height, 10 steps of 16 ms |
| App Switcher | touch: from y 64500 to y 34000 in 12 steps of 14 ms, then a 180 ms hold before the lift |
| Volume Up / Down | Consumer Control `0x00E9` / `0x00EA`, 80 ms |
| Mute | Consumer Control `0x00E2`, 80 ms |
| Lock | Consumer Control Power `0x0030`, held 500 ms; a second Lock while one is being sent is refused |
| Wake | Consumer Control `0x0040`, 80 ms |

Coordinates are the screen's 0..65535 space. They are written for the screen as the person sees it and turned into the phone's own space by the current orientation: portrait or landscape comes from the coded picture size (HEVC SPS), left or right and upside down from the last rotation the phone reported. The rotation formulas are unit-tested for consistency but **not verified on a phone**. Mute and Wake are new nav actions (`mute`, `wake`; Android maps them to `KEYCODE_VOLUME_MUTE` and `KEYCODE_WAKEUP`); Control shows Mute and Wake for iPhones on this backend only, and Power is labelled Lock on every iPhone.

## Developer Disk Image

`ios/native/ddi.rs`. On the first connection to a phone the session asks `cryptexd` whether the DDI cryptex is installed. If not, it downloads the five signed payloads (`BuildManifest.plist`, `Image.dmg`, `.trustcache`, `.cryptex_info`, `.root_hash`, 17 MB) from <https://github.com/doronz88/DeveloperDiskImage> (MIT), `PersonalizedImages/Xcode_iOS_DDI_Cryptex/`, into `<tools>/ddi/cryptex/` (kept for next time), and installs them with `idevice`'s `cryptexd::install_ddi`, which has Apple's signing server personalise them for that phone (needs internet once). That repository's README says new devices such as the iPhone 18 series can only use this Cryptex variant (the older "Personalized" image is tied to a list of chips that stops at the iPhone 18,5), which is why only the Cryptex variant is used. The step reports its progress in the iPhone card (Mounting step). A failure does not stop the session, because the screen service may work without the DDI; if the screen stream then fails, the message includes the DDI error.

## The Control toggles on an iPhone

| Control | On an iPhone |
|---|---|
| Back, Home, Recent, Vol+, Vol−, Power | work (buttons; Back/Recent are edge swipes; Power locks) |
| Typing, keyboard toggle, paste, macros, gestures | work |
| **Screenshot** (the `screenshot` operation of `POST /api/device/command`; Control has no button for it) | a PNG made on the ADBoard computer from the stream, saved in the Files folder |
| **Screen record** (the `recordStart` and `recordStop` operations; Control has no button for it) | the stream is saved as an mp4 in `Files/Recordings/<serial>/` (HEVC as received, no re-encode); a rotation or unplugging the phone ends the file; native backend only |
| **Rotate** | turns the phone a quarter turn through the CoreDevice orientation service; native backend only, and not shown for an older iPhone |
| **Reconnect video** | starts the stream again |
| APK install, scrcpy options (quality, audio, screen off, stay awake, screen size), Restart device, Restart ADB, Power off, Quiet Mode, virtual displays, Apps, Files, Shell Automation, ADB shell, Logcat | not offered for an iPhone, or iPhones are left out of the list and the page says so. The agent refuses them too. The rule is in one place: `src/lib/devices/phone-kind.ts` |
| Text steps and flows in macros, the MCP tools `screenshot` and `read_screen` and those that find, wait for and tap what is on the screen | refused with the reason: ADBoard reads the screen with adb |

## What is verified, and what is not

Verified here (Linux sandbox, no iPhone, no usbmuxd):

- `cargo test --workspace`: all pass (see the final report for the count). New tests cover the HEVC feed (NAL splitting, snapshot, size-change generation), keyboard/HID mapping, touch contact planning (1–5 fingers), the live pointer → touch command stream, gestures, buttons, Back/Recent, backend choice, the Trust state for a native phone, input routing to a native session, and a session for a phone that is not there ending with a clear reason.
- **HEVC → H.264 with real ffmpeg**: a real libx265 clip, fed the way the phone's depacketiser would, becomes H.264 in the hub with keyframes, one slice per picture and the picture size learned; a change of picture size ends the pump so it restarts at the new size.
- **HEVC to the browser** with a mock iPhone (`ADBOARD_MOCK_IOS=hevc`, a real x265 stream): ffmpeg decodes every picture a page receives without a complaint, from the start, after joining late, after starting over and through a controller; no converter runs. In the page, a stand-in decoder checked what it was given and failed in four ways on purpose. The Chromium used here has no HEVC decoder, so **no browser has decoded a picture of it yet**.
- `cargo check` for `x86_64-pc-windows-gnu`; clippy shows no warning in the new `ios` files; the new files are rustfmt-formatted (the rest of the repository was not rustfmt-clean before and was not reformatted).

**Not verified (needs an iPhone running iOS 27 on a PC with Apple's USB service):** the CoreDevice tunnel, the RSD handshake, `startMediaStream` and the device's negotiation answer, RTP arrival and depacketising against a real encoder, the profile and level of its HEVC and whether browsers accept them, whether it marks the end of a picture and answers a keyframe request, RTCP behaviour (whether the phone needs the liveness packets and on which port), touch and keyboard acceptance, coordinate orientation in landscape, reconnection after cable removal, and everything about iPhone 18 Pro / iOS 27.0.1. The protocol calls are those of the `idevice` tools, which their author runs on devices, but this integration has not talked to a phone.

## Limits

- **Wi-Fi is not implemented.** `idevice` has the remote-pairing and tunneld pieces (feature `remote_pairing` is compiled in) and iPhone Link implements Wi-Fi RemotePairing, but pairing a phone over Wi-Fi, keeping the pairing, and a TLS-PSK tunnel are separate work, and a USB pairing does not enable the Wi-Fi services by itself.
- **Pairing is Apple's:** the phone must be trusted through Apple's USB service (Apple Devices / iTunes creates the pair record when you tap Trust). ADBoard does not create pairings itself yet.
- **Landscape input** assumes the touchscreen's 0–65535 space follows the screen; unverified.
- iOS 27 only for the screen; older phones use the WebDriverAgent backend (needs Python, a signed WebDriverAgent app, and gives about 10–30 fps MJPEG).
- No audio (the audio stream is opened only because the phone wants it before the video stream).
- The iPhone 11–14 disk image (DDI) step that iPhone Link implements is not implemented here.

## Trying it on a phone

1. Windows with Apple's USB service (iTunes from apple.com or the Apple Devices app). Plug the iPhone in, unlock it, tap **Trust**.
2. ffmpeg: Settings → iPhone tools → Download ffmpeg.
3. Start ADBoard, open **Manage → iPhone**: the card should go Trust → "Opening the CoreDevice tunnel" → "Starting the screen stream" → "Waiting for the first picture" → ready, then open Control and pick the phone.
4. If a step fails the card says which; the agent log has lines from `ios::native`. Send that and the iOS version.
