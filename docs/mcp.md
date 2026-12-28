# MCP server

ADBoard can serve its phones to AI clients that speak the [Model Context Protocol](https://modelcontextprotocol.io). The server is part of `adboard-agent`, at `/mcp` on the agent's own port (Streamable HTTP; there is no stdio mode). It is **off** unless you turn it on.

## Turn it on

In ADBoard: **Settings → MCP server** (a Global Admin, with a password set on ADBoard).

1. Switch **MCP server** on and choose the account it acts as.
2. Type your password and **Save changes**. The token is shown **once**, with a ready command for Claude Code. Only its hash is kept; **Replace token** makes a new one and ends the old one.
3. The card shows the address for clients.

The same card has **Allow control** (shell commands, wallpapers, input, live macro runs, pausing them, following, recording, file transfers and file changes, installing, changing and removing apps, saving, deleting and restoring macros, the queue) and **Allow other computers**. Both start off. Changes apply at once, with no restart, and are written to the sign-in log. While the server is off, `/mcp` answers 404.

### Or set it where the agent starts

Environment variables (see [.env.example](../.env.example)) win over the web page, which then shows them read-only:

```bash
ADBOARD_MCP=1
ADBOARD_MCP_TOKEN=<a long random string>   # for example: openssl rand -hex 32
ADBOARD_MCP_USER=<an ADBoard account>      # needed once ADBoard has accounts
```

The two switches are `ADBOARD_MCP_CONTROL=1` and `ADBOARD_MCP_REMOTE=1`. Four limits exist only here: `ADBOARD_MCP_SNAPSHOT_MAX_PX` (longest side of a screenshot, 2048), `ADBOARD_MCP_SNAPSHOT_MAX_BYTES` (its size, 4 MB), `ADBOARD_MCP_MAX_FILE_BYTES` (largest file for `push_file`, `pull_file`, `install_apk` and `read_file`, 256 MB) and `ADBOARD_MCP_MAX_INLINE_DOWNLOAD_BYTES` (the most `read_file` answers with at once, 4 MiB, from 1 KiB to 16 MiB).

## Connect a client

Claude Code:

```bash
claude mcp add --transport http adboard http://127.0.0.1:3848/mcp \
  --header "Authorization: Bearer $ADBOARD_MCP_TOKEN"
```

Or in a project's `.mcp.json` (other clients use a similar shape):

```json
{
  "mcpServers": {
    "adboard": {
      "type": "http",
      "url": "http://127.0.0.1:3848/mcp",
      "headers": { "Authorization": "Bearer ${ADBOARD_MCP_TOKEN}" }
    }
  }
}
```

## Who may do what

The token acts as the account chosen on the card (or `ADBOARD_MCP_USER`), with that account's level on each phone. The account is looked up on every request, so a change or disabling it takes effect at once. Use a Standard account with only the phones and levels the client needs. With no accounts set up at all, the token acts as the local admin, from this computer only.

| Needs | Tools |
|---|---|
| View on the phone | `list_devices`, `get_device`, `get_device_info`, `find_model` (no phone needed), `read_screen`, `list_macros`, `get_macro`, `get_runs`, `get_events`, `get_crashes`, `locate_text`, `match_template`, `wait_for_text`, `wait_until_gone`, `dump_ui_hierarchy`, `find_elements`, `wait_for_element`, `list_packages`, `get_app_controls`, `list_macro_assignments` |
| Control on the phone | `screenshot`, `start_macro` (dry run), `stop_run` |
| Control on the phone **and** Allow control | `tap`, `long_press`, `swipe`, `type_text`, `press_key`, `open_app`, `tap_text`, `tap_element`, `gesture`, `start_macro` with `dryRun: false`, `pause_run` and `resume_run` with `deviceId`, `start_recording`, `stop_recording` |
| Control on **every** phone named **and** Allow control | `start_follow` |
| Full Admin on the phone | `get_logcat` |
| Full Admin on the whole phone | `list_device_files` |
| Full Admin on the whole phone **and** Allow control | `force_stop_app`, `clear_app_data`, `uninstall_apk`, `set_app_controls`, `run_shell` |
| Any account, about its own follow session (a Global Admin: any) | `get_follow_sessions`; with Allow control, `stop_follow` and `resolve_follow_pause` |
| Global Admin | `validate_flow`, `list_macro_revisions`, `list_files`, `read_file`, `list_schedules`, `check_cron`, `convert_macro_to_flow`, `list_macro_hooks`, `manage_macro_queue` with `list`, `list_hosts`, `get_host_health`, `get_auto_rules`, `match_template` with `templatePath` |
| Global Admin **and** Allow control | `push_file`, `pull_file`, `install_apk`, `save_macro`, `delete_file`, `rename_file`, `set_wallpaper`, `delete_macro`, `rollback_macro`, `set_macro_assignment`, `manage_macro_queue` (every other action), `pause_run` and `resume_run` with `tabId` |

A phone the account may not see answers `notFound`, the same as a phone that is not there. Permissions are checked on the server for every call; what a tool says about itself (below) and what a client sends along decide nothing.

Apps and files belong to the phone, so on a virtual display `list_packages` and `get_app_controls` need View on the phone behind it, and `list_device_files`, `run_shell` and the four tools that change apps need Full Admin on it. Access to the display alone is refused.

`screenshot` needs Control because ADBoard's own screenshot does, and `get_logcat` needs Full Admin because the Logcat tab does. The log is the whole phone's, so naming a virtual display needs Full Admin on its phone as well; so do the command output and crash traces filed under a display.

## Finding, waiting and touching

These work on the screen as it is now, with the same text reading, matching, pictures and element lists that flow macros use. Positions and boxes are 0 to 1 across the screen.

| Tool | Arguments | Answers with |
|---|---|---|
| `locate_text` | `deviceId`, `texts` (any of them), `mode` (`contains`, `exact`, `regex`, `fuzzy`), `caseSensitive`, `minSimilarity`, `minConfidence`, `roi` | each match with `box`, `center`, `similarity`, `confidence`, and `capturedAtMs` |
| `match_template` | `deviceId`, `templateBase64` or `templatePath`, `templateScreen` `{width, height}`, `threshold` (0.85), `scaleTolerance` (0.1), `roi`, `maxMatches` (1, at most 5) | each match with `score`, `box`, `center` |
| `wait_for_text`, `wait_until_gone` | as `locate_text`, plus `timeoutSecs` (10, at most 60), `pollMs` (500, 250 to 5000) | what was found, or `gone`; else `timeout` |
| `dump_ui_hierarchy` | `deviceId`, `compact`, `maxNodes` (500, at most 2000) | `text`, `contentDesc`, `resourceId`, `class`, `clickable`, `enabled`, `bounds`, `depth` of each element; `truncated` when some were left out |
| `find_elements` | `deviceId`, `text`, `contentDesc`, `resourceId`, `matchMode` (`contains`, `exact`, `regex`), `caseSensitive`, `clickableOnly`, `roi` | the elements that fit, usable ones first, each with `index` and `center` |
| `wait_for_element` | as `find_elements`, plus `timeoutSecs`, `pollMs` (350 to 5000) | the elements, or `timeout` |
| `tap_text` | as `locate_text`, plus `longPress`, `durationMs`, `offsetX`, `offsetY`, `timeoutSecs` (5, 0 to 30), `maxFrameAgeMs` (5000) | what was touched and where |
| `tap_element` | as `find_elements`, plus `index`, `requireUnique` | the element touched |
| `gesture` | `deviceId`, `fingers` (1 to 10, each `points`, `durationMs` 10 to 60000, `startDelayMs`), `screen` | how many fingers played |

- **Which phones.** Text and pictures need a screen ADBoard can capture: Android, not a virtual display, and no real iPhone (the same limit as `read_screen`). The element tools are Android only. Elsewhere the answer is `unavailable`. A phone on another computer needs that computer's ADBoard updated for the element tools.
- **Elements** come from UI Automator. A game drawn on one surface lists nothing useful, and a screen that never holds still lists nothing at all. `clickable` is the element's own flag: the text inside a row that reacts to touch has none.
- **`tap_text`** looks and touches in one step. A picture older than `maxFrameAgeMs` is taken again and, where it changed, read again before anything is touched. When the text is not there, nothing is touched.
- **`tap_element`** lists the screen and touches straight after. A disabled element is not touched; with `requireUnique`, neither is one of several.
- **`match_template`** takes a PNG of at most 48 KB, each side 12 to 400 pixels. `templateScreen` is the size of the screen it was cut from (`screenWidth` and `screenHeight` of `screenshot`), so it is found on a screen of another size. A phone on another computer answers with its best match only.
- **`gesture`** plays through the same runner as touch macros: every finger is lifted on an error or `stop_run`. More than one finger needs the phone's live screen. A phone on another computer plays a gesture to its end.
- Touching tools are refused with `deviceBusy` while a macro runs on the phone. A wait ends when the client gives up the request. At most 8 waits run at once.

## Apps

Android only. `packageName` is checked strictly before anything reaches the phone.

| Tool | Arguments | What it does |
|---|---|---|
| `list_packages` | `deviceId`, `scope` (`all`, `user`, `system`), `enabled`, `query`, `limit` (100, at most 500), `offset` | the apps of the main user: `package`, `versionName`, `versionCode`, `enabled`, `system`; `nextOffset` when there are more. Needs Android 8 or newer |
| `get_app_controls` | `deviceId`, `packageName` | version, permissions, app ops (background restrictions are `RUN_ANY_IN_BACKGROUND` and `RUN_IN_BACKGROUND`), standby bucket, battery and network restrictions |
| `force_stop_app` | `deviceId`, `packageName` | stops it |
| `clear_app_data` | `deviceId`, `packageName` | deletes the app's data. There is no undo |
| `uninstall_apk` | `deviceId`, `packageName`, `keepData` (false) | removes it for the main user |
| `set_app_controls` | `deviceId`, `packageName`, and exactly one of `permission` `{name, grant}`, `appOp` `{name, mode}`, `standbyBucket`, `batteryExempt`, `networkBlocked`, `state` (`suspend`, `unsuspend`, `disable`, `enable`, `restore`) | that one change |

The four that change an app are refused while a macro runs on the phone or one of its displays. They are written to the sign-in log (without the package name) and to the [event history](monitoring.md), as the same actions from the web pages are.

## Device information, runs, macros and the queue

| Tool | Arguments | Answers with, or does |
|---|---|---|
| `get_device_info` | `deviceId`, `refresh` | what **Device → Information** shows (`model` is the hardware; `spoofed`, `romModel`, `vendorModel` and `modelCheck` say when a custom ROM names another phone; `hardware` is what the kernel and drivers show): identity, screen, battery and power, temperature, memory, storage, uptime, network, connection and Shizuku, `lastSeen`, and `offline` or `stale` (read more than 10 minutes ago) |
| `list_macros` | none | each macro's `id`, `name`, `kind` (`flow` or `recorded`), `format` (the flow's schema, 2; 1 for a recorded one), `steps`, `resumeOnRestart` and `targetIds` |
| `get_macro` | `macroId` | the whole macro, always with `resumeOnRestart`. `adboard://macros/{id}` is the same |
| `start_macro` | `deviceId`, `macroId`, `dryRun` (true), `fromStepId`, `onlyStepId` | plays a macro, from a step, or one step alone |
| `get_runs` | `deviceId` | live and last runs: `vars` (saved values), `screenshots` (the newest 10: `path`, `tag`, `at`, `bytes`, `discordStatus`, `discordReason`) and the latest `events` |
| `pause_run`, `resume_run` | `deviceId` or `tabId` (one of them) | pauses or continues the run on a phone, or a macro on every phone it plays on |
| `delete_macro` | `macroId`, `stopActive`, `ifUpdatedAt` | deletes a saved macro. The library's earlier version goes to `backups/history/` and the macro's file to `backups/deleted/`. A playing macro is refused (`deviceBusy`) unless `stopActive` is true |
| `rollback_macro` | `macroId`, `revision` | puts one macro back as it was in a revision from `list_macro_revisions`, also a deleted one. The present version is kept, so it can be undone the same way |
| `list_schedules` | none | each schedule (once, every, cron, event): on or off, what it plays, when next, how it went last |
| `check_cron` | `expression`, `count` (3, at most 10) | the `next` times in milliseconds since 1970 and the clock's `utcOffsetMinutes`; a wrong expression is `invalidArgs` with the reason |
| `convert_macro_to_flow` | `macroId` of a recorded macro | the `flow` it would become and `warnings`. Nothing is saved: pass the flow to `save_macro`. Steps that cannot be converted (several fingers) answer `validationFailed` and are listed in `refused` |
| `list_macro_assignments` | none | which macro each phone plays when it is started without naming one, for the phones you may see |
| `set_macro_assignment` | `deviceId`, `macroId` (none clears it) | chooses it. Starts nothing |
| `list_macro_hooks` | none | the schedules that have a web address: `scheduleId`, `scheduleExists`, `enabled`, `macroId`. Never the key: ADBoard keeps only its hash, and does not note when an address was made |
| `manage_macro_queue` | `action` (`list`, `add`, `remove`, `reorder`, `clear`, `start`, `stop`), `macroId`, `position`, `itemId`, `itemIds` | the queue of **Macros**, at most 100 items. It plays through the same runner, so one run per phone holds |

