Back to the [guide index](README.md)

# Manage

The Manage tab is where you look after your phones as devices. You can restart their live picture or their ADB link, reboot or shut them down, read their details and add phones over Wi-Fi. **Information** shows the one phone you pick; **Actions** and **Tweaks** work on the phones you tick.


**ADB** (Android Debug Bridge) is the tool ADBoard uses to talk to your phones. "ADB link" below means that connection between the ADBoard computer and one phone.

## Contents

- [The common layout](#the-common-layout)
- [Actions](#actions)
- [Information](#information)
- [Wireless](#wireless)
- [Tweaks](#tweaks)
- [Recovery list](#recovery-list)
- [How to](#how-to)
- [Good to know](#good-to-know)

## The common layout

The page title is **Device management**. Under it are the buttons **Information**, **Actions**, **Wireless** and **Tweaks** (and **iPhone** when one is connected). The button for the open sub-tab is filled in.

**Information** has a list of phones: pick the one to inspect. **Actions** and **Tweaks** show **Batch selected (N)** with a tick box per phone. A result list and, if any phone is offline, the recovery list follow.

The list starts with the phones Control drives, or the phone you opened Manage for from its menu. If you then tick others, a line says **Not the same phones as Control** and **Use Control targets** puts Control's back. **Tweaks** lists Android phones only.

## Actions

![The Actions sub-tab with four buttons and the target list](images/manage-actions.jpg)

*Actions: four buttons act on the ticked phones.*

| Button | What it does |
|---|---|
| Reconnect video | Restarts the live picture and touch of each ticked phone. They stop for a moment. Works on phones that are offline too. |
| Restart ADB | Drops the ADB link of each ticked phone and brings it back. The phone goes offline for a few seconds, and installs, file transfers and macros running there are interrupted. Works on offline phones too. |
| Reboot | Restarts the phone. |
| Shutdown | Powers the phone off. A powered-off phone has to be switched on by hand. |

All four ask first, name the phones and say what is interrupted. An iPhone can only do **Reconnect video**; for the other three the box says which iPhones are left out. If a [virtual display](control.md#virtual-displays) is ticked, the box says that the whole phone is affected.

Under these buttons is **Force portrait**, for the ticked Android phones:

| Control | What it does |
|---|---|
| Standard / Strict | Standard turns auto-rotate off and keeps the phone upright. Strict also holds apps and games that ask for landscape upright, where Android supports it. |
| Turn on / Turn off | With more than one phone ticked it asks first, names the phones and counts what it skips (iPhones, virtual displays, offline phones). Off gives each phone back the rotation setting it had before; a phone ADBoard has no earlier setting for gets auto-rotate switched on. |

Reboot and Shutdown ask a little more:

- With one phone ticked, the box is titled "Reboot Device?" or "Shut down device?" and lists the phone's name. Press **Reboot** or **Shutdown** in the box to go ahead, or **Cancel** (or the Escape key) to back out.
- With several phones ticked, the box is titled "Reboot 3 devices?" (or "Shut down 3 devices?"), lists every name and warns that this affects every checked phone. The confirm button stays greyed out until you type the word `reboot` or `shutdown` in the box.

## Information

Details for one phone: pick it in the list on the left (or across the top on a narrow screen). Tick boxes elsewhere do not change it.

| Card | What it shows |
|---|---|
| Identity | Name, brand and model, Android version with API level and security patch, serial, CPU ABI, and the phone's group, tags and notes. |
| Display and state | Resolution, density, refresh rate, orientation, awake and locked state, locale and timezone. |
| Health and hardware | Battery level, charging source, health and voltage, temperature, RAM, storage and uptime. |
| Real hardware | What the phone's kernel and drivers show, whatever its ROM says: factory product code, chip, CPU clock speeds, panel size, camera sensors and battery capacity. A row is left out when the phone does not give it, and the whole card when it gives none. |
| Network | IPv4 and global IPv6, network type, Wi-Fi name, signal, band and link speed, gateway, DNS, MAC, VPN and carrier. |
| Connection and agent | USB or network, the wireless endpoint, host, ADB state, whether Shizuku runs, and when an offline phone was last seen. |

**Copy** buttons sit beside IPv4, Serial and the wireless endpoint. The phone on screen is read again every 15 seconds while the page is in front; **Refresh** reads everything at once. A dash means the phone did not say. Only a Full Admin of the phone can edit group, tags and notes; tags give nobody any access.

### A phone marked "(spoofed)"

A custom ROM can call a phone by another model's name, such as a Note 8 that says it is a Galaxy S22. ADBoard then adds **(spoofed)** after the model, here and in lists that show the model name:

- On Samsung phones the factory product code and boot details still name the real model. ADBoard shows that one, with **ROM reports** underneath.
- On any phone, the chip and RAM are compared with what the claimed model was sold with (see [Phone names](hosts.md#phone-names)). A row starting **Not a** says what does not fit.
- If only the phone's vendor software names another model, a **Vendor partition says** row shows it. That is a hint, not proof.

The phone itself is not changed. A phone with no mark is one where nothing disagreed, which is not proof that it is genuine.

ADBoard also reads each phone once when it connects and keeps the last snapshot (`device\device-info.json` in the data folder), so an unplugged phone still appears here, marked Offline with its last address and serial.

## Wireless

![The Wireless sub-tab with the pairing form](images/manage-wireless.jpg)

*Wireless: add a phone over Wi-Fi.*

This lets you connect a phone without a cable. The phone and the ADBoard computer must be on the same network. Wireless connections need a phone that supports Wireless debugging and working ADB.

Wireless pairing is only here (it is no longer in the Devices column of Control). The sub-tab opens with an **Add wireless** button (it opens or closes the form) and a form that starts open.

First, on the phone: open Developer options and turn on Wireless debugging. (Developer options is hidden until you tap the phone's Build number seven times in Settings, About phone.)

| Control | What it does |
|---|---|
| Pair with QR code | Starts QR pairing. A QR code appears. |
| Cancel (under the QR code) | Stops the QR pairing and hides the code. |
| Address | The phone's IP address, optionally with a port, for example 192.168.1.20:5555. If you leave the port out, 5555 is used. Spaces and symbols such as ; & \| are refused. |
| Pairing port | The "pairing" port shown on the phone's pairing screen (a different number from the connect port). Only needed with a pairing code. |
| Pairing code | The 6-digit code shown on the phone. Needs the pairing port too. |
| Add device | Connects (and pairs first, if you filled in the pairing port and code). The button reads "Connecting..." while it works. |
| Remove (next to a saved address) | Disconnects that phone and forgets the address, after asking. |

Messages appear under the form: grey for normal news, orange for errors. Successfully added phones are remembered in a saved list at the bottom of the form, so ADBoard can reconnect to them later.

## Tweaks

One card per ticked, online phone, with three switches. Each switch shows what the phone reports, so a switch that won't stay on means the phone refused the change (the reason shows under the card).

| Switch | What it does |
|---|---|
| Hide Developer options | Apps see Developer options as off. USB and wireless debugging stay on, so ADBoard keeps the phone. A few phones still drop the connection: try one phone first. |
| Phantom process killer off | Stops Android 12 and newer from killing long-running background processes (Termux, Shizuku). |
| Force dark | Dark rendering for apps without a dark theme. Resets when the phone restarts and does little on Android 16. |

The card also shows whether **Shizuku** is running, with **Start** when it isn't. **Start Shizuku on all** starts it on every phone listed, which you need after a reboot. Open the Shizuku app once on each phone first. **Refresh** reads everything again.

**Auto-install Shizuku** (one phone, or all listed) installs the latest [Shizuku-Next](https://github.com/rushiranpise/Shizuku-Next) release. See [phone controls](../phone-controls.md#auto-install-shizuku).

## Recovery list

Whenever a phone is not online, an orange card appears at the bottom of every Manage sub-tab. It says which phone is offline and when it was last seen. It has three buttons:

| Button | What it does |
|---|---|
| Reconnect video | Same as the Actions button, for this phone only. |
| Restart ADB | Same as the Actions button, for this phone only. |
| View logs | Opens Developer, Logs for this phone. See the [Developer guide](developer.md). |

## How to

### Add a phone over Wi-Fi with a QR code

1. On the phone, turn on Developer options, then Wireless debugging.
2. In ADBoard open Manage, then **Wireless**, and press **Pair with QR code**.
3. On the phone, in Wireless debugging, tap Pair device with QR code and scan the code on screen.
4. Watch the message under the code. When pairing finishes, the phone is saved and shows up in the saved list and the device list.

### Add a phone over Wi-Fi with a pairing code

1. On the phone, open Wireless debugging and tap Pair device with pairing code. The phone shows a code and a pairing address and port.
2. In ADBoard, type the phone's IP address in **Address**, the pairing port in **Pairing port** and the code in **Pairing code**.
3. Press **Add device**.

Once a phone has been paired, you can connect later by entering just the address and port from the main Wireless debugging screen.

### Reboot a phone safely

1. Open **Actions** and tick only the phone you mean.
2. Press **Reboot**.
3. Check the name in the box, then press **Reboot** in the box.

## Good to know

- Nothing happens until at least one phone is ticked. Buttons do nothing with an empty selection.
- Every action asks first. For Reboot and Shutdown of more than one phone you must also type the word to confirm.
- The result list shows one line per phone: a tick and the outcome, a cross and the error, or a dash and "Skipped" for phones you did not tick. A ticked phone that is offline shows "No result", because ADBoard does not send commands to phones that are not online. The exceptions are Reconnect video and Restart ADB, which do try offline phones.
- Phones on another computer ("host") are handled by that computer. If it cannot be reached, the result line says so. See the [Hosts guide](hosts.md).
