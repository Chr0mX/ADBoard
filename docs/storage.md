# Where ADBoard keeps your data

ADBoard keeps everything you make or change in one **data folder**. On the Windows pack that folder is `ADBoard` in the repository root, for example `D:\GitHub\Phone-farm\ADBoard`. Other installs use `adboard-data` next to `ADBoard.exe`. Git pulls, updates and reinstalls don't touch it.

The **Storage** tab shows where the folder is, how big each part is, and lets you choose another location.

| Where the folder comes from | When |
|---|---|
| `ADBOARD_DATA_DIR` | Set in the environment. This always wins. |
| The location saved in the **Storage** tab | `adboard-location.json` in the app folder. Takes effect on the next start. |
| `ADBOARD_APP_DATA_DIR`, or `adboard-data` beside the executable | The app folder. The Windows pack sets `ADBOARD_APP_DATA_DIR` to `ADBoard` in the repository root. |
| Your user folder (`%LOCALAPPDATA%\ADBoard` on Windows, `~/Library/Application Support/ADBoard` on macOS, `~/.local/share/ADBoard` on Linux) | When it already holds data and the app folder doesn't. It is kept there until you move it. |

## Changing the location

In the **Storage** tab:

- Under **Switch Storage Location**, click **App Folder (Default)** or **User Folder** to change the location between the app folder and your user folder. If the other folder already has data, ADBoard only saves the location and copies nothing. If it is empty, the data is copied there and checked first. Both copies are kept, so you can switch back at any time.
- **Use this folder** saves a folder that already has data, or an empty one. Nothing is copied.
- **Move data** copies everything into a new folder, then checks the copy before saving the location. A folder that already has files is refused. A folder that holds only `temp` counts as empty. Temporary files (`temp`) are never copied. The old folder is never deleted.

Restart ADBoard to use the new folder. Stop changing things while a move runs.

## Folders

ADBoard creates the folders below when it starts, so they exist even when empty. Only `cache` and `tools` wait until there is something to put in them, and so does each file.

```
ADBoard\
├── macros\          <Name>.json   one file per touch macro
│                    _workspace.json              tab order and the open tab
├── shell_scripts\   <Name>.json   one file per Shell Automation script
│                    _library.json                apps, variables, groups, tags, phone profiles
├── config\          user_config.json             settings shared by every browser
│                    browser_state.json           layout and navigation, per browser
│                    builder_state.json           Shell Automation / Macros editor state, per browser
│                    macro_queue.json, macro_schedules.json, macro_assignments.json
│                    wireless_devices.json        saved Wi-Fi ADB phones
│                    node.json                    Controller or Agent mode, and the agent's advertised address
│                    controllers.json             saved controllers with their tokens (this computer only)
│                    virtual-display.json         virtual displays allowed per phone, once set in Settings, and the displays to open again after a reconnect
│                    quiet-cycle.json             the Quiet Mode Loop: its times and the phase it is in
│                    quiet-volumes.json           each phone's volume from before it was muted, to put it back
│                    portrait-state.json          each phone's rotation from before Force portrait, to put it back when it is turned off (not in the Full backup: it only fits the phones as they are now)
│                    mcp.settings.json            the MCP server's switches, account and token hash
│                    auth.json                    the single account of versions before users (read once, then left untouched)
│                    auth.users.json              accounts: name, role, status, Argon2id hash, last sign-in
│                    auth.access.json             groups, who has which level on which phone or group, phone names and notes
│                    auth.passkeys.json           registered passkeys per account (public keys only)
│                    auth.sessions.json           signed-in browsers, as hashes only, so a restart signs nobody out
│                    auth.totp.json               two-step sign-in: sealed secrets and hashed recovery codes per account
│                    auth.totp.key                the key those secrets are sealed with
│                    auth.settings.json           proxy and skip-sign-in settings saved from the web page
│                    monitoring.json              notification channels with their secrets, rules, health limits, history limits (agent only, never sent to browsers)
│                    push.json                    browsers that get notifications, and the key pair they are sent with (secret)
│                    rules.json                   automatic actions
│                    ocr.json                     the text engine chosen in Settings
│                    macro-hooks.json             web addresses of schedules, as hashes only
│                    macro_resume.json            macros playing now that ask to be resumed after a restart
│                    migration.json               what was moved in from older versions
│                    .revisions.json              internal (revision numbers)
├── logs\            adboard.log (rotated at 5 MB, 3 kept), shell_run_history.json
│                    events.jsonl                 event history (Events tab), one event per line, bounded by its limits
│                    .remote-events.json          how far each other computer's events were read
│                    auth.jsonl                   the sign-in log (Settings → Sign-in log), rotated at 5 MB
│                    ios\                         what the iPhone tools printed, for iPhones on iOS 26 and older
│                    .adboard-running             present while ADBoard runs; tells a crash from a clean stop
│                    video-diagnostics-<time>-<trigger>.json   old video freeze snapshots; the page no longer saves new ones
├── backups\         history\     the last 20 saved versions of each store (Macros → Versions)
│                    deleted\     files of deleted or renamed macros and scripts
│                    corrupt\     copies of files that could not be read
│                    backup-<date>\   made by Back up and before a library import or a full restore (config without auth.sessions.json and auth.totp.key)
│                    legacy-<date>\   originals moved in from older versions
├── cache\           app-icons\<package>.png and .json: the icon and name read from your phone the first time an app is shown in a scan or without an icon (the phone must be connected; safe to delete)
├── device\          device-models.json            phone model names (Phone Models), downloaded at most once a day; safe to delete (it downloads again)
│                    device-info.json             last information snapshot of each phone (addresses, Wi-Fi name)
│                    phone-specs.json             chip and RAM per model, downloaded weekly to spot a ROM naming another phone; safe to delete (it downloads again)
├── files\           Files area: Screenshots, Recordings, APKs, Downloads
│                    Screenshots\<serial>\  each phone's screenshots; a flow's own go there too, in up to 3 folders it names
├── tools\ios\       iPhone tools downloaded in Settings (unless a tools folder ships beside the app)
└── temp\            staged uploads and installs (runtime only)
```

