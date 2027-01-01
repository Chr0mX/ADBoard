# Independent Android display (virtual display)

Status: **built and tested on the mock fleet; not yet tried on a real phone.** The endpoints, the Settings card and the Add dialog were checked against the mock agent (test-pattern video) in a browser, and displays on another computer's phones between two mock agents on one machine. Still unconfirmed on a real Android 13+ phone: the scrcpy option names, the display-id log line, and that apps start on the display.

User guide: [Control → Virtual displays](guide/control.md#virtual-displays), [Settings → Virtual displays](guide/settings.md#virtual-displays), [Troubleshooting](guide/troubleshooting.md#a-virtual-display-wont-start).

## Idea
scrcpy-server 3.x creates a `VirtualDisplay` itself when started with `new_display=<W>x<H>/<dpi>`, encodes it, and sends input to it. ADBoard runs it as a **second scrcpy server on the same phone**, next to the physical-screen one. No helper app is needed.

## Design
- **Session.** Same jar and launch path as `scrcpy_video.rs`, with its own `scid` (socket `scrcpy_<scid:08x>`) and forward port (34183-36182). The physical-screen session and the audio server are untouched.
- **Key.** `<serial>#vd<N>` (`display_key`). The hub, the Grid tile and `/ws/devices/{key}/video` use it. adb knows only the phone, so every command goes through `phone_serial` and `route` (below).
- **Display id.** Read from the server log (`parse_display_id`). Needed for `am start --display <id>` and `input -d <id>` (`am_start_args`, `shell_on_display`).
- **Input.** Touch and keys over the scrcpy control socket already reach that display. Shell `input` needs `-d`.
- **Lifecycle.** The display lives as long as the server process; stopping the session ends it. One extra display per phone by default; `ADBOARD_MAX_VIRTUAL_DISPLAYS` raises it (1-4, `max_per_phone`).
- **Safety.** The command is one shell string, so `validate` rejects anything but package-name characters and bounded numbers; it does not escape.

## How it works now
- Agent: `POST /api/devices/{id}/virtual-display` (`width`, `height`, `dpi`, `startApp`, `keepContent`, `recreate`), `GET` the same path (list and limit), `PATCH /api/virtual-display/{key}` (`{recreate}`), `DELETE /api/virtual-display/{key}`, `POST /api/virtual-display/{key}/launch` (`{component}`).
- Each display is a second scrcpy server (`scrcpy_video.rs`, `start_scrcpy_raw_capture` with a `#vd` key); settings are kept in `SessionManager.virtual_specs`; `list_local_devices` adds one device per display, so the video hub, the grid and the video socket treat it as a phone.
- Checks before starting: Android API 33+, scrcpy-server 3.0+ (`fetch-deps` installs the pinned version; `SCRCPY_VERSION` picks another, see `scripts/deps.versions`), per-phone limit, and field validation.
- Touch, multi-touch, keys and typed text go over the display's own control socket. The shell `input` fallbacks (tap, swipe, nav keys) add `-d <display id>` and fail rather than touch the phone's own screen if the id is not known.
- UI: Control tab, a phone's `⋯` menu, "Add virtual display" (size, density, an app typed or picked from the phone's own list, keep its apps, open it again; Enter creates it; it starts from what you used last, except for "open it again") and, on a virtual display, "Virtual display" (start an app, open it again, close).
- Settings tab, **Virtual displays**: displays per phone (saved by the agent in `config/virtual-display.json`, overrides `ADBOARD_MAX_VIRTUAL_DISPLAYS`), the size, density and app new displays start as (saved with the other preferences, the same in every browser), and the displays running now with Close and Close all. Both ask first and name the displays. Agent: `GET`/`PUT /api/virtual-display`.
- A display is closed automatically when its phone disappears from adb.
- **Opening again** (`virtual_display_store.rs`, opt-in per display): the display's size, app and `keepContent` are kept under `recreate` in `config/virtual-display.json` on the phone's own computer. When the phone has been connected for 10 seconds the display is added again; after a failure it is tried twice more, 15 seconds apart, and then not until the next connection. Events: `device.display_reopened`, `device.display_not_reopened`. Closing the display by hand forgets it. A controller passes the choice on; an agent from before this ignores it.

## Where an action goes

A virtual display is a screen, not a phone: the power button, the settings, the apps and the files belong to its phone. `virtual_display::route` decides for every operation of `POST /api/device/command`, and the other routes follow the same rule:

| Asked of a virtual display | What happens |
|---|---|
| Touch, keys, typing, clipboard, Rotate, Reconnect video, Refresh | On the display, over its own scrcpy session |
| Open an app (`launch`), type (`text`), start an activity (`intent start`), `input …` and `am start …` in a shell line | adb runs it on the phone **and names the display** (`input -d`, `am start --display`). When the display's number is not known yet it is an error, never a fallback to the phone's own screen |
| Reboot, Shutdown, Restart ADB, Stay awake, Force portrait (`forcePortrait`), mute, tweaks, Shizuku, install, uninstall, force stop, clear data, app controls, files, push and pull, any other shell line, logcat, app icons, device information, and everything in Diagnostics but the stream | On its phone (`adb -s <real serial>`). When the phone and its displays are all targets, the phone does it once and the result is given for each |
| Screenshot, screen recording, screen text (OCR, text steps, flows) | Refused: adb can only picture the phone's own screen |
| Display size | Refused: a display keeps the size it was added with |
| Open hidden screen (`assistLaunch`) | Refused: the assist key always opens on the phone's own screen |

The questions before Reboot, Shutdown and Restart ADB say that the whole phone is affected. Who may do it follows the same split: see [Sign-in → access](auth.md#users-groups-and-access).

## Phones on another computer

The computer a phone is plugged into makes its displays and enforces every rule: Android version, scrcpy version, size and its own limit (its `config/virtual-display.json`). A controller asks that agent over the same routes, with the mesh token, so the mesh protocol has not changed. `GET /api/virtual-display` on a controller also lists the displays of every agent that answers within 4 s, and in `hosts` each agent's limit or the reason it could not be asked. An agent from before virtual displays is reported as "agent upgrade required". To change another computer's limit, open Settings on that computer.

## Not done yet
- Confirm on a real phone: the server option names, the display-id log line (`parse_display_id`), that apps start on the display, that `keepContent` moves them to the phone's own screen, and that a display opens again after the cable was out.
- A screenshot, a recording or screen text of a virtual display. adb pictures only the phone's own screen, so it would have to come from the video stream.
- Changing another computer's **Displays per phone** from the controller.
- Audio.

The scrcpy version is pinned: `fetch-deps` installs the one in `scripts/deps.versions` and checks it against `scripts/deps.sha256` (see [deployment.md](deployment.md#fetch-adb--scrcpy-make-fetch-deps)).

## Decisions
- Target phones: **Android 13+** (API 33, `sdk_supported`; read `ro.build.version.sdk` before creating).
- **No audio** for now (`audio=false`).
- Size and density are chosen per display at creation; changing them means restarting that display.

## Risks
Some vendors restrict secondary displays; apps that cannot resize or block capture may fail; the on-screen keyboard may stay on the main display; no audio from the virtual display yet; each display is another phone-side encode and stream.
