# ADBoard — notes

Start with the repo root `README.md`. Architecture: [architecture.md](./architecture.md). Running on several computers and building the Windows pack: [deployment.md](./deployment.md). Environment flags, API and video framing: [reference.md](./reference.md). Using ADBoard from outside your network: [remote-access.md](./remote-access.md). Sign-in, passkeys, proxies and the sign-in log: [auth.md](./auth.md). MCP server for AI clients: [mcp.md](./mcp.md). Themes: [themes.md](./themes.md). Logo and app icons: [brand/README.md](./brand/README.md). iPhone support (in progress): [ios.md](./ios.md); the native iOS 27 backend: [ios2.md](./ios2.md). UI audit and open items: [ui-audit.md](./ui-audit.md). Windows pack: `dist/windows/README.md`.

## Client API seam

`src/lib/api/client.ts` exports `DevicesClient` (list / tap / nav / sessions / subscribe).
Auth for the agent lives in `src/lib/api/auth.ts` (`x-adboard-token` from `/api/bootstrap`).

Video is a separate WS: `src/lib/video/hub.ts` → `/ws/devices/{serial}/video` (Annex-B H264 + WebCodecs, MSE on plain-http LAN).
Each phone has one socket and one decoder per page, shared by every view of it (main screen, grid tile, macro preview) through `src/hooks/use-device-video.ts`; live fps/bitrate come from `useVideoStats`, which re-renders only the stats line.
The decoder holds at most 12 frames (`src/lib/video/backpressure.ts`). Past that, frames are dropped until the next keyframe, which the agent is asked for once the queue is down to 6. A hidden page keeps decoding at full speed; see [performance.md](./performance.md).

## Phone controls

App controls (permissions, app ops, battery, network, state, screens, intents), phone tweaks, Shizuku start, live logcat and app-crash events: [phone-controls.md](./phone-controls.md). All plain `adb shell` commands from the agent (`app_controls.rs`, `logcat.rs`).

## Toggle design system

Every on/off control uses one of four shared looks, defined in `src/app/globals.css` with React wrappers in `src/components/ui/`:

| Control | Use for | Class / component |
|---|---|---|
| Toggle button | toolbar, taskbar and grid bar actions that stay on | `.pc-toggle` + `.pc-toggle-sm` (36px) / `-md` (44px) / `-lg` (48px), `.pc-toggle-icon` for square, `.pc-toggle-warn` for recording; `<Toggle size tone shape>`; `PC_HIT_*` in `src/lib/ui/control-chrome.ts` |
| Switch | a setting with a text label | `<Switch>` / `<SwitchRow>` (`.pc-switch`, a native checkbox with `role="switch"`) |
| Checkbox | picking items from a list | `<Checkbox>` / `<CheckRow>` (`.pc-checkbox`); `<CheckboxVisual>` inside a button |
| Segmented | one of N | `.pc-segmented` track with `.pc-segment` items, inside a `<ChoiceGroup>`: one Tab stop, arrow keys inside it |

The phone's Tools (bottom panel and side rail) use their own keys, `.pc-key`: no border, accent colour and a dot when on, and in pin mode only a filled pin mark.

"On" looks the same everywhere: accent border, accent-soft background and accent text. Recording uses the warn colours instead. On beats hover. Focus shows a 2px accent outline, disabled controls are at 45% opacity, and pressing a toggle scales it to 97%. Colours and sizes are unlayered CSS, so shadcn utilities can't override them. Display and alignment are in `@layer components`, so layout utilities still apply.
