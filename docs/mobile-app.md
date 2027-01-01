# Desktop and mobile apps

ADBoard serves two apps from one origin:

| | Desktop `/` | Mobile `/m/` |
|---|---|---|
| Manifest | `/manifest.webmanifest` (id, scope, start `/`) | `/m/manifest.webmanifest` (id, scope, start `/m/`, "ADBoard Mobile") |
| Service worker | `/sw.js`, caches `pc-shell-*` | `/m/sw.js`, caches `adboard-m-*` |

- The desktop worker ignores `/m` and deletes only `pc-shell-*` caches; the mobile worker never answers with the desktop shell and deletes only `adboard-m-*` caches. `src/lib/pwa/pwa.test.ts` checks both.
- `/m` looks the same in a browser tab and as an installed app: it never checks whether it is installed.
- Both apps share all device state, video, macros and settings. The mobile layout keeps its own keys (`adboard-m-section`, `adboard-m-macro-dock`, `adboard-m-macros-tab`, `adboard-m-grid-view`), so changing section on the phone does not move the desktop.
- Android's Back button (and the browser's) closes what is open on top first: a sheet, a menu or a question. Only then does it leave the section. The desktop page does not touch the browser history for these.
- Sheets hold the keyboard focus while they are open, close with Esc and give the focus back to the button that opened them.
- To install the mobile app, open `/m/` on the phone and use Add to Home Screen. An old home-screen icon that opens `/` on a phone is moved to `/m/` automatically; "Open desktop version" in More goes back (`/?desktop=1`).
- The static pack uses `trailingSlash` so `/m` redirects to `/m/` and serves `ui/m/index.html`.

## Pop out

**Pop out** puts the live picture in the system's floating picture-in-picture window, above other apps. It is in the row above the phone. With that row hidden, or with one phone only, it is an icon on the taskbar; it is always in **Tools → View** too. It works for the big picture and, in the grid, for the chosen phone's tile; for Android phones, iPhones and virtual displays alike.

- **View only.** Taps and swipes stay inside ADBoard, and there is no sound in the window. Whoever may watch a phone may pop it out.
- The button waits for the first picture. If the browser refuses, or has no picture-in-picture, a line says so.
- Choosing another phone closes the window. So does leaving Control, and a phone that stays offline for 10 seconds. A short reconnect keeps the window, with the last picture until the new one comes.
- On iPhone and iPad the page keeps the picture captured while it is on screen, because iOS opens the window only within the tap itself. That costs some battery.
- On iPhone, switching to another app may pause the picture: iOS can stop the page that draws it. Keep ADBoard open in Safari if it freezes. Some iOS versions may not allow picture-in-picture from the Home Screen app; then use a Safari tab.

The first version never opened on a real iPhone (Safari tab and Home Screen app): it asked Safari what it can do with an empty video, and WebKit says no to that on every device. It now asks once the picture is loaded.

To try on real devices (not confirmed yet):

1. iPhone, in a Safari tab and then in the Home Screen app: tap Pop out on a live Android phone. The window should play, not stay black.
2. Go to the Home Screen or another app for 15 to 30 seconds. Note whether the picture goes on or stops, and whether it goes on after coming back.
3. Leave the phone's screen still for a minute, then change something on it: the window should follow.
4. Turn the Android phone to landscape and back. Close the window with its own button: ADBoard's button should go back to Pop out. Open it again and use Exit pop out.
5. Turn the phone's Wi-Fi off for a few seconds while it is popped out, then for longer than 10 seconds.
6. The same in Chrome on Android, and in the installed app.
7. On a computer: Chrome or Edge (taps in the window still control the phone) and Safari on a Mac.

Not yet done: `/` still contains the old phone layout below 1024 px (kept until the mobile app is confirmed on real phones), and real-phone installs on iOS and Android are untested.
