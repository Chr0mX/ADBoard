Back to the [guide index](README.md)

# Settings

The **Settings** tab is one place for the choices that change how ADBoard looks and behaves: how the phone screens are streamed, how your keyboard and mouse reach the phones, how the grid and the phone taskbar are arranged, the look, virtual displays, iPhone tools, notifications, phone health, automatic actions, your account, and what this computer is (controller or agent). Where ADBoard keeps your data is in the **Storage** tab. Every switch here is the same switch you find elsewhere in ADBoard (for example in Control), so a change made here shows up there too.


On the desktop page the topics are listed on the left and one is open at a time. On the phone app and in a narrow window they are cards, one under the other. Some only appear in certain situations.

![The Settings tab as cards, in an older version](images/settings.jpg)

*An older picture of the cards; the topics have grown since.*

## Contents

- [Install on iPhone](#install-on-iphone)
- [Stream](#stream)
- [Control](#control)
- [Grid view](#grid-view)
- [Phone taskbar](#phone-taskbar)
- [Video](#video)
- [Appearance](#appearance)
- [Virtual displays](#virtual-displays)
- [iPhone tools](#iphone-tools)
- [Text reading](#text-reading)
- [Notifications](#notifications)
- [Phone health](#phone-health)
- [Automatic actions](#automatic-actions)
- [Account](#account)
- [Security, access and the sign-in log](#security-access-and-the-sign-in-log)
- [MCP server](#mcp-server)
- [Node mode and Controllers](#node-mode-and-controllers)
- [Storage](../storage.md) (its own tab)
- [What is shared by all browsers and what is remembered per browser](#what-is-shared-by-all-browsers-and-what-is-remembered-per-browser)

## Install on iPhone

This card only appears when you open ADBoard on an iPhone or iPad. iOS shows no install prompt of its own, so the card tells you how to put ADBoard on the Home Screen:

1. In Safari, tap the **Share** button (the square with an arrow) in the toolbar.
2. Scroll down and tap **Add to Home Screen**.
3. Keep **Open as Web App** on (iOS 26), then tap **Add**.
4. Open ADBoard from the new icon. It runs full screen, without the browser bars.

In another browser on iOS, the card tells you to use that browser's Share menu (iOS 16.4 or newer) or to open the page in Safari, then tap **Add to Home Screen** and **Add**.

Once ADBoard is running as a Home Screen app, the card just says so. After an ADBoard update, remove the icon and add it again from Safari so iOS picks up the new version.

## Stream

This page holds two things that are easy to mix up, so each has its own card with a label that says whom it changes:

- **Video stream** is the live video sent to your browser. The phones' own screens and app layouts do not change.
- **Phone display size & DPI** is the phones' actual resolution and density (`wm size` / `wm density`), for apps, games and macros.

Two more cards follow: **Power and Quiet Mode**, and **Clipboard**. The desktop page and the phone app show the same cards.

### Video stream

*Stream only · restarts video · per agent.* The first line names the phones that change now: the selected phone, or all of them when several are targeted. Below it are the ones left out and why: an iPhone (it has none of these settings), a virtual display, an offline phone, or a phone you are not Full Admin of. Each ADBoard computer keeps **one** set of stream settings. It goes to the named phones right away and is used for other phones when their video next starts.

**Stream preset** sets the largest size, bitrate and frame rate together:

| Preset | What you get |
|---|---|
| **Low** | at most 720 px, 1 Mbps, 15 FPS |
| **Balanced** | at most 1280 px, scrcpy's own bitrate (8 Mbps) and no FPS limit (the starting choice) |
| **High** | at most 1920 px, 8 Mbps, 60 FPS |
| **Original** | the phone's current display size, 16 Mbps, 60 FPS |
| **Custom** | You choose the three values yourself (below) |

The px value is the long edge of the video. A preset applies as soon as you choose it, and the video of the named phones restarts for a moment. With the keyboard, the arrows only move between the presets; Space or Enter chooses. If no phone takes the change, the choice goes back and a note says why. Lower settings use less network and less PC power, which helps when you watch many phones at once.

With **Custom**, three fields appear:

- **Max stream resolution**: the long edge of the video, 120 to 4096 px. **0** matches the phone's current size.
- **Stream bitrate**: from 0.25 to 40 Mbps.
- **Stream frame rate**: from 5 to 120 FPS.

Nothing is sent while you type. **Unsaved changes** shows until you press **Apply stream settings**, which restarts the streams once, or **Discard stream changes**. A value out of range is marked and cannot be applied. The starting values are 1280, 4 Mbps and 30 FPS.

A line under the presets compares the video with the phone: smaller than its display (scaled down for smoother viewing; apps still run at full resolution), larger (adds no detail), or, for 0, the same.

**Stream codec** chooses what the phones' encoders make: **H.264** (the default) or **H.265**, which looks the same at a lower bitrate and so helps over a slow connection or a proxy. If no H.265 picture arrives within 8 seconds, or ffmpeg is missing on the ADBoard computer (**iPhone tools → Download** fetches it), ADBoard uses H.264 and the stream's note says so. The stats line shows `hevc` or `h264`.

**Decode HEVC directly** is for **this browser only** and changes nothing on the phones. On, a browser that can decode H.265 (HEVC) plays the phone's own video, also an iPhone's. Off, the ADBoard computer converts it to H.264 first, which costs it processor time per phone. It is used when a video next opens; reload the page to use it at once. `ADBOARD_IOS_PASSTHROUGH=0` turns it off for every browser.

**Sound and phone screen**:

- **Audio**: plays the phone's sound on your computer, as a second stream; the video does not restart. If it cannot start, a note says why.
- **Keep phone screen off while mirroring** (**Screen off** in Control): turns the phone's own screen off while the picture in ADBoard stays on. It is not Power off, and not Stay awake.

### Phone display size & DPI

*Changes every online Android phone · wm size / wm density.* This changes the actual display size and density of the phones, not the video. It applies to **every online Android phone**, not just the targets. **Current phones** lists the ones that will change with the size ADBoard read last, and the ones left out and why (a virtual display keeps its size, an iPhone's cannot be changed). ADBoard always asks first and names the phones. The streams then restart on the new size. Choices:

- **900 × 1600**, **1080 × 1920 (16:9)** and **1080 × 2400 (20:9)**. These leave the density alone.
- **900 × 1600, 320 dpi**: size and density together, for macros that were made on a 900 × 1600 phone at 320 dpi.
- **Reset to each phone's own display size** puts every phone back to its own size and density.

It is greyed out when no phone can be resized. A choice shows as chosen while every phone reports the size you last set here; a size changed outside ADBoard shows once ADBoard has read it again.

Two other places set a size, for something else: a macro's **Set this macro's phones to …** changes only that macro's phones ([Macros](macros.md#settings)), and **Size of the new display** belongs to a virtual display and never changes the phone. The card links to both.

### Power and Quiet Mode

- **Stay awake**: keeps the phone awake while it is connected (it does not turn the screen off). This is a setting on the phone itself, read from the phone, not saved in your browser. If a phone refuses the change, the switch goes back and a note says why.
- **Quiet Mode**: for **every** online Android phone, not just the targets, turns the screens off and mutes the sound. Turning it off puts the screens back on and restores the volume. Phones that are offline are left out. Needs Full Admin on every online phone.
- **Quiet Mode Loop** (under Quiet Mode): turn it on and every online phone goes quiet **at once**: the screen goes off and the sound is muted. **Quiet for** (minutes or hours, default 1 hour) is the full time the phones stay quiet. Then the screen comes on for **then screen on for** (1 to 5 seconds, default 3) while the sound stays muted, the screen goes off again, and a completely new quiet time starts. The screen-on time is never counted in the quiet time. It repeats until you turn the loop off; turning it off puts the phones back (each phone's own volume restored, screens on). With 30 minutes and 3 seconds: off and muted 0:00 to 30:00, screen on 30:00 to 30:03, off again 30:03 to 60:03, and so on. The ADBoard agent keeps the times and the settings, so it carries on with the browser closed and continues in the right phase after an agent restart. A phone that connects or reconnects, even for a moment, gets the current phase at once. If the screen or sound change fails for a phone, only that change is retried. Turning Quiet Mode on or off by hand also stops the loop and leaves the phones as they are. Needs the ADBoard agent (not the in-browser demo). Only a Global Admin sees it.
- **When a phone is unplugged**: the agent resets a display size it had changed and tries to turn the screen on (only possible while adb can still reach the phone), then retries `adb reconnect` on a growing delay (10 s, 20 s ... up to 5 minutes, 10 tries) without touching other phones. When the phone is back it gets its configured size and its screen on again, unless the Quiet Mode Loop is running (it then puts the phone into the current phase itself). A small alert at the bottom right tells you once when a phone disconnects and once when it is connected again.

### Clipboard

- **Clipboard** box with **To phone** and **From phone**: type or paste text in the box and press **To phone** to paste it on the target phones. **From phone** reads the first target phone's clipboard into the box and copies it to your computer's clipboard. If the box is empty, **To phone** tries to read your computer's clipboard (your browser may ask permission). On a narrow screen this box and its buttons are hidden.
- **Sync clipboard**: text a phone copies lands on your computer, and Ctrl/Cmd+V pastes your computer's clipboard on the target phones.

**Reset.** A setting that is not on its default says so in a line under it, with **Reset** beside it. This is so in Stream (preset, codec, audio, screen off), Control, Grid view, Appearance, Phone health and for what a new virtual display starts as. Only that one setting goes back.

## Control

Switches, and one choice:

| Setting | What it does |
|---|---|
| **Keyboard injection** | Typing on your computer goes to the target phones. On by default. |
| **Touch** | Clicks and taps on the picture go to the target phones. Off, the picture is only for watching and says **Touch is off**. On by default; remembered for this browser. |
| **Touch diagnostics** | Marks each tap and shows which control received it. Useful for checking taps on an iPhone. Off by default. |
| **Tools on a phone screen** | **Side rail** (a strip on the right edge) or **Bottom panel** (the default). You can also switch from Tools itself. Remembered for this browser. If you moved Tools up or down its edge, a line here resets the place. |
| **Cursor mode** | Sends clicks and taps as a mouse, so the phone shows a pointer. Off by default. |
| **Stats on phones** | The stats line under the phone (size, battery, CPU, frame rate and so on) scrolls across on a phone screen. On shows the line (Show); off hides it (Hide). |

## Grid view

- **Arrangement** shows the current layout of the grid: **Fit all** (ADBoard picks the best number of columns and rows) or a fixed size such as "3 x 2". When a fixed layout is in use, **Reset** returns to the automatic layout. You choose a fixed layout from the grid itself, not from here.
- **Show the grid bar**: shows or hides the bar of Modes, Arrangement and Macro above the tiles.

## Phone taskbar

The row of pinned tools that sits beside **Back / Home / Recent** on phones. Each tool has a switch: **Keyboard**, **Touch**, **Record**, **Replay**, **Refresh**, **APK**, **Grid**, **Stats**, **Devices**, **Manage**, **Cursor**, **Restart device**, **Device info**, **Device actions**, **Rotate**, **Fullscreen**, **Pop out**, **Quiet mode** and **Macros**. Once a tool is pinned, **Order (left to right)** lists the pinned tools with **Up** and **Down** buttons to change their order. Back, Home, Recent and Minimize always stay. **Show on the bar** lets you hide Volume down, Volume up and Power. Tools that this browser can't run, such as Fullscreen in some browsers, are marked as not available.

You can pin up to 19 tools. When you reach the limit the remaining switches are greyed out until you turn one off. **Reset** removes all pins (it is greyed out when none are pinned). By default nothing is pinned and the taskbar only has Back, Home and Recent.

## Video

There is no setting for the video while ADBoard is in the background, because nothing is reduced. Every phone you have open keeps its connection and is decoded and painted at full speed, whether the window is hidden, covered, unfocused or the phone is scrolled out of sight. Coming back to it has nothing to catch up on. The cost is that hidden pages keep using network and processor time; close a phone's view to stop that.

## Appearance

**Theme** chooses how ADBoard looks. **Dark**, **Light** or **System** (follows your device), then a **Dark theme** and a **Light theme** from the swatches: ADBoard (the original look), Catppuccin, Dracula, Nord, Tokyo Night, Gruvbox, Solarized, One Dark, GitHub, Rosé Pine and more. It changes at once and is the same on the desktop page and the phone app. Choosing a theme of the other mode switches to that mode. On an iPhone's Home Screen app the strip over the status bar stays dark on a light theme, so the time and battery stay readable. See [themes.md](../themes.md).

**Density** is **Comfortable** or **Compact**. Compact makes buttons, rows and gaps one step smaller, so more fits on the page; the text keeps its size. It works with a mouse or trackpad only: on a touch screen every button keeps its full size. The phone app does not use it and has its own text size. Remembered for this browser.

**Font for technical values** changes the font used for serials, addresses, logs, sizes and fps. The default is JetBrains Mono. The other choices are System Monospace, Fira Code, Source Code Pro, Cascadia Code, IBM Plex Mono, Roboto Mono, Ubuntu Mono, Space Mono, Inconsolata, Anonymous Pro, DM Mono, Red Hat Mono, Menlo, Consolas and SF Mono. Cascadia Code, Menlo, Consolas and SF Mono come from your device; if one is not installed, your device's own monospace font is used. Buttons, headings and the rest of the interface do not change. A sample line shows the font. The choice is saved with your other settings.

## Virtual displays

A virtual display is a second, independent Android screen on a phone. It runs its own apps and does not mirror the phone's own screen. It shows up in ADBoard as one more phone, named like "Pixel (virtual 1)", and appears in Grid view too. It needs Android 13 or newer and scrcpy 3.0 or newer, and it has no audio yet. How to add one is in [Control](control.md#virtual-displays).

This card has three parts:

- **Displays per phone**: how many virtual displays each phone on this computer may have, from 1 to 4. **Default** uses the computer's `ADBOARD_MAX_VIRTUAL_DISPLAYS` setting, or 1 if that is not set. Each display is another video stream and another encode on the phone, so keep this low. Lowering it does not close displays that already exist; it only stops new ones. For phones on another computer that this ADBoard controls, a line shows that computer's own limit; change it in ADBoard there. If that computer's ADBoard is too old for virtual displays, the line says so.
- **New displays start as**: the **Size of the new display** (Phone 1080 × 1920, Landscape 1920 × 1080, Small 720 × 1280, Tablet 1600 × 2560), the width, height and density in dpi, an optional app to start, such as `org.mozilla.firefox`, and **Keep its apps when it closes**. These are what the **Add virtual display** box starts from, in every browser. Whatever you used last time is remembered too. Width and height are 120 to 4096; density is 72 to 640.
- **Running now**: every virtual display on this computer and on the ones it controls, with its phone, size, app and Android display id. **Close** stops one and **Close all** stops them all. Both ask first and name the displays: the apps on a display close with it, and anything unsaved in them is lost, unless the display was added to keep them. A display that opens again after a reconnect says so.

You can't change a display's size or density after it exists. Close it and add a new one. A display also closes by itself when its phone is unplugged; one added with **Open it again after a reconnect** comes back with the phone.

## iPhone tools

What an iPhone needs on the ADBoard computer, with a tick for what is there and a **Download** button for what ADBoard can fetch itself. Android phones do not use any of it. See [iPhone support](../ios.md).

## Text reading

Which engine reads the text on phone screens for macros and AI clients. The built-in one reads Latin letters. **PaddleOCR** also reads Chinese, Japanese, accented and many stylized letters, and says how sure it is. Its models are a separate download; until they are there, the page says how to get them. See [Text engines](../macros.md#text-engines).

## Notifications

ADBoard can send the events you choose, such as a phone going offline or a macro failing, to Discord, ntfy, Telegram, a webhook of yours, or a browser or phone that agreed to it.

- **Where to send** lists the channels. Click one to set it up, test it, pause it or remove it. Addresses and tokens are kept on the ADBoard computer and never shown again once saved.
- **What to send** has a level for each kind of event, then the offline-alert, message-detail and cooldown choices.
- **Quiet hours** hold back all but the serious events between two times of day.
- **In this browser** plays a sound for new warnings and errors while an ADBoard page is open.

The full steps for each channel are in [Notifications](../monitoring.md#notifications).

## Phone health

When a phone's battery is hot or low, its storage nearly full, or its live screen stands still, ADBoard writes an event. Here you choose the limits, or turn one off. See [Phone health](../monitoring.md#phone-health).

## Automatic actions

Rules such as "when the game crashes, open it again". Off until you turn them on. Press **Add a rule**, choose what starts it and what to do, for which phones, and how often at most. The list shows when each rule last ran; every run is also in the Events tab. See [Automatic actions](../monitoring.md#automatic-actions).

## Account

This card only appears when a password is in use, or when you can still set one. It says who you are signed in as ("Signed in as admin.") or, if there is no password yet, "No password yet: needed before using ADBoard through a reverse proxy."

- **Set password** (no account yet) or **Change password** opens a form. A first password needs a username and a new password you type twice. Changing it also asks for the current password. You can only set the first password when you open ADBoard directly on the PC's own network, not through a proxy.
- **Sign out** ends your session on this browser. It is shown when a password is set.

A password is required to reach ADBoard from outside your home network. See [Remote access](../remote-access.md) for the full steps with Nginx Proxy Manager and Cloudflare. Your password is never stored in a readable form, only as a salted hash.

## Security, access and the sign-in log

These appear once a password is set: **Security** (your passkeys, two-step sign-in, and signing out your other browsers), **Access and proxy** (skipping sign-in on this computer, the public address, trusted proxies) and **Sign-in log** (who signed in, how and from where). They are explained in [Sign-in](../auth.md).

**Two-step sign-in** asks for a 6-digit code from an authenticator app after your password. Unlike a passkey it also works on a plain `http://` address. Choose **Set up two-step sign-in**, enter your password, scan the QR code with the app and type the code it shows. Then save the ten **recovery codes** somewhere other than your phone: each signs you in once if the phone is lost. If both are lost, a Global Admin can turn it off for you under **Users**.

## MCP server

Lets AI clients see and control your phones as one of your accounts. Off unless you turn it on. See [MCP server](../mcp.md).

## Node mode and Controllers

**Node mode** says whether this ADBoard is a **Controller** (every phone and tool) or an **Agent** (it only serves this computer's phones to a controller). It changes at once, without a restart. **Controllers** holds the addresses and tokens of other controllers; as an agent, this computer follows the first enabled one. See [Hosts](hosts.md).

**Compare macros…** on a saved controller lists its macros, scripts, apps and script groups beside yours and moves the ones you tick, in either direction. New and newer ones are ticked for you; one that would replace something newer never is. The version from before is kept. More in [where ADBoard keeps your data](../storage.md#moving-macros-between-controllers).

## Storage

Data & storage lives in the **Storage** tab, a tab of its own at the top of the window; Settings has no card for it. The Storage tab shows where ADBoard keeps your macros, scripts and settings, and gives you tools to back them up and move them.

**Folders.** First comes the **data folder** (on the Windows pack, the `ADBoard` folder in the repository root; other installs use `adboard-data` next to `ADBoard.exe`. The **Storage** tab shows the folder and lets you choose another one). In portable mode a line says the folder was set with `ADBOARD_DATA_DIR`. Then one row per folder: its name, a short description with its file count and size, and its full path:

| Folder | What is in it |
|---|---|
| **Data folder** | Everything below |
| **Macros** | Touch macros, one `.json` file each |
| **Shell scripts** | Shell Automation jobs, one `.json` file each, and `_library.json` (apps, variables, groups, profiles) |
| **Config** | Settings, layout per browser, editor state, queue, schedules, phone choices and the sign-in account |
| **Logs** | `adboard.log` and the Shell Automation run history |
| **Backups** | Earlier versions, deleted items, unreadable files, **Back up** copies and data moved from older versions |
| **Files** | The Files area: screenshots, recordings, APKs and downloads |
| **Phone Models** (folder `device`) | Phone model names, from the device-model list ADBoard downloads (at most once a day), and the chip and RAM of each model (weekly) |

Each row has two buttons:

- **Open** opens that folder **on the ADBoard computer** (the PC the phones are plugged into), not on the device you are browsing from.
- **Copy path** copies the path to your clipboard. If copying is not allowed, the message shows the path so you can copy it yourself.

**Buttons.**

- **Back up** copies the whole data folder to `backups\backup-<date>` and tells you the folder it made. It is only shown when ADBoard runs with its agent.
- **Export library** saves everything in one file, `adboard-library.json`: touch macros, Shell Automation jobs, apps, variables, groups, profiles, the macro queue, schedules and per-phone macro choices. To export just one macro or job, use Macros or the Shell Automation Library.
- **Import library** asks you to pick an `adboard-library.json`. The file is fully checked first, and if anything is wrong you get a message and nothing changes. Then you choose:
  - **Add (keep current items)**: keeps everything you have, adds what is new, skips items that are already here, and renames clashes by adding " 2".
  - **Replace...**: swaps your whole library for the file's contents. It asks to confirm ("Replace the whole library?") before it does anything, and says that every touch macro, Shell Automation job, queue item and schedule will be replaced.
  - **Cancel**.

  Either way, ADBoard makes an automatic backup of the current data first (in `backups`) when it runs with its agent, and the result message names that backup. The message also counts what was added, renamed and skipped for touch macros and for Shell scripts.

**Full backup** puts the library **and** this ADBoard's settings in one file, `adboard-backup-<date>.json`, to keep somewhere safe or to set up another computer.

- **Export full backup…** first shows what is in the file and what is not. In it: the library, phone names, notes, tags and groups, the settings shared by every browser, saved Wi-Fi phones, virtual display settings, notification rules, health limits and automatic actions. **Never** in it: accounts, passwords, passkeys, two-step secrets, signed-in browsers, who may use which phone, where notifications go, saved controllers, the MCP token and any other token. Scripts and variables are in it as you wrote them, so a password you typed into one is too.
- **Restore full backup…** checks the file and lists, part by part, what would change. **Add** brings in what is missing and leaves everything that is here as it is. **Replace** makes this ADBoard like the file, and waits until you have typed `REPLACE`. Either way the data folder is backed up first, and the message at the end names that backup. Accounts and access stay as they are here.

**Data from an older version.** If ADBoard moved data in from an older install, a line reads "Data from an older version: N moved here", with extras such as "N kept aside (data was already here)" or "N failed", and the folder holding the originals. Click it to open a list of each item and what happened to it. ADBoard never overwrites existing data: if you already had macros, the older copy stays in the backup and you can bring it in with **Import library**. If a move fails, the original stays where it was and the error is shown.

**Which files can I edit by hand?** Click this line to see the exact list. In short:

- Safe to edit or copy in while ADBoard is **closed**: the macro files in `macros`, the job files in `shell_scripts`, and `user_config.json` in `config`. ADBoard notices the change the next time it starts. A file it cannot read is copied to `backups\corrupt` and reported, the rest still loads, and nothing is deleted.
- Do not edit: files that ADBoard manages itself (the revision numbers, the per-browser layout and editor state, the migration record and the sign-in account).

For the whole folder layout, file naming, what is never saved (passwords and tokens) and the older-version move, see [where ADBoard keeps your data](../storage.md).

## What is shared by all browsers and what is remembered per browser

ADBoard saves your choices in the data folder on the ADBoard computer, so they follow you from one browser to another.

**Shared by every browser** (the newest change wins, whichever browser made it):

- Keyboard injection, Cursor mode and Touch diagnostics
- Stream: preset (and the custom values), codec, audio, screen off, the last Phone display size & DPI choice, Sync clipboard and Quiet Mode
- Stats on phones
- The theme (mode, dark theme and light theme) and the font for technical values
- Grid arrangement and whether the grid bar is shown
- Phone taskbar pins
- What a new virtual display starts as
- The Shell Automation run history

**Remembered separately for each browser** (a browser is told apart by an anonymous id, with a label such as "Chrome on Windows"):

- Layout and navigation: the open section, the last phone, folded panels, the grid view, the filters and order of the phone list, the macro dock and your Files path
- Density, and the layout and place of the phone Tools (the phone app keeps its own place and its own filters)
- Editor state for Shell Automation and Macros: the open job, the preview phone, the selected step, and which sub-tab you were on

**Kept in this browser only**, and never copied to another one: the control mode (**Selected**, **Multi** or **All**) and **Touch**. They decide which phones your touches reach, so nothing done in another browser may change them. A new browser starts with **Selected** and Touch on.

A browser that opens ADBoard for the first time starts from the most recently used layout, so it does not start empty. **Stay awake** is not saved in any browser: it is a setting on the phones. The **Displays per phone** limit is saved by ADBoard on its own computer (`config\virtual-display.json` in the data folder), so it applies to every browser.

Nothing secret is saved in these files: no passwords, tokens or cookies.