## Leader and followers

The same sessions as [the web pages' following](macros.md), one per account.

| Tool | Arguments | Does |
|---|---|---|
| `get_follow_sessions` | none | every session and where each follower stands. A Global Admin sees all, others their own |
| `start_follow` | `leaderId`, `followerIds` (1 to 32), `timeoutSecs` (15, 3 to 120), `similarity` (0.8, 0.5 to 0.95) | starts following and replaces your earlier session |
| `stop_follow` | `sessionId` (your own when left out) | ends it |
| `resolve_follow_pause` | `deviceId` (the follower), `action` (`retry`, `send_anyway`, `skip`, `remove`), `sessionId`, `step` | decides for a paused follower. With `step`, nothing is done if it has moved on |

Input sent over MCP to the leader of your own session is repeated on the followers: `tap`, `long_press`, `swipe`, `type_text`, `press_key`, `tap_text`, `tap_element` and `gesture`, whose answers then carry `mirroredStep`. Without this a session started over MCP would repeat nothing. `open_app` is not repeated, as on the page.

## Files and recordings

| Tool | Arguments | Answers with, or does |
|---|---|---|
| `read_file` | `path` (inside Files), `encoding` (`utf8`, `base64`), `offset`, `maxBytes` | `content`, `offset`, `bytesRead`, `eof`, `totalBytes`, and `sha256` of the whole file. `utf8` refuses a file that is not text, and a range starts and ends at a whole character |
| `delete_file` | `path` | deletes one file, not a folder. There is no undo |
| `rename_file` | `path`, `newPath`, `overwrite` (false) | renames or moves a file. A taken name is refused (`conflict`) unless `overwrite` is true |
| `list_device_files` | `deviceId`, `path` (`/sdcard`), `limit` (200, at most 500), `offset` | the folder's `entries`: `name`, `kind`, `size`, `mtime`, `permissions`; `total` and `truncated` |
| `start_recording` | `deviceId`, `maxDurationSecs` (60, at most 600) | `recordingId`. The recording stops by itself at the limit and is saved |
| `stop_recording` | `recordingId` or `deviceId` | `path` (in `Recordings/<serial>/`), `durationMs`, `bytes`. Asking again answers the same |

- Paths stay inside the Files folder. `..`, absolute paths, links and names Windows reserves are refused. `read_file`, `delete_file` and `rename_file` are written to the sign-in log with the path, never with contents.
- Video bytes never pass through MCP. Fetch a recording with `read_file`, in ranges when it is large.
- **Android's own recorder stops after 180 seconds**, so a longer `maxDurationSecs` is cut to that. Only phones plugged into this computer can be recorded; a virtual display cannot.
- A `recordingId` belongs to the account that started it. `stop_recording` with `deviceId` also stops a recording started by a script or the web API, and then answers `startedElsewhere` with the path on the phone, where the video stays. At most 32 recordings are remembered, a finished one for an hour.

## The fleet

For a Global Admin. None of these answers holds a password, token or webhook address.

| Tool | Answers with |
|---|---|
| `list_hosts` | this computer and the [agents connected to it](deployment.md): status, version, phones, capabilities, last heard from, reconnects |
| `get_host_health` | uptime, memory, `adb` and `scrcpy`, phones, streams, H.265 conversions, pages connected, text reading, the queue and alert delivery counts |
| `get_auto_rules` | the [auto-remediation rules](monitoring.md) with their cooldowns and limits, and how often they ran or were held back |

An agent running an older ADBoard reports no version or capabilities.

## Shell

| Tool | Arguments | Answers with |
|---|---|---|
| `run_shell` | `deviceId`, `command` (one line, at most 2000 bytes) | `output` (what the line printed, at most 64 KiB) and `truncated` |

It runs as `adb shell` does, so it can do anything Android's shell user can, including what the other tools are limited from doing. Give Full Admin on a phone only to an account you trust with that. A command that exits with an error answers `unavailable` with the output in `error.output`. ADBoard stops waiting after 2 minutes (10 seconds for `input`, `getprop` and `wm` lines). It is refused while a macro runs on the phone, and 20 times in 10 seconds per phone. The sign-in log records that `run_shell` was used on the phone; neither the command nor its output is written to a log or the event history. Android only.

## Wallpaper

| Tool | Arguments | Answers with |
|---|---|---|
| `set_wallpaper` | `deviceId`, `file` (a PNG, JPEG or WebP picture inside Files, at most 30 MB), `screen` (`home`, `lock` or `both`, the default) | `screen` and the new `wallpaperId` |

No app is opened and nothing is tapped. ADBoard copies the picture and a helper to `/data/local/tmp`, runs the helper with `app_process` as the shell user (which holds `SET_WALLPAPER`), and removes both. The helper calls Android's `WallpaperManager`; its source is `crates/adboard-agent/assets/wallpaper/Wp.java`, built by `scripts/build-wallpaper-helper.sh`.

- **A picture of another shape than the screen is cropped to its middle.** A landscape picture loses its sides on a phone held upright: give it the screen's shape first, for example by adding bars above and below.
- The helper has run on Samsung phones with Android 15 and 16. It reaches into parts of Android that are not public, so another version or maker can break it; the answer then is `unavailable` with what the helper printed in `error.output`.
- Android only, and only phones plugged into this computer.

## Model specifications

| Tool | Arguments | Answers with |
|---|---|---|
| `find_model` | `query` (a model code, codename or words of the name), `limit` (10, at most 50) | `phones`: `brand`, `names`, `models`, `codename`, `soc`, `chip`, `ram` (MiB, smallest and largest), `screens` |

The data is the [Open Phone Database](https://github.com/mahiepit/open-phone-database), described in [reference.md](reference.md). Any account may look a model up.

## Finding out what happened

These only look, and their answers are bounded. Times are milliseconds since 1970.

| Tool | Arguments | Answers with |
|---|---|---|
| `get_events` | `category`, `severity` (the lowest wanted), `deviceId`, `runId`, `since`, `limit` (30, at most 100) | the [event history](monitoring.md), newest first, and the `total` that fits |
| `get_crashes` | `deviceId`, `packageName`, `since`, `limit` (10, at most 50) | app crashes ADBoard saw: when, how often, which app, and the first lines of the stack trace |
| `get_logcat` | `deviceId`, `packageName`, `level` (`V` to `F`), `lines` (200, at most 500) | the newest lines of the phone's log, oldest first |

- `get_events` also takes `device` for `deviceId` and `run` for `runId`. `category` can be several with commas: `device`, `macro`, `app`, `scrcpy`, `health`, `adb`, `system`, `notification`.
- A Standard User gets the events and crashes of the phones they may see, and is not told how many others there are. Events about ADBoard itself are for Global Admins only.
- What a command printed on a phone, and a crash's stack trace, come from the phone's shell and log. Without Full Admin on that phone they are left out and the entry says `detailHidden` or `traceHidden`. One entry's details are cut at 1,500 characters.
- A saved screenshot is a `macro.screenshot` event with `path`, `bytes`, `tag`, `model` and `discordStatus` in its `meta` ([fields](monitoring.md#screenshots-from-macros)). Without Control on the phone the path is left out here and in `get_runs`, with `pathHidden`.
- ADBoard only knows crashes that happened while it was running and the phone was connected.
- `get_logcat` reads the log once and ends; nothing keeps running on the phone. It looks through the newest 5,000 lines for the wanted level. For a phone on another ADBoard agent it is the agent's last 300 lines and what arrives within 4 seconds. Lines are cut at 500 characters, and values after `password=`, `token=` and the like are hidden, but a log can still hold private things its apps wrote. Six looks in 10 seconds per phone. iPhones have no logcat.

## Installing and saving

- `install_apk` `{deviceId, file}` installs an APK that is already in the **APKs** folder of ADBoard's Files (`file` is `APKs/<name>.apk`), as an update when the app is there. No other folder, path on this computer or web address is accepted. It is refused with `deviceBusy` while a macro runs on the phone, and is written to the event history and the sign-in log.
- `save_macro` `{macroId?, name?, flow, targetIds?, ifUpdatedAt?, resumeOnRestart?}` saves a flow. Without `macroId` it makes a new macro (which needs a `name`); with it, the flow of that macro is replaced and everything not given stays. Recorded touch macros cannot be changed this way.
  - The flow is checked first, as `validate_flow` does. With errors nothing is written, and the answer (`validationFailed`) has them in `issues`, each with its `stepId`, `field` and `message`.
  - The library's earlier version is kept in `backups/history/` before anything is written; if that fails, nothing is saved. `previousRevision` in the answer names it, `list_macro_revisions` lists them, and **Versions** in Macros puts one back.
  - `ifUpdatedAt` is the macro's `updatedAt` from `get_macro`. If somebody changed the macro since, the answer is `conflict` and nothing is written. Without it the flow is replaced whatever is there.
  - Pictures a flow looks for are not sent to the client: `get_macro` shows each as `kept:…`. Send that back and the picture stays.
  - `resumeOnRestart` is **Resume after a restart**; left out it stays as it is. `resumeAfterRestart` is taken for it too.
  - A flow can keep screenshots with the action `{"type":"screenshot"}` ([fields](macros.md#screenshots)). The `screenshot` tool only shows a picture and saves none: to keep one, play such a step and read the file with `read_file`.
  - Saving starts nothing. Try the macro with `start_macro`, which is a dry run by default.

## Behaviour

- Positions are 0 to 1 across the screen. Pass the `screenWidth` and `screenHeight` that `screenshot` returned as `screen` if a phone is turned and has no live stream.
- `start_macro` is a **dry run** unless `dryRun` is `false`. It sends nothing to the phone, writes no screenshot and sends nothing to Discord. Only flow macros have a dry run; an older recorded macro needs `dryRun: false`.
- One macro run per phone, the same lock the web UI uses. While a run holds a phone, direct input is refused (`deviceBusy`). `stop_run` stops at once.
- `read_screen` reports a confidence per line when the chosen [text engine](macros.md#text-engines) gives one (PaddleOCR does); with the built-in one it is `null`.
- `push_file` sends a file that is already in ADBoard's Files folder; `pull_file` saves into its `Downloads`. File contents never pass through MCP, paths cannot leave the folder, and nothing on this computer is overwritten.
- A failed tool answers with a code: `invalidArgs`, `validationFailed`, `forbidden`, `notFound`, `deviceOffline`, `staleFrame`, `deviceBusy`, `conflict`, `unavailable`, `rateLimited`, `timeout`, `cancelled` or `internal`.
- Every call is logged in `adboard.log` (account, address, tool, phone, dry or live, outcome, time taken). Calls that act are also in the sign-in log, as is `read_file`. Arguments are not logged.
- Calls are limited per account over 10 seconds, for example 50 inputs or 6 waits per phone, 10 macro starts, 60 `read_file`. Past the limit the answer is `rateLimited`.

## What each tool says about itself

Every tool carries the four MCP annotations (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) and an `outputSchema`. A successful answer is in `structuredContent` and, as the same JSON, in a text block. A failure has `isError` and `structuredContent.error` with a `code` and `message`. These are hints for the client, for example when to ask before a call. ADBoard checks permissions itself, whatever a client does with them.

- **Only looks:** the `list_`, `get_`, `read_`, `find_`, `locate_`, `match_`, `dump_` and `wait_` tools, `screenshot`, `validate_flow`, `check_cron` and `convert_macro_to_flow`.
- **Can destroy:** the input tools and `open_app` (a tap can confirm anything), `run_shell`, `set_wallpaper`, `force_stop_app`, `clear_app_data`, `uninstall_apk`, `set_app_controls`, `install_apk`, `push_file`, `delete_file`, `rename_file`, `delete_macro`, `save_macro`, `rollback_macro`, `set_macro_assignment`, `start_macro`, `manage_macro_queue`, `resolve_follow_pause`.
- **Reaches outside ADBoard** (`openWorldHint`): input and `open_app`, since the app on the phone can do anything, and `start_macro`, the queue and following.

## Prompts

Ready-made instructions a client can offer (in Claude Code, as slash commands). Each step that needs a tool the account may not use is left out, and the prompt says which.

| Prompt | Arguments | Walks through |
|---|---|---|
| `triage_crash` | `deviceId`, `package` | device information, crashes, log, events, app controls, then what to check next |
| `check_offline_phones` | `hostId` | the phone list, hosts, health, events and each phone's last network details |
| `build_flow_macro` | `deviceId`, `goal` | looking at the screen, choosing steps, screenshots worth keeping, `validate_flow`, `save_macro`, a dry run, and reading the screenshots of a live run |
| `verify_apk` | `deviceId`, `apkPath` | compatibility, `install_apk`, opening the app, crashes and the screen |

## Resources

| URI | Is | Needs |
|---|---|---|
| `adboard://devices`, `adboard://macros`, `adboard://runs`, `adboard://health` | the lists, filtered for the account | as the matching tools |
| `adboard://devices/{id}/info` | `get_device_info` of one phone | View on the phone |
| `adboard://devices/{id}/events` | the newest events of one phone | View on the phone |
| `adboard://macros/{id}` | one macro | as `get_macro` |

A virtual display's id has a `#`, which a URI takes as `%23`.

## Change notifications

With protocol `2026-07-28`, `subscriptions/listen` keeps one request open and sends `notifications/resources/updated` when something it names changes. Read the resource to see what.

| Subscribed URI | Sent when |
|---|---|
| `adboard://devices` | a phone connects, disconnects, comes back or has been offline for long |
| `adboard://runs` | a macro run finishes or fails |
| `adboard://devices/{id}/info` | that phone connects or disconnects |
| `adboard://devices/{id}/events` | one of those, an app crash, a finished run or a saved screenshot on that phone |

At most 16 streams, 4 per account, and 64 URIs each. A client that does not take a message within 5 seconds is dropped. The account is checked again as the stream runs, so nothing is told about a phone it may not see, and the stream ends when the account is disabled or the MCP settings change. Nothing is replayed after a reconnect.

## Long calls as tasks

A client that declares the tasks extension (`io.modelcontextprotocol/tasks`) gets a task in place of an answer for `wait_for_text`, `wait_until_gone`, `wait_for_element`, `install_apk` and `start_recording`: it asks with `tasks/get` and stops it with `tasks/cancel`. A recording task ends when the recording does, and cancelling it stops the recording. A task belongs to the account that made it and is checked against that account's access on every call. At most 8 of an account's run at once. One still running 20 minutes after it was made fails; a finished one can be read for 20 minutes.

Other clients get the answer to the call itself, as before. There is no `async` argument.

## Protocol notes

ADBoard uses `rmcp` 3.17.0, which serves both `subscriptions/listen` and the tasks extension itself; nothing is written by hand on the wire. Clients on older protocol versions keep working, without these two. The older `resources/subscribe` is not served. No header of a request is filled from a tool argument (`x-mcp-header`), and nothing a client puts in `_meta` affects who it is or what it may do.

## Network

By default only programs on the same computer are accepted. **Allow other computers** (or `ADBOARD_MCP_REMOTE=1`) accepts others, including through a reverse proxy: use HTTPS, or the token travels in the clear. Under a proxy with a base path, the address is `<base>/mcp`. The host name in the request must be an IP address, `localhost`, a name in `ADBOARD_ALLOWED_HOSTS` or the public address set for the proxy. Requests with an `Origin` header (from web pages) are always refused.

## Check it

1. `list_devices`, then `screenshot` and `read_screen` on one phone.
2. `start_macro` without `dryRun`; follow it with `get_runs`; confirm the phone did not move.
3. `get_events` with `severity` `warning`; with Full Admin on a phone, `get_logcat` with `lines` 20.
4. Switch **Allow control** on, and `press_key` `HOME` on one phone.
5. On a real Android phone: `dump_ui_hierarchy`, then `tap_element` on something harmless; `start_recording` for 10 seconds and play the file.
