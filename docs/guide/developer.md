Back to the [guide index](README.md)

# Developer

The Developer tab is for people who want to look under the bonnet. **ADB Shell** runs a text command on one or more phones and shows what each one answers. **Logcat** follows a phone's own log, **Logs** shows how each phone's live session is doing, and **Diagnostics** reads facts about one phone and about ADBoard.

**ADB** (Android Debug Bridge) is the tool ADBoard uses to talk to phones. The **shell** is the phone's command line.

## Contents

- [ADB Shell](#adb-shell)
- [Logcat](#logcat)
- [Logs](#logs)
- [Diagnostics](#diagnostics)
- [How to](#how-to)
- [Good to know](#good-to-know)

The page title is **Developer**, with four buttons: **ADB Shell**, **Logcat**, **Logs** and **Diagnostics**. iPhones appear only in **Logs**; the other three need adb and list Android phones.

## ADB Shell

![The ADB Shell sub-tab with command box, history and Run](images/developer-shell.jpg)

*ADB Shell: type a command, tick phones, press Run.*

| Control | What it does |
|---|---|
| Command | The command to run. It starts with `pm list packages` (list the installed apps). The hint shows `dumpsys battery`. |
| Recent commands (drop-down under "History") | Your last commands. Picking one puts it in the Command box; it does not run it. |
| Target devices | Tick the phones to run it on. The list starts with the phones Control drives. If you then tick others, a line says **Not the same phones as Control** and **Use Control targets** puts Control's back. |
| Run | Runs the command on every ticked phone. Pressing Enter in the Command box does the same. |

Below Run you see two things:

- The **result list**: one line per phone with a tick and the phone's answer, or a cross and the error. Phones you did not tick show "Skipped".
- A dark box that keeps a running log of this visit: each command, preceded by `$`, then one line per phone. The newest is on top, and it holds the latest 80 lines. It clears when you reload the page.

### Rules and limits

- The command must be one line. Line breaks are refused ("shell command must be a single line"), as are empty commands and commands longer than 2000 characters.
- Nothing is run on a phone that is not ticked, and nothing is run if the box is empty.
- The command runs exactly as typed in the phone's shell, so normal shell features such as pipes work. There is no list of blocked commands and no confirmation, so commands that delete or change things will do so. Take care.
- ADBoard waits for the command to finish and then shows the whole answer. Commands that never end (or that expect you to type back, like a live view) are not suited to this box.
- Recent commands keeps the last 40 different commands, newest first. They are remembered in this browser only.

## Logcat

A phone's live log (Android's `logcat`). Choose the **Phone**, optionally an **App** (its package id, so only that app's lines show) and a minimum **Level**, then press **Start**. Lines are coloured by level and the view follows the newest line unless you scroll up.

- **Search lines** filters what is shown. **Pause** stops adding lines, **Clear** empties the view and **Save .txt** downloads what is in it (the last 3,000 lines).
- **Restart** applies a new phone, app or level. **Stop** ends the log.
- A very busy log is thinned to 2,000 lines a second; the line count says how many were skipped.
- App crashes are also recorded in **Events** for every phone, whether or not this tab is open.

## Logs

![The Logs sub-tab listing each phone's session status](images/developer-logs.jpg)

*Logs: one card per phone with its session state and latest note.*

Logs lists every phone, one card each. The card shows the phone's name, its session state (for example streaming, or its online/offline state if it has no session), and the latest note ADBoard recorded for it, such as why a stream stopped. If there is no note yet, it says "No session note yet."

This is a status view, not a stream of the phone's own system log. The **View logs** button on an offline phone in Manage takes you here (see the [Manage guide](manage.md#recovery-list)).

## Diagnostics

Read-only facts about one phone and about ADBoard itself:

- **ADBoard agent and connection**: mode, version, uptime, round trip from this page, outages seen, open pages, connected agents, MCP on or off.
- **ADB and transport**, **scrcpy session** (server version, codec, size, target and measured source FPS), **Shizuku runtime** (version, running, UID 2000 = shell or 0 = root) and four **developer flags**.
- **System properties**: `getprop`, searchable and copyable.
- **Logcat snapshot**: the newest 400 lines at a chosen level, filtered, at most 128 KB.

A dash means unset or not reported. Hardware details stay in Manage, Information. Everything but the agent card needs Full Admin of the phone.

## How to

### Run a command on several phones

1. Open Developer, then **ADB Shell**.
2. Type the command, or choose one under **Recent commands**.
3. Tick the phones in **Target devices**.
4. Press **Run** and read the result list.

### Check a phone's battery

1. Type `dumpsys battery` in the Command box.
2. Tick one phone and press **Run**.
3. Read the numbers (such as level and temperature) in the result line.

### See why a phone is not streaming

1. Open **Logs**.
2. Find the phone's card and read its state and note.

## Good to know

- Only single-line commands are accepted, up to 2000 characters.
- There are no confirmations in the shell. Be careful with commands that remove files or change settings.
- Offline phones are not sent commands. A ticked offline phone shows "No result".
- Results can be long. The result list shows the phone's full answer on the line; the dark log box scrolls sideways.
- Phones attached to another computer are run through that computer (see the [Hosts guide](hosts.md)).