**Logs in another folder.** When `ADBOARD_LOGS_DIR` is set, everything listed under `logs\` goes there instead
of the data folder, except `shell_run_history.json`, which stays with the data. The Windows scripts (`run.bat`, `Start-ADBoard.ps1`) set it to the `logs` folder in the
repository root, for example `D:\GitHub\Phone-farm\logs`, unless you set it yourself. Logs from before that
stay where they were; nothing is copied.

## What is saved, and how

- **Automation files** (`macros`, `shell_scripts`) are saved as soon as you
  edit. Each file is named after the item: invalid Windows characters
  (`<>:"/\|?*`) and spaces become `_`, reserved names such as `CON` get a `_`,
  names are capped at 80 characters, and an empty name becomes
  `Untitled_macro` / `Untitled_script`. If two names would give the same file
  (Windows names ignore case) the second gets `_2`. Display names stay as you
  typed them, and two items in the same list can't share a name: a duplicate
  gets " 2".
- **Renaming** writes the new file and moves the old one to `backups\deleted`.
  The queue, schedules, per-phone choices and profiles refer to items by id, not
  by name, so renaming breaks nothing.
- **Preferences** (keyboard, stream quality, taskbar pins, grid, what a new
  virtual display starts as…) are saved in `config\user_config.json` and shared
  by every browser. **Layout** (section,
  last phone, folded panels, grid view, the phone list's filters and order, density, Files paths, the phone Tools layout and place) and **editor state** (open
  script, preview phone, selected step) are saved per browser in
  `browser_state.json` / `builder_state.json`. A browser opened for the first
  time starts from the most recent layout. Browsers keep a working copy in
  their own storage, so ADBoard still works for a moment if the agent restarts.
- **Kept in one browser only:** the control mode (Selected / Multi / All) and the
  **Touch** switch. They decide where touches from this browser go, so nothing
  done in another browser changes them, and they are in no file.
- **Kept elsewhere:** Stay awake is a setting of the phone itself, and **Displays per
  phone** belongs to the computer the phone is plugged into
  (`config\virtual-display.json` there).
- **Not saved:** passwords, session cookies and API tokens never go into these
  files. Accounts are in `config\auth.users.json`, each password only as a salted
  Argon2id hash; access levels, passkeys, signed-in browsers (only a hash of each
  cookie), two-step sign-in and the saved proxy settings are in the other `auth.*`
  files beside it ([auth.md](auth.md)). `config\auth.json` is only the account file
  of versions before users: it is read once to create the first account and then
  left as it is.
