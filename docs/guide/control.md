# Control

**Control** is the first tab in ADBoard and the one you will use most. It shows a live picture of an Android phone and lets you tap, swipe and type on it from your computer or from another phone. You can drive one phone, a few ticked phones, or every online phone at once. Around the picture you get buttons for Back, Home and Recent, volume and power, screenshots, stream quality, your saved apps, and a Grid view that shows all your phones as tiles. On a phone-sized screen the same tools move into **Tools** (a bottom panel or a side rail) and a bottom taskbar.


## Contents

- [What you see on screen](#what-you-see-on-screen)
- [Controlling the phone](#controlling-the-phone)
- [Who gets your input: Selected, Multi and All](#who-gets-your-input-selected-multi-and-all)
- [The tool row](#the-tool-row)
- [More tools (the ^ button)](#more-tools-the--button)
- [Virtual displays](#virtual-displays)
- [App shortcut buttons](#app-shortcut-buttons)
- [Grid view](#grid-view)
- [Folding the side panels](#folding-the-side-panels)
- [Fill window](#fill-window)
- [Macro panel](#macro-panel)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [The phone-sized layout](#the-phone-sized-layout)
- [The stats line](#the-stats-line)

## What you see on screen

On a desktop-sized window (1024 pixels wide or more) Control has three columns.

![The Control tab on a desktop window: Screens on the left, the phone in the middle, Devices on the right.](images/control.jpg)

*The main Control view.*

| Area | What it holds |
|---|---|
| **Screens** (left column) | A small live picture of every online phone. Click one to show it in the big view. Offline phones are not listed; if none are online it says "No online screens". |
| **Phone view** (middle) | The big live picture of the chosen phone. **Vol+** and **Vol-** sit on its left, **Power** on its right. Under it are **Back**, **Home** and **Recent**, then your app shortcut buttons, then the tool row. |
| **Devices** (right column) | A card for every phone, then the control mode switch, **Select all**, **Clear**, **Reconnect** and any saved groups. |
| **Stats line** (bottom of the window) | One line of live numbers for the chosen phone. See [The stats line](#the-stats-line). |

The top of the window shows the section tabs (Control, Manage, Apps and so on) and an "online" counter, for example "3/4 online". If sign-in is turned on you also see your user name and **Sign out**.

### Device cards

Each card in the Devices column shows:

- a tick box (see [Multi](#who-gets-your-input-selected-multi-and-all)),
- the phone's name,
- its state: **Online**, **Offline** or **Unauthorized**,
- its model and screen size,
- battery and temperature when known,
- a **...** button (also opens on right-click) with a menu of actions for that phone, such as Reconnect, Restart ADB, Reboot, Shutdown, Install APK, Open Shell, Device Information and [Add virtual display](#virtual-displays).

If a phone is unauthorized, the card says "Authorize USB debugging on the device." If it cannot be reached, it says "Device unreachable."

Click a card to make that phone the one you see and control. Ctrl-click, Shift-click or Cmd-click adds or removes it from the ticked set.

Above the cards, **Add wireless** lets you connect a phone over Wi-Fi without a cable. It guides you through pairing with a QR code, or with a pairing port and code, using Android's Wireless debugging. If your phones come from more than one computer, the cards are grouped under that computer's name.

### What the phone view can show

- The live picture, once the first video frame arrives. Until then you may see "Waiting for keyframe..." or "Connecting video...".
- For an offline or unauthorized phone, an overlay with the reason and a **Reconnect** button.
- If the video drops, a "Stream error" notice. Press **Refresh** or use Reconnect.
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

When **All** or **Multi** is the control mode and more than one phone is controlled, the screen shows "Controlling N phones" in its corner, so a press there is never a surprise.

### Touch switch

**Touch** is on by default. When it is off, clicking and dragging the picture does nothing, so you can look without touching. Starting **Record** turns Touch on for you.

### Cursor mode

**Cursor** (in More tools) sends every click as a mouse click instead of a finger. Android then shows a mouse pointer on the phone, and moving your mouse over the picture moves it. Without Cursor mode, a mouse still works, but a touchscreen is treated as a finger.

## Who gets your input: Selected, Multi and All

The control mode decides which phones receive your taps, swipes, typing, Back/Home/Recent, volume and power.

| Mode | Who gets your input |
|---|---|
| **Selected** | Only the phone you are looking at. The counter under the word always shows 1. |
| **Multi** | The phones whose tick box is ticked. The counter shows how many are ticked. |
| **All** | Every online phone. The counter shows how many are online. |

Offline phones never receive input, in any mode.

The switch sits in the Devices column (and in the Grid view bar). Below it:

| Button | What it does |
|---|---|
| **Select all** | Ticks every online phone and switches to Multi. |
| **Clear** | Unticks everything and goes back to Selected. |
| **Reconnect** (shows the count, for example "Reconnect 2 phones") | Restarts the live screen on the target phones. Ticked phones that have gone offline get an ADB reconnect instead. A short note under the buttons says how it went. |

Ticking a tick box, or Ctrl/Shift/Cmd-clicking a card or screen tile, adds a phone to the ticked set. If you were in Selected mode, ADBoard switches to Multi for you.

### Group control

If you have saved groups of phones (in the **Shell Automation** tab, under Groups), a **Group control** row appears under the buttons, with one button per group and the number of phones in it. Click a group to tick exactly that group's phones and switch to Multi. The group button is lit while it matches your ticked set.

The mode and the ticks only affect where input goes. The big picture always shows one phone, the highlighted one.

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
| **Quality** | Low, Balanced, High, Original or Custom. A line under the controls shows what the choice means: Low is 720 px, 1 Mbps, 15 fps; Balanced is 1280 px with the default rate; High is 1920 px, 8 Mbps, 60 fps; Original is native size, 16 Mbps, 60 fps. A higher setting looks sharper but uses more bandwidth. |
| **Custom** fields | When Quality is Custom: **Max size px** (longest side, 0 to 4096, 0 means the phone's own size), **Bitrate Mbps** (0.25 to 40), **FPS** (5 to 120), then **Apply**. Values outside the range are corrected for you. |
| **Size** | Changes the screen size of every online phone: **Each phone** (back to normal), **900×1600**, **16:9**, **20:9**, or **900×1600 · 320 dpi**. This really changes the phone's display size, which is useful for matching macros made on one size. Streams restart afterwards. |
| **Audio** | Plays the phone's sound on your computer. |
| **Screen off** | Turns the phone's own screen off while you keep controlling it. |
| **Stay awake** | Stops the phone from going to sleep while connected. It does not turn the screen off. |
| **Quiet mode** | Turns the screen off and mutes the sound on every online phone, not only the targets. |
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
| **Rotate** | Turns the phone a quarter turn. Needs the live screen. |
| **Fullscreen** | Makes your browser go fullscreen (Esc leaves). This is different from Fill, which only resizes inside the page. |
| **Pop out** | Opens a small always-on-top window of the phone. In Chrome and Edge you can tap and drag the picture in that window to control the phone. Other browsers get a view-only picture-in-picture window. It needs a live picture. |

Then, after the label **Device actions**:

| Button | What it does |
|---|---|
| **Reconnect video** | Restarts the live screen session. |
| **Restart ADB link** | Reconnects ADB for the phone. |
| **Power off** | Shuts the phone down, after a confirmation (type "power off" when it affects more than one phone). |

These actions go to the current targets (see [Selected, Multi and All](#who-gets-your-input-selected-multi-and-all)) and skip offline phones. A line under the phone reports the result, with a **dismiss** link.

## Virtual displays

A virtual display is a second, independent Android screen on a phone. Use it to run an app on its own screen while the phone's own screen stays free. It needs Android 13 or newer and scrcpy 3.0 or newer, and it has no audio yet.

**Add one:** in the Devices list, open the three dots (⋯) on a phone and choose **Add virtual display**. Pick a size, check the density, optionally type an app to start (a package name such as `org.mozilla.firefox`), and press **Create display** or Enter. The box starts from what you chose in [Settings → Virtual displays](settings.md#virtual-displays) and remembers your last choice. The new screen appears as another phone named like "Pixel (virtual 1)", with its own live picture, in the Devices list and in Grid view. Touch, swipe and typing on it go to that display only, never to the phone's own screen.

**Use one:** open the three dots on the virtual display and choose **Virtual display**. **Start an app on this display** takes `package/.Activity`, for example `com.android.settings/.Settings`. **Close display** stops it, and the apps on it close with it.

Things to know:

- Each phone may have only as many as the **Displays per phone** setting allows (1 by default). Close one before adding another, or raise the limit in Settings.
- Size and density can't be changed later; close the display and add a new one.
- The reboot, app-command and shell actions are for the phone itself and do not work on a virtual display yet.
- Some apps refuse to run on a second screen, or show black. Some phone makers limit second screens.
- A virtual display closes when its phone is unplugged. See [Troubleshooting](troubleshooting.md#a-virtual-display-wont-start).

## App shortcut buttons

Under the phone, above the tool row, you get one button per app saved on the **Apps** tab. Click a button to launch that app on the target phones. A note says "Opened <app>" or shows the error. The row scrolls sideways if you have many. It is hidden in Grid view and when no apps are saved.

Each button shows an icon and the app's name. The icon is chosen like this:

1. If you typed an icon (for example an emoji) when saving the app, that is used.
2. Otherwise, ADBoard reads the app's own icon from the phone.
3. If neither works (for example the phone is off, or the app has no readable icon), you get a coloured badge with the app's first letter.

Hover over a button to see the app's package name.

## Grid view

Grid view shows every phone as a live tile, so you can watch and drive many phones at once. Open it with the **Grid** button, with Alt+Shift+G, or from More tools -> **Arrangement**. Leave it with **Exit** in the bar or the same shortcut. While Grid view is open, the Screens and Devices columns and the tool row are hidden.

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

Every phone is shown, including offline ones, which say "ADB offline". Under each picture is a strip with an **Include** tick box, the phone's name and a short stats line, and a **Focus** button (the expand arrows) that closes the grid and shows that phone in the normal view. Nothing covers the picture.

What your touches do depends on the mode:

| Mode | What a touch on a tile does |
|---|---|
| **Selected** | Goes only to the phone you touched. |
| **Multi** | A touch on a ticked (highlighted) tile goes to all ticked phones. A touch on an unticked tile goes only to that phone. |
| **All** | A touch on any online tile goes to every online phone. |

Hover over the mode switch to see this explained for your current state, such as "Touch on a highlighted tile goes to 2 phones" or "No phones checked - tick Include on a tile". Ticking **Include** in Multi adds or removes a phone from the group. In All mode, unticking a tile means "all except this one": the other online phones are ticked and the mode switches to Multi.

## Folding the side panels

On a desktop window, the **Screens** and **Devices** columns can be folded to give the phone more room.

- Click the arrow button in a column's header to fold it. It turns into a thin tall strip with the name and a count. Click the strip to open it again.
- Or use Alt+Shift+[ for Screens and Alt+Shift+] for Devices.

When a column is folded, the freed space is used for the controls: the Back/Home/Recent row, the app shortcuts, the tool buttons and the stream options all move into that column, one below another, with text labels, so the phone gets the full height. The More tools panel is not needed there, because its options are shown directly. If both columns are folded the controls go to the right. The fold state is remembered.

While the Devices column is folded you cannot reach the Selected / Multi / All switch there. Use the Grid view bar, or unfold Devices.

## Fill window

**Fill** (or Alt+Shift+F) makes the phone take over the whole window and hides the section tabs, the Screens column and the Devices column. Back, Home, Recent, Vol-, Vol+ and Power form one row under the picture, followed by icon buttons: Refresh, Keyboard, APK, screenshot, screen recording, Screens (opens a list of phones), Grid, Record and Replay, and **Exit fill** to come back. The stream options and device actions appear under that row. Fill is available on desktop windows only. On a phone-sized screen the view always fills.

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
| Alt+Shift+[ | Fold or unfold the Screens panel |
| Alt+Shift+] | Fold or unfold the Devices panel |

Back, Home and Recent do nothing when the phone is offline. The fold shortcuts work only while the side columns are shown.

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

To switch, press **Side rail** in the bottom panel or **Bottom** on the rail, or choose under **Settings → Control**. The choice is remembered for this browser.

Stream settings are at the top of the bottom panel, or under **Stream** on the rail:

| Control | What it does |
|---|---|
| **Quality** | Same as on desktop: Low, Balanced, High, Original or Custom. For Custom the current values are shown; **Edit** opens Settings. |
| **Audio** | Sound from the phone on or off. |
| **Screen off** | Turns the phone's screen off while you keep control. |
| **Stay awake** | Keeps the phone awake. |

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
| **Quiet** | View (a switch beside the keys in the bottom panel) | Every online phone: screen off and muted. |
| **Macros** | View | Opens the Macro sheet. |
| **Manage** | View | Lists the other tabs (Manage, Apps, Files, Macros, Shell Automation, Developer, Hosts, Settings and the rest) so you can switch. |
| **Record**, **Replay** | Capture | Record touches and play them back. |
| **Install** (APK) | Capture | Install an APK file. |
| **Stats** | Device | Shows or hides the stats line. |
| **Devices** | Device | Opens the full-screen Devices list with cards, mode switch, Select all, Clear, Reconnect and groups. Choosing a phone closes it again; **Close** leaves it. |
| **Cursor** | Device | Cursor mode. |
| **Restart** | Device | Reboots the target phones, after confirmation. |
| **Info** | Device | Opens the info page for the phone. |
| **Actions** | Device | Menu with **Reconnect video**, **Restart ADB link** and **Power off**. |

If the Pop out or Fullscreen features are not supported by your browser, those tools do not appear.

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
