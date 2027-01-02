# Control

**Control** is the first tab in ADBoard and the one you will use most. It shows a live picture of an Android phone and lets you tap, swipe and type on it from your computer or from another phone. You can drive one phone, a few ticked phones, or every online phone at once. Around the picture you get buttons for Back, Home and Recent, volume and power, screenshots, stream quality, your saved apps, and a Grid view that shows all your phones as tiles. On a phone-sized screen the same tools move into **Tools** (a bottom panel or a side rail) and a bottom taskbar.


## Contents

- [What you see on screen](#what-you-see-on-screen)
- [Controlling the phone](#controlling-the-phone)
- [iPhones](#iphones)
- [Who gets your input: Selected, Multi and All](#who-gets-your-input-selected-multi-and-all)
- [Leader and followers](#leader-and-followers)
- [The tool row](#the-tool-row)
- [More tools (the ^ button)](#more-tools-the--button)
- [Virtual displays](#virtual-displays)
- [App shortcut buttons](#app-shortcut-buttons)
- [Grid view](#grid-view)
- [Folding the Devices column](#folding-the-devices-column)
- [Fill window](#fill-window)
- [Macro panel](#macro-panel)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [The phone-sized layout](#the-phone-sized-layout)
- [The stats line](#the-stats-line)

## What you see on screen

On a desktop-sized window (1024 pixels wide or more) the phone is in the middle and the **Devices** column on the right.

![The Control tab on a desktop window in an older version, with a Screens column on the left.](images/control.jpg)

*An older picture: the Screens column on its left is gone, and the mode switch now sits above the phones.*

| Area | What it holds |
|---|---|
| **Phone view** | The big live picture of the chosen phone. **Vol+** and **Vol-** sit on its left, **Power** on its right. Under it are **Back**, **Home** and **Recent**, then your app shortcut buttons, then the tool row. |
| **Devices** (right column) | Who gets your input (**Selected**, **Multi** or **All**), **Select all**, **Clear**, **Reconnect video** and any saved groups; under them every phone. |
| **Stats line** (bottom of the window) | One line of live numbers for the chosen phone. See [The stats line](#the-stats-line). |

The top of the window shows the section tabs (Control, Manage, Apps and so on) and an "online" counter, for example "3/4 online". If sign-in is turned on you also see your user name and **Sign out**.

### The phone list

**Search phones** finds a phone by its name, model, serial number, Wi-Fi address, computer, group, tag or note. The button beside it opens the rest:

- **Status**, **Group**, **Tag**, **Computer**, **Android or iPhone** and **Kind** (phones or virtual displays) narrow the list. A question appears only when your phones give it more than one answer.
- **Sort by**: as listed, name, status, model, or battery with the lowest first.
- **Group by**: a heading for each computer, status or group, or for Android and iPhone. **Automatic** shows a heading for each computer when there is more than one. A phone in several groups is listed once, under the first by name.

While something is hidden, a line says how many phones are shown, with **Show all** beside it. **Hiding a phone does not stop it being controlled**: it still follows **All**, and **Multi** if it is ticked. The grid shows the same phones in the same order. The filters are remembered for this browser, the search is not.

Each row shows:

- a tick box (see [Multi](#who-gets-your-input-selected-multi-and-all)),
- the phone's name with a dot: green when it is online,
- its battery, model and screen size, or why it cannot be used ("Offline · device unreachable.", "Authorize USB debugging on the device."),
- a **⋯** button (right-clicking the row does the same) with that phone's menu.

Click a row to make that phone the one you see and control. Ctrl-click, Shift-click or Cmd-click adds or removes it from the ticked set.

The menu has two parts. The first acts on the phone: **Reconnect video**, **Restart ADB**, **Reboot** and **Shutdown** (each asks first), [**Add virtual display**](#virtual-displays), and **Details and access** (its name, notes, groups and who may use it). The second opens another tab with this phone picked, and names the tab: **Install an APK** and **Start, stop or remove apps** (Apps), **ADB shell** (Developer), **Browse files** (Files), **Device information** (Manage).

To add a phone over Wi-Fi, go to [Manage → Wireless](manage.md#wireless).

### What the phone view can show

- The live picture, once the first video frame arrives. Until then you may see "Waiting for keyframe..." or "Connecting video...".
- For an offline or unauthorized phone, an overlay with the reason and a **Reconnect video** button.
- If the video drops, a "Stream error" notice. Press **Refresh** or use **Reconnect video**.
- A thin red ring around the picture while you are recording touches.

## Controlling the phone

ADBoard talks to phones through ADB (Android Debug Bridge), Android's standard tool for controlling a phone over USB or Wi-Fi. You do not need to use it yourself.

| You do this | What happens on the phone |
|---|---|
| Click (or tap) on the picture | A tap at that spot. A small ring shows where you clicked. |
| Click and drag | A swipe or scroll. Press, drag and release. The mouse wheel is not sent to the phone, so scroll by dragging. |
| Move the mouse over the picture | In **Cursor** mode, the phone's pointer follows you (see below). |
| Click the picture, then type | The text goes to the phone while the picture has focus and **Keyboard** is on. |

Only the left mouse button is used. Taps and swipes are sent live while you drag.

### Keyboard switch

**Keyboard** is on by default. While it is on **and the phone's picture has focus**, what you type on your computer is sent to the phone instead of the page. Click the picture (or Tab to it) to give it the keyboard; a ring around the picture shows when it has it. **Shift+Esc** gives the keyboard back to the page. Anywhere else on the page, Tab, Enter, Space and Esc work on the page itself, so every button can be used from the keyboard. Ctrl/Cmd+V sends your clipboard to the phone only while the picture has focus too.

- Letters, numbers and symbols are typed as text.
- Backspace, Enter, Esc, Tab, the arrow keys, Delete, Home, End, Page Up and Page Down are sent as keys.
- Ctrl, Alt or Cmd combined with a letter or number is sent as a key combination.
- Browser keys stay with the browser: F5, F11, F12, and Ctrl/Cmd with R, W, L, T, N, Q or Tab.
- The Alt+Shift shortcuts listed [below](#keyboard-shortcuts) are never sent to the phone.
- Typing inside a text box on the page (for example the Clipboard box) is not sent.

Turn **Keyboard** off when you want to use your keyboard for the page only, even with the picture focused.

On the phone app (`/m/`) there is no hardware keyboard to forward, so with **Keyboard** on a **Type on the phone** field sits under the screen: **Send** types the text, the two buttons beside it send Backspace and Enter. It types on the same phones the screen controls. If a phone does not take the text, the field keeps it and says why.

When your input goes anywhere but to the phone you see, the picture says so in its corner: "Controlling 3 phones (all online phones)", or "Controlling S23, not the phone shown".

### Touch switch

**Touch** is on by default. When it is off, clicking and dragging the picture does nothing, so you can look without touching. The picture then says **Touch is off**, with **Turn on** beside it, also in Grid view. The switch is in **Settings → Control** too. It is remembered in this browser only, so turning Touch on somewhere else never turns it on here. Starting **Record** turns Touch on for you.

### Cursor mode

**Cursor** (in More tools) sends every click as a mouse click instead of a finger. Android then shows a mouse pointer on the phone, and moving your mouse over the picture moves it. Without Cursor mode, a mouse still works, but a touchscreen is treated as a finger.

## iPhones

An iPhone shows its picture and takes taps, swipes, typing, Back, Home, Recent and the volume keys. **Power** is called **Lock** for it. With iOS 27 or newer there are also **Mute**, **Wake** and **Rotate**.

What Android does through ADB or scrcpy is not offered for an iPhone: quality, audio, screen off, stay awake, Quiet Mode, screen size, APK, app shortcuts, Restart device, Restart ADB, Power off and virtual displays. When you control several phones and an action leaves the iPhones out, the question before it says which. How to connect one is in [iPhone support](../ios.md).

## Who gets your input: Selected, Multi and All

The control mode decides which phones receive your taps, swipes, typing, Back/Home/Recent, volume and power.

| Mode | Who gets your input |
|---|---|
| **Selected** | Only the phone you are looking at. The counter under the word always shows 1. |
| **Multi** | The phones whose tick box is ticked. The counter shows how many are ticked. |
| **All** | Every online phone. The counter shows how many are online. |

**On a computer, the other phones are shown too.** With Multi or All, small live screens of the other phones you control stand left and right of the big one, as many as there is room for; the rest is counted ("3 more in Grid"). Click one to bring it to the middle; that only changes which phone is large and taps nothing. Each is a live picture of its own, so many phones at once use more network and processor.

Offline phones never receive input, in any mode.

The mode belongs to this browser: another browser, or a new one, starts with **Selected**, whatever you chose here.

The switch sits in the Devices column (and in the Grid view bar). Below it:

| Button | What it does |
|---|---|
| **Select all** | Ticks every online phone and switches to Multi. |
| **Clear** | Unticks everything and goes back to Selected. |
| **Reconnect video** (with the number of phones) | Restarts the live picture and touch on the target phones. Ticked phones that have gone offline get **Restart ADB** instead. It asks first and says which phones get which. A short note under the buttons says how it went. |

Ticking a tick box, or Ctrl/Shift/Cmd-clicking a phone, adds it to the ticked set. If you were in Selected mode, ADBoard switches to Multi for you.

### Group control

If you have saved groups of phones (in the **Shell Automation** tab, under Groups), a **Group control** row appears under the buttons, with one button per group and the number of phones in it. Click a group to tick exactly that group's phones and switch to Multi. The group button is lit while it matches your ticked set.

The mode and the ticks only affect where input goes. The big picture always shows one phone, the highlighted one.

## Leader and followers

**Multi** and **All** send each input to every phone at the same moment. With **Leader and followers** you drive one phone, and each other phone gets the same input only when its own screen shows what yours showed at that moment. Use it for the same steps on several phones that do not keep the same pace.

**Start.** Focus the phone you will drive, tick the phones that should follow, and press **Lead … from …** under the mode switch. Control goes to **Selected**. **Wait** is how long a follower may look for a screen before it stops (5, 15, 30 or 60 seconds). **Match** is how alike its screen has to be: **Loose**, **Normal** or **Strict**.

**What is compared.** For a touch, the part of the screen around the finger. It may be a little away from the same place on the follower (up to 8% of the screen on each side), and the touch then moves with it. For Back, Home, the other keys and typing, the whole screen. Where the part around the finger is one flat colour, a wider part is used, and then the whole screen. Where the whole screen is one flat colour, there is nothing to wait for: the input is sent and counted as **sent unchecked**.

**What you see.** Each follower shows how many steps it has done. A follower whose screen does not match in time stops and says **Fell behind**; the others go on. A notice also appears. Then:

| Button | What it does |
|---|---|
| **Try again** | Looks for the same screen again, with a new time limit. |
| **Send anyway** | Sends this one input without checking. The next one is checked again. |
| **Skip step** | Leaves this input out and goes to the next. |
| **Remove** | This phone gets nothing more. |
| **Stop** | Ends leading. |

You can also touch a follower's picture yourself (in the Grid view, or by focusing it) to bring it back into line, then **Skip step**.

**Limits.**

- Followers must be online Android phones that you may control. An iPhone or a virtual display can lead, but cannot follow, because their screens cannot be read.
- A follower's screen is read with a screenshot over ADB, so a follower is at least that far behind you.
- Screens that keep moving around the button (a video, a 3D scene, a timer) may never match. Lower **Match**, or use **Send anyway**.
- Phones with differently shaped screens: for keys, Back and typing, a follower whose screen is shorter than yours is compared with the middle part of your screen. For a touch, the thing you touched has to be within 8% of the same place, so a button that sits much higher or lower on a follower is not found.
- Only what you do on this page is followed: touches, keys, typing, Back, Home, volume, power, and replayed gestures. Macros the agent runs, MCP, APK installs and the clipboard are not.
- What you do while the control mode is not **Selected**, or while another phone is focused, is not passed on. The panel says **Not leading**.
- A phone that refuses your touch passes nothing on.
- If the page had no picture of your phone when you gave an input, followers stop at that step and ask.
- A session ends when you press **Stop**, when the agent restarts, or after 10 minutes with no input and no open page.

## The tool row

The row of buttons under the phone. On a wide window each button shows a text label; on a narrower one only the icon is shown (hover for the name).

| Button | What it does |
|---|---|
| **Keyboard** | Turns typing into the phone on or off. See above. |
| **Touch** | Turns tapping and dragging on the picture on or off. |
| **Record** | Starts recording your touches on the picture. The button changes to **Stop** and a counter shows how many touch points were captured. Stopping saves the recording as a macro named "Touch 1", "Touch 2" and so on, in a folder called Recorded. |
| **Replay** | Plays the latest recording back on the target phones. It shows "Playing" while it runs. It is greyed out until you have a recording. If you have more than one, a small list appears under the phone so you can pick which one to replay. |
| **Refresh** | Drops the video and starts it again. Use it when the picture freezes or looks broken. |
| **APK** | Opens a file picker. Choose an .apk file and ADBoard installs it on the target phones. A note under the phone says how it went. |
| **Fill** | Makes the phone view fill the whole window. See [Fill window](#fill-window). |
| **Grid** | Switches to Grid view. See [Grid view](#grid-view). |
| **Macro** | Opens or closes the [Macro panel](#macro-panel). |
| **^** (More) | Opens the More tools panel above the row. See the next section. |

**Back**, **Home** and **Recent** sit above the tool row, with **Vol+**, **Vol-** and **Power** beside the picture:

| Button | What it does |
|---|---|
| **Back** | Android's Back button. |
| **Home** | Android's Home button. |
| **Recent** | Android's Recent apps button. |
| **Vol+** / **Vol-** | Volume up and down. |
| **Power** | The phone's power button (turns the screen off or on). |

These are greyed out when the phone is offline.

## More tools (the ^ button)

The **^** button at the end of the tool row opens a panel with stream options and device actions. Press it again, click outside, or press Esc to close it. On a desktop window you can also open it with Alt+Shift+M.

### Stream options

| Control | What it does |
|---|---|
| **Stream resolution** | The live video only: Low, Balanced, High, Original or Custom. A line under the controls shows what the choice means: Low is at most 720 px, 1 Mbps, 15 FPS; Balanced at most 1280 px at scrcpy's default bitrate; High at most 1920 px, 8 Mbps, 60 FPS; Original the phone's current size, 16 Mbps, 60 FPS. A higher setting looks sharper but uses more bandwidth. |
| **Custom** fields | When it is Custom: **Max stream resolution** (long edge, 120 to 4096 px, or 0 to match the phone's current size), **Stream bitrate** (0.25 to 40 Mbps), **Stream frame rate** (5 to 120 FPS), then **Apply stream settings**. A value out of range is marked and cannot be applied. |
| **Phone display size & DPI, all phones** | Not the video: changes the actual display size of **every online Android phone**, not only the targets: **Each phone's own** (back to normal), **900 × 1600**, **1080 × 1920 (16:9)**, **1080 × 2400 (20:9)**, or **900 × 1600, 320 dpi**. It asks first and names the phones. This really changes the phones themselves, which is useful for matching macros made on one size. Streams restart afterwards. |
| **Audio** | Plays the phone's sound on your computer. |
| **Screen off** | Turns the phone's own screen off while you keep controlling it. |
| **Stay awake** | Stops the phone from going to sleep while connected. It does not turn the screen off. The switch shows what the phone reports: if it refuses, the switch goes back and a note says why. |
| **Force portrait** | Keeps the phone itself upright: auto-rotate off, portrait on. It stays on the phone until you turn it off, and then the phone gets back the rotation setting it had before. Needs Full Admin on the phone; not for iPhones and virtual displays. |
| **Force landscape apps too (Strict)** | Shown while Force portrait is on. Also holds apps and games that ask for landscape upright, where Android supports it (Android 10 and newer; some phone makers leave it out). Such an app may be squeezed or get black bars. If the phone cannot do it, the standard lock stays on and a note says why. |
| **Quiet Mode** | Turns the screen off and mutes the sound on every online Android phone, not only the targets. |
| **Clipboard** box, **To phone**, **From phone** | Type or paste text in the box and press **To phone** to paste it on the phone. **From phone** copies the phone's clipboard into the box (and your computer's clipboard). |
| **Sync clipboard** | When on, anything copied on the phone lands on your computer, and Ctrl/Cmd+V on your computer pastes your computer's clipboard on the target phones. |

A short note appears at the bottom when something fails or finishes.

### Device actions

| Button | What it does |
|---|---|
| **Cursor** | Cursor mode, described above. |
| **Restart device** | Reboots the target phones. A confirmation box lists them first; for more than one phone you must type "restart" to confirm. |
| **Device info** | Opens the Manage tab's info page for the current phone. |
| **Arrangement** | Opens Grid view with the Arrangement strip showing. |
| **Rotate** | Turns the phone a quarter turn. Needs the live screen. With Force portrait on, it turns the phone out of it until you switch Force portrait on again. |
| **Fullscreen** | Makes your browser go fullscreen (Esc leaves). This is different from Fill, which only resizes inside the page. |
| **Pop out** | Opens a small always-on-top window of the phone. In Chrome and Edge on a computer you can tap and drag the picture in that window to control the phone. Other browsers, phones and the grid get the system's view-only picture-in-picture window, without sound. The button waits for the first picture, and turns into **Exit pop out** while the window is open. In the phone app it is in **Tools**, and can be pinned to the taskbar. Choosing another phone closes the view-only window. On an iPhone it works in Safari; from the Home Screen app it opens the phone in Safari, where you tap **Tap to pop out**. There, switching to another app may pause the picture. |

Then, after the label **Device actions**:

| Button | What it does |
|---|---|
| **Reconnect video** | Restarts the live picture and touch. |
| **Restart ADB** | Drops the phone's ADB link and brings it back. The phone goes offline for a few seconds, and installs, file transfers and macros running there are interrupted. |
| **Power off** | Shuts the phone down (type "power off" when it affects more than one phone). |

All three ask first and name the phones. They go to the current targets (see [Selected, Multi and All](#who-gets-your-input-selected-multi-and-all)) and skip offline phones. A line under the phone reports the result, with a **dismiss** link.

## Virtual displays

A virtual display is a second, independent Android screen on a phone. Use it to run an app on its own screen while the phone's own screen stays free. It needs Android 13 or newer and scrcpy 3.0 or newer, and it has no audio yet.

**Add one:** in the Devices list, open the three dots (⋯) on a phone and choose **Add virtual display**. Pick the **Size of the new display** (the phone's own screen keeps its size), check the density, optionally choose an app to start, and press **Create display** or Enter. For the app, type its package name (such as `org.mozilla.firefox`) or press **Choose…** to list the phone's apps with their icons and search them. The box starts from what you chose in [Settings → Virtual displays](settings.md#virtual-displays) and remembers your last choice. The new screen appears as another phone named like "Pixel (virtual 1)", with its own live picture, in the Devices list and in Grid view. Touch, swipe and typing on it go to that display only, never to the phone's own screen.

Two switches in that box:

- **Keep its apps when it closes**: they move to the phone's own screen instead of closing.
- **Open it again after a reconnect**: when the phone comes back, or ADBoard restarts, ADBoard adds the display again with the same size and app once the phone has been connected for 10 seconds. What else was open on it is gone. It is off unless you choose it for that display. If it fails three times, ADBoard stops trying until the next reconnect and writes an event.

**Use one:** open the three dots on the virtual display and choose **Virtual display**. **Start an app on this display** takes a package, or `package/.Activity` for one screen of it, for example `com.android.settings/.Settings`; **Choose…** lists the phone's apps. The switch **Open it again after a reconnect** can be changed here too. **Close display** stops the display, after asking: the apps on it close with it, and anything unsaved in them is lost, unless it was added to keep them.

Things to know:

- Each phone may have only as many as the **Displays per phone** setting allows (1 by default). Close one before adding another, or raise the limit in Settings.
- Size and density can't be changed later; close the display and add a new one.
- Opening an app, typing, and `input` or `am start` commands sent to a virtual display act on that display. Anything that is about the whole phone (reboot, power off, installing, stopping or removing apps, files, other shell commands) is done by its phone, and the question before it says so.
- Screenshots, screen recordings and macro steps that read text are not possible on a virtual display, because ADB only sees the phone's own screen. Choose the phone itself for those.
- A phone plugged into another computer that this ADBoard controls can have virtual displays too. Its limit is set in ADBoard on that computer.
- Some apps refuse to run on a second screen, or show black. Some phone makers limit second screens.
- A virtual display closes when its phone is unplugged, and opens again only if you chose that. See [Troubleshooting](troubleshooting.md#a-virtual-display-wont-start).

## App shortcut buttons

Under the phone, above the tool row, you get one button per app saved on the **Apps** tab. Click a button to launch that app on the target phones. A note says "Opened <app>" or shows the error. The row scrolls sideways if you have many. It is hidden in Grid view, for an iPhone, and when no apps are saved.

Each button shows an icon and the app's name. The icon is chosen like this:

1. If you typed an icon (for example an emoji) when saving the app, that is used.
2. Otherwise, ADBoard reads the app's own icon from the phone.
3. If neither works (for example the phone is off, or the app has no readable icon), you get a coloured badge with the app's first letter.

Hover over a button to see the app's package name.

## Grid view

Grid view shows every phone as a live tile, so you can watch and drive many phones at once. Open it with the **Grid** button, with Alt+Shift+G, or from More tools -> **Arrangement**. Leave it with **Exit** in the bar or the same shortcut. While Grid view is open, the Devices column and the tool row are hidden.

![Grid view with several phones.](images/control-grid.jpg)

*Grid view: the bar on top, one tile per phone, and the strip under each tile.*

### The grid bar

| Control | What it does |
|---|---|
| **N/M online** | How many phones are online (hidden on small windows). |
| **Selected / Multi / All** | Who gets your touches (see below). |
| **Back**, **Home**, **Recent** | Send that button to the target phones. Desktop windows only. |
| **<** and **>** with a page number | Move between pages when you have more phones than cells (only when a fixed arrangement is set). |
| **Arrangement** | Opens the Arrangement strip. When a fixed layout is set it shows the size, for example "2×3". |
| **Filter and sort** (funnel lines) | Search, filters and order, the same as in [the phone list](#the-phone-list). The number says how many filters are on. **Group by** keeps the tiles of one group together. |
| **Macro** | Opens or closes the [Macro panel](#macro-panel). |
| **Double chevron up** (Hide grid controls) | Hides the bar so the tiles get the full height. A round button with a slider icon appears in the top right corner; hover it to see **Controls** and click it to bring the bar back. |
| **Exit** | Leaves Grid view. |

On a phone-sized screen the bar is two short rows: the mode switch on top, then the actions.

### Arrangement strip

The strip opens under the bar. Tiles shrink to make room instead of being covered.

| Control | What it does |
|---|---|
| **Fit all** | Automatic layout: every phone fits on screen and the grid picks the best number of columns and rows. |
| **Columns** and **Rows** | Plus and minus buttons for a fixed layout, from 1 to 8 each. When a layout is fixed, the grid shows only that many tiles per page and adds pages. When you are on Fit all, the numbers shown are what the grid chose. |
| **X** (Close arrangement options) | Closes the strip. Esc closes it too. |

Your arrangement and whether the bar is hidden are remembered in this browser.

### Tiles and who gets touches

Every phone is shown, including offline ones, which say "ADB offline", unless a filter hides some: then a line over the tiles says how many are shown. Under each picture is a strip with an **Include** tick box, the phone's name and a short stats line, and a **Focus** button (the expand arrows) that closes the grid and shows that phone in the normal view. Nothing covers the picture.

What your touches do depends on the mode:

| Mode | What a touch on a tile does |
|---|---|
| **Selected** | Goes only to the phone you touched. |
| **Multi** | A touch on a ticked (highlighted) tile goes to all ticked phones. A touch on an unticked tile goes only to that phone. |
| **All** | A touch on any online tile goes to every online phone. |

Hover over the mode switch to see this explained for your current state, such as "Touch on a highlighted tile goes to 2 phones" or "No phones checked - tick Include on a tile". Ticking **Include** in Multi adds or removes a phone from the group. In All mode, unticking a tile means "all except this one": the other online phones are ticked and the mode switches to Multi.

## Folding the Devices column

On a desktop window, the arrow in the header of **Devices** (or Alt+Shift+]) folds the column into a thin strip with its name and a count. Click the strip to open it again. While it is folded:

- the controls use the freed space: Back, Home, Recent, the tool buttons and the stream options move into a column on the right, one below another, with text labels, so the phone gets the full height. The More tools panel is not needed there, because its options are shown directly;
- a row of phones above the picture lets you switch between them;
- the Selected / Multi / All switch is hidden with the column. Use the Grid view bar, or unfold Devices.

Alt+Shift+[ moves the controls into a column on the left instead and leaves Devices open. A thin strip marked **Screens** then stands at the left edge; click it to put the controls back under the phone.

Both are remembered.

## Fill window

**Fill** (or Alt+Shift+F) makes the phone take over the whole window and hides the section tabs and the Devices column. Back, Home, Recent, Vol-, Vol+ and Power form one row under the picture, followed by Refresh, Keyboard, APK, **Screens** (opens a list of phones), Grid, Record and Replay, and **Exit fill** to come back. The stream options and device actions appear under that row. Fill is available on desktop windows only. On a phone-sized screen the view always fills.

## Macro panel

**Macro** opens a panel for the phone you are controlling, next to the picture on a desktop window and as a full-screen sheet with a **Close** button on a phone-sized screen. It shows that phone's own macro, a live view, and **Start**, **Pause** and **Stop** for it. Other phones and the Macros page are not affected. Editing macros is done in the Macros tab. See [macros.md](macros.md) for everything about macros.

The Macro button is available in the tool row, the Grid view bar and the phone-sized Tools.

## Keyboard shortcuts

These work in a desktop-sized window on the Control tab. They use Alt+Shift (Option+Shift on a Mac), so they still work while Keyboard is sending plain keys to the phone, and they are never sent to the phone. Hover over a button to see its shortcut.

| Keys | Action |
|---|---|
| Alt+Shift+B | Back |
| Alt+Shift+H | Home |
| Alt+Shift+R | Recent |
| Alt+Shift+G | Grid view on or off |
| Alt+Shift+F | Fill window on or off (not in Grid view) |
| Alt+Shift+M | More tools (open or close) |
| Alt+Shift+[ | Controls in a column on the left, or back under the phone |
| Alt+Shift+] | Fold or unfold the Devices column |

Back, Home and Recent do nothing when the phone is offline. The last two work only while the Devices column can be shown (not in Grid view or Fill).

**Using ADBoard without a mouse.** Tab moves from control to control, and a group of choices (the mode switch, quality, tabs, themes) is one stop: the arrow keys, Home and End move inside it. Where a choice acts on phones, such as Selected / Multi / All, the arrows only move and Space or Enter chooses. Menus open with the first item ready: the arrows move, Esc closes the menu and returns you to its button. The phone's picture is a stop too (a ring shows it): there the keyboard belongs to the phone until **Shift+Esc**.

## The phone-sized layout

When the window is under 1024 pixels wide, as on a phone, the picture fills the screen and the tab bar is hidden. **Tools** and a bottom taskbar replace the buttons around the picture. There is no row of app shortcut buttons in this layout.

![The phone-sized layout with Tools open as a panel along the bottom: quality, stream switches and named tool keys.](images/control-phone.jpg)

*Tools as a bottom panel.*

### Bottom taskbar

Always shown at the bottom:

| Button | What it does |
|---|---|
| **Back**, **Home**, **Recent** | Android's buttons. |
| **Minimize** (arrows pointing in) | Folds Tools to the side key. |
| **Volume down** (minus), **Volume up** (plus) | Volume. |
| **Power** | The phone's power button. |

After a thin divider come any tools you have pinned (below). The bar scrolls sideways if you pin many. Back, Home, Recent and Minimize are always shown. Volume down, Volume up and Power can be hidden in **Settings → Phone taskbar**, under **Show on the bar**. The phone's own buttons (Back, Home, Recent) can't be moved or removed.

### Tools

Folded, Tools is a small key marked **Tools** on the right edge of the screen. Tap it, or pull it toward the middle, to open it. There are two layouts:

- **Bottom panel** (the default): everything at once, along the bottom of the screen. While it is open it covers the taskbar and the lower part of the picture. It starts folded. Press **Hide**, or tap or drag down the handle at the top, to fold it.
- **Side rail**: a narrow strip on the right edge with **Stream**, **View**, **Capture** and **Device**. Press one to open its list; press anywhere else to close the list. The arrow at the bottom folds the rail. On a tall screen it starts open.

![Tools as a side rail on the right edge, with the View list open beside it.](images/control-phone-tools.jpg)

*Tools as a side rail, with the View list open.*

**Moving them.** Drag the folded **Tools** key, or the grip at the top of the rail, up or down the edge. With a keyboard, the arrow keys move them while they have the focus. The place is remembered for each screen width, so an upright and a turned phone each keep their own, and Tools never leaves the screen or covers the taskbar. **Settings → Control** has the way back.

To switch, press **Side rail** at the top right of the bottom panel or **Bottom** on the rail, or choose under **Settings → Control**. The choice is remembered for this browser.

Stream settings are at the top of the bottom panel, or under **Stream** on the rail:

| Control | What it does |
|---|---|
| **Quality** | Same as on desktop: Low, Balanced, High, Original or Custom. For Custom the current values are shown; **Edit** opens Settings. |
| **Audio** | Sound from the phone on or off. |
| **Screen off** | Turns the phone's screen off while you keep control. |
| **Stay awake** | Keeps the phone awake. |
| **Force portrait** | Keeps the phone upright, with **Force landscape apps too (Strict)** under it while it is on. |

The tools are keys in the bottom panel and lists on the rail. A tool that is on has the accent colour and a dot.

| Tool | Rail list | What it does |
|---|---|---|
| **Keys** | View | Typing goes to the phone (on or off). |
| **Touch** | View | Touch on or off. |
| **Rotate** | View | Rotates the phone. |
| **Full** | View | Fullscreen. |
| **Pop out** | View | Keeps the picture on top of other windows. |
| **Grid** | View | Grid view on or off. |
| **Refresh** | View | Restarts the video. |
| **Quiet** | View (a switch beside the keys in the bottom panel) | Every online Android phone: screen off and muted. |
| **Macros** | View | Opens the Macro sheet. |
| **Manage** | View | Lists the other tabs (Manage, Apps, Files, Macros, Shell Automation, Developer, Hosts, Settings and the rest) so you can switch. |
| **Record**, **Replay** | Capture | Record touches and play them back. |
| **Install** (APK) | Capture | Install an APK file. |
| **Stats** | Device | Shows or hides the stats line. |
| **Devices** | Device | Opens the full-screen Devices list with cards, mode switch, Select all, Clear, Reconnect video and groups. Choosing a phone closes it again; **Close** leaves it. |
| **Cursor** | Device | Cursor mode. |
| **Restart** | Device | Reboots the target phones, after confirmation. |
| **Info** | Device | Opens the info page for the phone. |
| **Actions** | Device | Menu with **Reconnect video**, **Restart ADB** and **Power off**. Each asks first. |

If the Pop out or Fullscreen features are not supported by your browser, those tools do not appear. For an iPhone, only what it can do is shown (see [iPhones](#iphones)).

### Customising the taskbar

You can change which tools are on the taskbar, and their order, in two places. Both change the same list.

On a touch screen, press and hold any taskbar button for half a second to open **Settings → Phone taskbar** directly. A quick tap shows the button's name above the bar.

**From Tools**

1. Open **Tools**. In the bottom panel press the pin key (it shows how many are pinned, for example "3 pinned"); on the rail press **Pin**. This is pin mode.
2. Tap a tool to add it to the taskbar or remove it. A filled pin marks the pinned ones. In pin mode on and off are not shown, and tapping a tool pins it instead of using it.
3. Press **Done** to leave pin mode. **Reset** (shown while pinning) removes all pins.

**From Settings**

1. Open **Settings** and find **Phone taskbar**. Switch a tool on to add it, or off to remove it.
2. Under **Order (left to right)**, press **Up** or **Down** on a pinned tool to move it.

Each tool can be pinned once. When you reach the limit of 19 tools, the other switches are greyed out until you turn one off. Pins and the Show on the bar choices are saved on the ADBoard computer, so every browser that opens this ADBoard shows the same taskbar, and it is kept after you restart ADBoard or refresh the page.

These tools can be pinned: Keyboard, Touch, Record, Replay, Refresh, APK, Grid, Stats, Devices, Manage, Cursor, Restart device, Device info, Device actions, Rotate, Fullscreen, Pop out, Quiet mode and **Macros** (opens the Macro dock). Fullscreen and Pop out only appear in browsers that support them. Stream quality and the other settings stay in Tools. A dot on the Macros button means a macro is running.

### Stats on a phone

Press the **Stats** button (in Tools or pinned on the taskbar) to hide or show the stats line under the picture. It is shown by default. On a very narrow screen (under 640 pixels) the line scrolls slowly across so all of it can be read.

## The stats line

A single line of live numbers for the phone you are looking at. It sits at the bottom of the window on desktop, and under the picture in the phone-sized layout. In Grid view each tile has a shorter version under its picture.

| Item | Meaning |
|---|---|
| Size, for example 1080×2400 | The picture size of the live stream. |
| Battery | The phone's battery level, or a dash if unknown. |
| Temperature | The phone's temperature, in degrees C, or a dash. |
| **CPU** and **RAM** | Percent used. Shown only when the computer running the phone connection can report them. |
| fps | Frames per second of the live picture. |
| Rate | Video data rate, in kbps or Mbps. |
| Codec | The video format, normally h264. |
| A message | Shown only when something is wrong, for example "unauthorized - unlock USB debugging", "ADB offline - reconnect", "stream starting..." or "stream error - tap Refresh or Reconnect". |

If no phone is selected, it says "No active device".