- **Temporary:** `temp`, live runs, and whether the phone Tools are folded (per tab).

Every write goes to a temporary file first and then replaces the old one, so a
crash can't leave half a file.

## File names

Macro and script files are named `<Name>.json`, for example `Arena.json` or `New_macro.json`. The folder says what a file is, and the `format` field inside each file says it again (`adboard-macros` or `adboard-shell-script`). ADBoard finds its files by that field, not by the name.

Older versions named them `<Name>.adboard-macro.json` and `<Name>.adboard-shell.json`. On the first start after the update, ADBoard renames those files to `<Name>.json` and updates the folder's index (`_workspace.json` or `_library.json`) to match, so the order is kept. If a plain `<Name>.json` already exists, the renamed file becomes `<Name>_2.json`. No file is overwritten. Each rename is recorded in `config\migration.json`.

Any other `.json` file in `macros` or `shell_scripts` is not an ADBoard file. ADBoard leaves it where it is and shows a warning.

## Editing files by hand

Safe to edit or copy in **while ADBoard is closed**:

- `macros\*.json`: a touch macro file (also what Export makes,
  so you can drop an exported macro in here).
- `shell_scripts\*.json`: a Shell Automation script file.
- `config\user_config.json`.

ADBoard notices the change at the next start. A file it can't read is copied to
`backups\corrupt` and reported in Macros or Shell Automation; the rest still
loads, and nothing is deleted.

Don't edit `.revisions.json`, `browser_state.json`, `builder_state.json`,
`migration.json` or any `auth*.json`.

## Export and import

| What | File | Where |
|---|---|---|
| One touch macro | `<Name>.json` | Macros → Export → This tab |
| All touch macros | `adboard-macros.json` | Macros → Export → All tabs |
| One Shell Automation script | `<Name>.json` | Shell Automation → Library → Export |
| Everything | `adboard-library.json` | Storage tab (export, import and backup), or Shell Automation → Export library |
| The library and this ADBoard's settings | `adboard-backup-<date>.json` | Storage tab → Full backup |
| Auto Clicker | `<Name>-autoclicker.txt` | Macros → Export (third-party format) |

`adboard-library.json` holds touch macros, Shell Automation scripts, apps,
variables, groups, phone profiles, the macro queue, schedules and per-phone
macro choices.

- **Save dialog:** Chrome and Edge open a Save dialog, which asks before
  replacing a file. Other browsers download, and add " (1)" to a duplicate name.
- **Formats:** imports recognise a file by its contents, not its extension, so
  renaming a file doesn't change what it is.
- **Older files still import:**
  - In Shell Automation: PhoneControl desk exports (`phonecontrol-desk.json`)
    and raw job JSON.
  - In Macros: `.adboard-macros.json` files and Auto Clicker configs.
- **Shell Automation → Import** adds scripts. A script that is already there
  (same id and contents) is skipped, and a name clash gets " 2".
- **Library import** offers **Add**, which keeps the current items, skips ones
  already there and renames clashes, or **Replace**, which asks to confirm.
  Either way the data folder is backed up to `backups\backup-<date>` first.

## Full backup

`adboard-backup-<date>.json` (`format` `adboard-instance`, version 1) holds two parts: the library exactly as in `adboard-library.json`, and `settings`, which the agent puts together from a fixed list. What is not on that list cannot get into the file, so a setting added later stays out until somebody decides otherwise.

