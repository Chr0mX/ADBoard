# Desktop and mobile apps

ADBoard serves two apps from one origin:

| | Desktop `/` | Mobile `/m/` |
|---|---|---|
| Manifest | `/manifest.webmanifest` (id, scope, start `/`) | `/m/manifest.webmanifest` (id, scope, start `/m/`, "ADBoard Mobile") |
| Service worker | `/sw.js`, caches `pc-shell-*` | `/m/sw.js`, caches `adboard-m-*` |

- The desktop worker ignores `/m` and deletes only `pc-shell-*` caches; the mobile worker never answers with the desktop shell and deletes only `adboard-m-*` caches. `src/lib/pwa/pwa.test.ts` checks both.
- `/m` looks the same in a browser tab and as an installed app: only Pop out checks whether it is installed.
- Both apps share all device state, video, macros and settings. The mobile layout keeps its own keys (`adboard-m-section`, `adboard-m-macro-dock`, `adboard-m-macros-tab`, `adboard-m-grid-view`), so changing section on the phone does not move the desktop.
- Android's Back button (and the browser's) closes what is open on top first: a sheet, a menu or a question. Only then does it leave the section. The desktop page does not touch the browser history for these.
- Sheets hold the keyboard focus while they are open, close with Esc and give the focus back to the button that opened them.
- To install the mobile app, open `/m/` on the phone and use Add to Home Screen. An old home-screen icon that opens `/` on a phone is moved to `/m/` automatically; "Open desktop version" in More goes back (`/?desktop=1`).
- The static pack uses `trailingSlash` so `/m` redirects to `/m/` and serves `ui/m/index.html`.

## Pop out

**Pop out** puts the live picture in the system's floating picture-in-picture window, above other apps. It is in **Tools** (under **View** in the side rail), and can be pinned to the taskbar like every tool. It works for the big picture and, in the grid, for the chosen phone's tile; for Android phones, iPhones and virtual displays alike.

- **View only.** Taps and swipes stay inside ADBoard, and there is no sound in the window. Whoever may watch a phone may pop it out.
- The button waits for the first picture. If the browser refuses, or has no picture-in-picture, a line says so.
- Choosing another phone closes the window. So does leaving Control, and a phone that stays offline for 10 seconds. A short reconnect keeps the window, with the last picture until the new one comes.
- On iPhone and iPad the page keeps the picture captured while it is on screen, because iOS opens the window only within the tap itself. That costs some battery.
- On iPhone, switching to another app may pause the picture: iOS can stop the page that draws it. Keep ADBoard open in Safari if it freezes.
- **From the iPhone's Home Screen app it takes two taps.** iOS refuses picture-in-picture to every web app opened from the Home Screen ([WebKit bug 303885](https://bugs.webkit.org/show_bug.cgi?id=303885), still open). Pop out there opens the same phone in Safari (`/m/control/?popout=<phone>`), which shows one large **Tap to pop out**: iOS wants that tap in Safari itself. Safari has its own sign-in, and its tab has to stay open. The link (`x-safari-https:`) is not documented by Apple and works for https only, so the address to copy is always shown too. ADBoard asks iOS each time and pops out directly once it may.

Confirmed on an iPhone: it opens from a Safari tab, and does not from the Home Screen app.

Still to try on real devices:

1. iPhone, in a Safari tab: go to the Home Screen or another app for 15 to 30 seconds. Note whether the picture goes on or stops, and whether it goes on after coming back.
2. In the Home Screen app: tap Pop out. Safari should open at the same phone with the large button, and one tap there should float it. If Safari does not open, use Copy.
3. Leave the phone's screen still for a minute, then change something on it: the window should follow.
4. Turn the Android phone to landscape and back. Close the window with its own button: ADBoard's button should go back to Pop out. Open it again and use Exit pop out.
5. Turn the phone's Wi-Fi off for a few seconds while it is popped out, then for longer than 10 seconds.
6. The same in Chrome on Android, and in the installed app.
7. On a computer: Chrome or Edge (taps in the window still control the phone) and Safari on a Mac.

Not yet done: `/` still contains the old phone layout below 1024 px (kept until the mobile app is confirmed on real phones), and real-phone installs on iOS and Android are untested.
