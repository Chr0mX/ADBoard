# Events, notifications and automatic actions

ADBoard records what happens to your phones, macro runs and ADBoard itself, and keeps that history across restarts. It can send the events you choose to Discord, ntfy, Telegram, a webhook of yours or a browser, watch each phone's battery and storage, and do something by itself when a problem comes up.

- [Events tab](#events-tab)
- [Phone health](#phone-health)
- [Notifications](#notifications)
- [Automatic actions](#automatic-actions)
- [Other ADBoard computers](#other-adboard-computers)
- [API](#api)
- [Limits](#limits)

## Events tab

**Events** in the desk header lists the history, newest first.

- **Last 24 hours:** warnings and errors, macro runs (done / failed / stopped and the success rate), phone connection changes, and whether notifications are being delivered. Click a count to filter on it; click a phone under *Phones with problems* to see only its events.
- **Filters:** search (every word must appear in the summary, details, phone, macro name or run id), severity (*Warnings and errors*, *Errors only*…), category, phone, time (last hour to 30 days, any time, or dates), and the computer it happened on once another ADBoard computer has sent events.
- **Details:** click an event for its reason, the macro, run id, step, cycles, touches and duration. **Only this phone**, **Whole run** (every event of that macro run), **Open phone** and **Open macro** jump to what it is about.
- **Macro runs:** for each macro over the last 24 hours, 7 or 30 days: runs, done / failed / stopped, success rate (bar), average length of finished runs, the last run, the steps that fail most (with the latest reason) and the phones they fail on. Click a macro's name to list its events, or **Open macro** to edit it. Figures come from the run events in the history, so they reach back as far as the history is kept.
- **Older events** loads the next 50. New events appear on their own while the tab is open.
- A number on the **Events** tab counts new warnings and errors since you last opened it.

Identical events close together (same kind, phone and text within 5 minutes) are shown once with ×N, so a phone that keeps dropping or a failing ADB poll can't flood the list. Each saved screenshot has its own entry.

### What is recorded

| Category | Events |
|---|---|
| Phones | phone tweaks and Shizuku starts, connected, went offline / disconnected, back online (with how long it was away), offline for longer than the alert time (when set), waiting for USB debugging approval, restart / power off / screen size results, screenshot and recording failures |
| Macros | started, finished, stopped, failed — with the run id, macro, phone, failing step and reason (for text steps: what was not found), cycles, touches and duration. Testing a single step is not recorded, but a screenshot it saves is. **Screenshot saved** (`macro.screenshot`) shows the picture and what became of it on Discord |
| Apps & installs | APK installed / failed per phone, uninstall, clear data, app launch and force-stop failures, **app crashed** (Java or native, read from each phone's crash buffer, with the first lines of the report), changes made in Apps → Controls (app ops, permissions, bucket, battery, network, state, intents) |
| Live screen | the scrcpy stream stopped (with its reason) and recovered |
| Phone health | battery hot, battery low, storage nearly full, live screen stalled or crawling, and each of them fine again ([Phone health](#phone-health)) |
| ADB | `adb devices` failures and other ADB notices |
| ADBoard | started (phones online), stopped, **did not shut down cleanly last time** (crash, closed window, power loss), internal errors, history problems, another ADBoard computer not answering, lost and back, what an automatic action did |
| Notifications | settings changed, a browser added or removed, a channel's delivery failing and recovered |

Routine successes (a screenshot, an app launch, a shell command) are not recorded; their failures are.

### Keeping history

History is saved in `logs\events.jsonl` in the data folder (one JSON object per line) and survives restarts. **Keep history** (bottom of the Events tab) sets how much is kept: up to 10 000 events and 30 days by default (100–200 000 events; 0 days = no age limit). The file is rewritten when it grows past the limit, so it never grows without bound. **Clear older than 7 days** and **Clear all** (type `clear` to confirm) delete history; settings and notifications are not affected.

If the file is damaged, the readable events are kept, the original is copied to `backups\corrupt\`, and an event says how many lines were skipped. If it can't be read at all, ADBoard keeps working with an in-memory history and records a warning.

## Phone health

**Settings → Phone health** sets when a value becomes an event. Each limit can be turned off.

| Limit | Default | Event |
|---|---|---|
| Battery temperature | 42 °C or more | `health.battery_hot`, then `health.battery_cooled` |
| Battery level, while not charging | 15% or less | `health.battery_low`, then `health.battery_ok` |
| Free storage | 10% or less, or under 2 GB | `health.storage_low`, then `health.storage_ok` |
| Live screen stands still | 20 s without a new picture after a touch, while somebody watches | `health.stream_stalled`, then `health.stream_ok` |
| Live screen crawls | under 3 pictures a second on a stream that was fluent | `health.fps_low`, then `health.fps_ok` |

There is one event when a limit is passed and one when things are fine again, not one per reading. A value has to be past the limit twice in a row, "fine again" lies a little on the other side of the limit, and the same alarm for the same phone is raised at most every 30 minutes, so a value that wavers around the limit stays quiet. An Android phone that shows a still picture sends no new pictures and that is normal: this is why a stall is only reported after a touch.

Battery values are read about every 15 seconds and storage every 5 minutes. The limits are in `config\monitoring.json` (`health`).

## Notifications

**Settings → Notifications**. Set up one or more channels under **Where to send**. The rules below them (what to send, cooldown, quiet hours) are the same for every channel, and each channel has its own queue, so one that is down does not hold up the others.

| Channel | You need |
|---|---|
| Discord | a channel's webhook URL ([steps](#discord)) |
| ntfy | a server (`https://ntfy.sh` or your own) and a topic; an access token when the topic is protected. On a public server whoever knows the topic can read it, so choose a name nobody can guess |
| Telegram | a bot token from @BotFather and the chat's ID. Write to the bot once first (or add it to the group), or Telegram does not let it write to you |
| Webhook | an address that takes a JSON `POST`; a signing secret and extra headers if you like ([format](#webhook-format)) |
| Browsers and phones | [a browser that agrees](#notifications-in-a-browser) |

**Send test** sends one message now. With something typed in the fields it is **Test before saving** and uses what you typed.

### What is sent

Choose a level for each category: *Off*, *Everything*, *Warnings and errors*, *Errors only* or *Critical only*. The defaults send only what needs attention: phones going offline or waiting for approval, failed macros, failed installs, phone health, ADB failures and ADBoard crashes. Set **Macros** to *Everything* to also get finished and stopped runs.

| Setting | Meaning |
|---|---|
| Message detail | **Full**: reason, run id, duration, host. **Brief**: title, phone and severity |
| Cooldown | The same kind of event for the same phone is sent at most once per cooldown (default 2 min). The next message says how many were held back |
| Phone offline alerts | **Every drop** (default) sends each disconnect, as the Phones level allows. **Offline for N min** (2–60) sends a phone only once it has stayed offline (or waiting for USB approval) that long ("S24 has been offline for 10 min") and sends "back online" when it returns. Short drops are still recorded in Events but not sent |
| Quiet hours | Between two times of day only what you choose is still sent (*Critical only* by default, or nothing). The times are the ADBoard computer's; an end before the start is the next morning. What is held back is not sent later, it is in Events |
| Play a sound for new problems | A short sound in this browser for new warnings and errors while an ADBoard page is open, also in the background. Off by default, remembered per browser, separate for `/` and `/m/`, and silent when quiet hours hold the event back. Browsers play sound only after you clicked something on the page |

### Discord

1. In Discord, open the channel's settings → **Integrations** → **Webhooks** → **New Webhook**, then **Copy Webhook URL**.
2. Paste it in **Webhook URL** and press **Save**. **Send to Discord** pauses it without removing the webhook.

Each message is an embed coloured by severity, with the phone (and model), macro, severity and time; the footer names the ADBoard host and event kind. Events arriving within about 1.5 s go in one message (up to 10 embeds). Mentions are turned off, so text such as `@everyone` in a macro name never pings anyone.

### Screenshots from macros

A flow's [Save a screenshot](macros.md#screenshots) step can send its picture to the same webhook. The message shows the picture with the macro, step, phone and real model, file, run, time and the caption. Mentions are off here too.

These messages are asked for one by one, so they are not batched, and neither the cooldown above nor the level chosen for **Macros** applies to them. What holds them back:

- the step's own **At most one every**;
- at most 6 pictures a minute of one phone and 20 in all, whatever the macro says;
- quiet hours, unless the step has **Send during quiet hours**.

The step does not wait for Discord. `discordStatus` in the event says what happened; it is missing when the step does not send:

| `discordStatus` | Meaning |
|---|---|
| `queued` | on its way. If ADBoard is stopped before the answer, it stays like this |
| `sent`, `failed` | Discord has it, or refused it or could not be reached after 4 tries; `discordReason` says why, and the event becomes a warning |
| `skipped` | Discord is not set up or turned off, or the run was stopped |
| `quiet_hours`, `rate_limited` | held back, and not sent later |
| `remote_agent_unsupported` | this ADBoard is in Agent mode without a Discord of its own ([below](#other-adboard-computers)) |

A picture over 7.5 MiB is sent as a smaller PNG; the file in Files stays as it is. A picture may take 30 s per try, other messages 10 s.

The event also has `path` (inside Files), `bytes`, `tag`, `model`, `macro`, `macroId`, `step`, `stepId` and `shotId`. A screenshot that could not be saved is a warning with the reason, and is sent like other macro warnings.

### Webhook format

```json
{ "source": "ADBoard", "host": "PC", "sentAt": "2026-09-21T14:13:22Z",
  "events": [ { "id": 812, "time": "2026-09-21T14:13:20Z", "at": 1790000000000, "category": "macro", "kind": "macro.failed", "severity": "error",
                "summary": "Farm failed on S24", "deviceId": "s24", "deviceName": "S24", "host": "PC", "detail": "Step 3: …", "runId": "…", "meta": {} } ] }
```

`detail`, `runId` and `meta` are there with **Full** message detail only. With a signing secret every request has two more headers: `X-ADBoard-Timestamp` (seconds) and `X-ADBoard-Signature: sha256=<hex>`, the HMAC-SHA256 of `<timestamp>.<body>` with your secret. Compute it on your side, compare, and refuse an old time stamp. Plain `http://` is only accepted for this computer and private networks.

### Notifications in a browser

Open **Browsers and phones** and press **Turn on in this browser**; the browser then asks for permission. After that this browser gets notifications also when no ADBoard page is open. Tapping one opens Events, in the desktop page or in the phone app, whichever was turned on. Each browser is turned on by itself and can be removed from the list anywhere.

- Browsers allow this only on `https://` and on the ADBoard computer itself (`http://localhost`). Over plain LAN `http://` the page says so.
- On an iPhone or iPad, add ADBoard to the Home Screen first and open it from there (iOS 16.4 or newer).
- The message goes through the browser maker's push service (Google, Mozilla, Apple or Microsoft). It is encrypted for that browser, so the service cannot read it.
- Events are for Global Admins, so a browser belongs to the account that turned it on and stops getting messages when that account is no longer an active Global Admin.

### Delivery

Each channel's row shows whether it works, when it last delivered, how many were sent, failed or dropped, and the last error.

- Messages are sent by ADBoard (the agent), not the browser, from a background queue. Sending never holds up device operations, macro runs or the history.
- Each request times out after 10 s. Rate limits (HTTP 429) are waited out as the service asks; server errors and network failures are retried with 2, 4, 8 s waits. After 4 tries the message is dropped and counted as failed. A deleted (404) or refused address (401/403) is not retried.
- A failing channel is noted in the history at most every 10 minutes, and once more when it works again.
- If more than 256 events wait for one channel at once (it is down for a long time during a flood), new ones are dropped and counted.
- When `HTTPS_PROXY` is set, `https://` messages go through that proxy, except to the hosts in `NO_PROXY`. Only `http://` proxies are supported. Certificates are always checked.
- On a multi-host setup, set channels up on the controller only: it gets the other computers' events and sends them too. An agent with channels of its own would send them a second time.

### Secrets

- Addresses, topics and tokens are kept in `config\monitoring.json`, and the browsers' addresses with the key pair ADBoard signs with in `config\push.json` (both readable by your user only on Linux), not in the settings shared with browsers. The API and the page only say whether a value is set and show at most its last characters, or the host name of a webhook.
- For Discord only `https://discord.com` (and `discordapp.com`, `ptb.`, `canary.`) webhook URLs are accepted. Changing the server of a webhook or of ntfy forgets the secrets that were meant for the old one. Error messages never repeat an address.
- Every event is cleaned before it is stored or sent: webhook URLs and `token=`, `password=`, `secret=` style values are replaced with `[hidden]`.

## Automatic actions

**Settings → Automatic actions** (Global Admin). A rule says: when this happens to a phone, do that. Everything is off until you turn the switch at the top on, and each rule has its own switch.

| When | Do |
|---|---|
| an app crashes (any, or one you name), a macro fails, the live screen stops, stands still or crawls, the battery is hot or low, storage is nearly full, a phone connects or is back online | close and open an app, start the live screen again, reconnect ADB, play a [Shell Automation](guide/shell-automation.md) script |
| a macro fails | also: stop that macro on every phone and turn its schedules off |
| a phone disconnects or stays offline | reconnect ADB |

A rule applies to every phone or only to the phones and groups you tick; a phone added to a group later counts too.

Rules cannot run in circles:

- **Pause between two runs** on the same phone: at least 1 minute (5 by default), counted from the end of the last run.
- **Most runs an hour** on the same phone: 1 to 20 (5 by default). When the limit stops a rule, Events says so. Restarting ADBoard does not reset the count.
- A rule never runs twice at once for a phone, and what rules do themselves starts no rule. A script stops after 30 minutes, and at its next step when you change or turn off the rules.

Each run is an event (`rule.ran`, `rule.failed`), each stop by the hourly limit too (`rule.capped`), with the phone and what started it. A script played by a rule runs on the ADBoard computer, so no page has to be open; it uses the same variables and per-phone positions as in Shell Automation. Rules are in `config\rules.json`. An ADBoard in Agent mode runs none: its controller gets the events and has its own.

## Other ADBoard computers

When another ADBoard joins as an agent ([Hosts](guide/hosts.md)), its events come to the controller's Events with that computer's name: macros, app crashes, ADB, phone health and ADBoard itself. Phones coming and going, live screens and commands are not sent, because the controller sees or does those itself. After a break the agent sends what it missed, at most the newest 500 events; nothing arrives twice. Events older than 10 minutes when they arrive are kept but not sent as notifications, and older than 2 minutes start no automatic action.

A macro the controller plays on another computer's phone saves its screenshots on the controller and sends them from there. Only a macro that runs on an agent itself keeps them on that agent: the controller gets the event without the picture, and Discord gets it only when that agent has its own webhook. Passing pictures on would need a new kind of message between ADBoards and is not done.

An agent on an older ADBoard keeps its events to itself, as before; the Hosts tab says so.

The controller also records when an agent stops answering (`system.host_silent`), loses its connection (`system.host_lost`) and is back (`system.host_back`). **Hosts** shows when it was last heard from, for how long it has been connected or gone, and how often it reconnected or went silent since the controller started.

## API

All of these are for Global Admins.

| Route | Does |
|---|---|
| `GET /api/events` | History, newest first. Query: `q`, `severity` (lowest shown), `category` (comma list), `device`, `run`, `host` (another computer's id, or `local`), `since`, `until` (ms), `before` (paging cursor), `limit` (≤ 200). Returns `events`, `total`, `hasMore`, `nextBefore` |
| `GET /api/events/summary?since=` | Counts by severity and category, macro results, phones with problems, recent problems |
| `GET /api/events/macros?since=` | Per macro: runs, done / failed / stopped, success rate, average duration, last run, most failing steps, phones with failures (default: 7 days) |
| `POST /api/events/clear` `{before?}` | Delete all history, or events older than `before` (ms) |
| `GET /api/notifications` | Settings, `channels` and delivery status. Values are never returned: `webhookSet`, `urlSet`, `topicSet`, `tokenSet`, `botTokenSet`, `chatIdSet` and `secretSet` say whether one is there |
| `PUT /api/notifications` | Change some of: `enabled` and `webhookUrl` (Discord), `channels` (`webhook {enabled, url, secret, headers: [{name, value?}]}`, `ntfy {enabled, server, topic, token}`, `telegram {enabled, botToken, chatId}`, `browsers {enabled}`), `categories`, `detail`, `cooldownSecs`, `offlineAlertMins` (0–1440, 0 = every drop), `quietHours {enabled, start, end, allow}`, `health`, `history`. `""` removes a value; a header without `value` keeps the saved one |
| `POST /api/notifications/test` `{channel?, webhookUrl?, channels?}` | Send a test message on one channel (Discord when missing), with the given values before they are saved |
| `GET /api/notifications/push` | The key to subscribe with and the browsers that did |
| `POST /api/notifications/push` `{endpoint, keys, label, app}` | Add this browser |
| `DELETE /api/notifications/push/{id}` | Remove one |
| `GET /api/rules` | The automatic actions, what each did last, and the triggers and scripts to choose from |
| `PUT /api/rules` `{enabled?, rules?}` | Turn them on or off, or replace the list. A rule without `cooldownSecs` (60–86400) and `maxPerHour` (1–20) is refused |

## Adding another destination

`crates/adboard-agent/src/notify/mod.rs` keeps the rules (category levels, quiet hours, cooldown) and a queue per channel apart from the senders in `discord.rs`, `channels.rs` and `push.rs`. Another service is one more `Channel` with its own sender; events and their recording don't change.

## Limits

- A proxy that re-signs HTTPS with a certificate ADBoard does not know makes delivery fail with "invalid peer certificate". ADBoard has no switch to turn that check off.
- App crashes, storage, a low battery and the live-screen checks need ADB, so iPhones do not have these events.
- Clean-stop detection covers Ctrl+C, closing the console window on Windows and SIGTERM on Linux. Ending the process from Task Manager or `kill -9` counts as not shut down cleanly.