| In the file | From |
|---|---|
| The library | `macros\`, `shell_scripts\`, the queue, schedules and per-phone choices |
| Settings shared by every browser | `config\user_config.json`, without the commands typed in Developer |
| Phone names, notes, tags and groups | `config\auth.access.json` |
| Saved Wi-Fi phones | `config\wireless_devices.json` |
| Virtual displays per phone, and which open again | `config\virtual-display.json` |
| When notifications are sent, quiet hours, health limits, how long history is kept | `config\monitoring.json` |
| Automatic actions | `config\rules.json` |

| Never in the file | |
|---|---|
| Sign-in | accounts, password hashes, passkeys, two-step secrets, signed-in browsers, proxy settings |
| Access | who may see or control which phone or group |
| Where notifications go | Discord and webhook addresses, headers, ntfy topics, Telegram bots, browsers |
| Other tokens | saved controllers, the MCP server's token, web addresses of schedules |
| Records | event history, the sign-in log, logs, Files, layout per browser |

Shell Automation variables and scripts are copied as written. A password typed into one is in the file.

**Restoring.** The file is checked completely, and what it would change is listed, before anything is written. A file from a newer ADBoard is refused. Then the data folder is copied to `backups\backup-<date>`, and only then is it restored:

- **Add** brings in phones, groups, addresses and actions that are missing. What is here stays. Notification rules and limits are taken from the file only while they are still on their defaults here.
- **Replace** makes these parts like the file. It needs the word `REPLACE`, which the agent checks too. A group that gives somebody access keeps its phones and stays, because removing it would change who may do what. Notification addresses stay as they are here.

If one part cannot be written, the others still are, and the message names the one that failed.

## Moving macros between controllers

**Settings → Controllers → Compare macros…** (Global Admin) lists the macros, scripts, apps and script groups of this ADBoard beside those of a saved controller, and moves the ones you tick, **from there to here** or **from here to there**. The controller needs its token saved.

- Each line says whether the item is new, newer, older, or different with no date to go by. Only new and newer ones are ticked at first. One that would replace a newer or undated copy is moved only if you tick it yourself.
- If an item changed since the list was made, on either side, it is left out and the message says so.
- Nothing is ever deleted, and the ticked phones of a macro stay each controller's own.
- The library that changes keeps its version from before in `backups\history` (**Versions** in Macros and Shell Automation).

## Moving in data from older versions

On start, ADBoard looks for data from before it used the data folder. It checks
next to `ADBoard.exe`, in the repo's `dist\windows`, the repo, the folder it was
started from, and `PHONECONTROL_DATA_DIR`. It looks for:

- `adboard-data` (macros, Shell Automation, queue, schedules, phone choices)
- `adboard-auth.json` / `rasiel-auth.json` (sign-in account)
- `data\phonecontrol-files` (Files area)
- `data\wireless-adb.json` (saved Wi-Fi phones)

Each one is copied in and read back to check it matches. Only then is the
original moved to `backups\legacy-<date>`, with a `MOVED_TO_ADBOARD.txt` note
left in its old place. Existing data is never overwritten: if the data folder
already has macros, the older copy is kept in the backup and listed in
the Storage tab, where you can import it. If a check fails, the
original stays where it was and the error is shown. The result is recorded in
`config\migration.json`.

Browser storage from older versions (`phonecontrol-*` keys) moves to the new
`adboard-*` keys the first time a browser opens ADBoard.

## Environment

| Variable | Purpose |
|---|---|
| `ADBOARD_DATA_DIR` | Data folder (portable mode, tests) |
| `ADBOARD_APP_DATA_DIR` | The app folder: the default data location and the target of the Switch button. The Windows pack sets it to the `ADBoard` folder in the repository root. |
| `ADBOARD_FILES` | Files area, if not `files` |
| `ADBOARD_TEMP` | Temp folder, if not `temp` |
| `ADBOARD_AUTH_FILE` | Path that decides where the sign-in files live, if not `config\auth.json`. The others (`auth.users.json`, `auth.access.json`, `auth.passkeys.json`, `auth.sessions.json`, `auth.totp.json`, `auth.totp.key`, `auth.settings.json`) sit beside it and take its name |
| `ADBOARD_WIRELESS` | Saved Wi-Fi phones file, if not `config\wireless_devices.json` |

Older `PHONECONTROL_*` names are still read when the `ADBOARD_*` one is not set.

## Moving the data from a command line

`scripts\move-data.ps1` (Windows PowerShell, with ADBoard closed) copies the data to the app folder, checks every file against its SHA-256 hash, and only then deletes the old folder, if you ask it to:

```powershell
.\scripts\move-data.ps1                 # copy and check, keep the old folder
.\scripts\move-data.ps1 -Delete         # also delete the old folder after the check passes
```

The script refuses to run while ADBoard is open, refuses a target that already has data, and deletes nothing if any file does not match.

