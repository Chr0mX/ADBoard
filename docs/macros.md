# Touch macros

**Macros** (desk header → Macros) replays taps, holds, swipes and multi-touch gestures on one or many phones. It reads Auto Clicker exports.

Don't confuse it with **Shell Automation** (desk header → Shell Automation), the older panel for app, file and shell-command jobs (launch or stop apps, install APKs, move files, run `adb shell` commands). Macros are finger touches played by ADBoard with exact timing on the agent; Shell Automation jobs run from the browser.

## Virtual tabs

Each tab is a separate macro with its own data:

- reference screen
- scaling
- stop condition
- random offset
- steps
- target phones
- notes

Each tab is kept on ADBoard as its own file, `<Name>.json` in the `macros` folder of the data folder (`%LOCALAPPDATA%\ADBoard`; see [storage.md](storage.md)) and shared by every browser that opens this ADBoard. Each browser keeps a copy in `localStorage["adboard-macros"]` (up to 50 tabs) and uses it when ADBoard can't be reached. See [Sharing and versions](#sharing-and-versions).

- **New / Rename / Duplicate / Delete / ◀ ▶** manage tabs. Double-click a tab to rename it. A duplicate gets fresh ids, so editing it never touches the original.
- Switching tabs keeps each tab's selected step and preview screen.
- Several tabs can run at once, and different phones can run different tabs. A phone runs one macro at a time: a tab that targets a busy phone marks it **busy** and skips it, so two macros never fight over one screen.

## Steps

A step is 1–10 fingers played together, then a wait.

| Field | Meaning |
|---|---|
| X / Y | Where the finger goes down, in reference-screen pixels |
| Swipe → To X / To Y | Where it lifts; the finger moves in a straight line |
| Press / swipe time | How long the finger stays down (10 ms – 60 s) |
| Starts after | Multi-touch only: delay for this finger from the step start, so fingers can overlap |
| Then wait | Pause after the step, before the next one |

**Add** has quick presets: Tap, Hold, Swipe, 2-finger tap, Pinch, **Open app**, and the text steps below. **Add finger** turns any step into multi-touch. ▶ on a step plays just that step once on the tab's phones.

## Open app steps

**Open app** starts an app on the phone, so a macro can begin from a known place instead of assuming the app is already open.

| Field | Meaning |
|---|---|
| Saved app | Pick one of the apps saved in **Apps**; its package, activity and `am start` arguments are filled in |
| Package | e.g. `com.example.game` (letters, digits, dots and `_`) |
| Activity | Optional: `.MainActivity` or `pkg/.Activity`, optionally followed by `am start` arguments. Empty opens the app's launcher screen |
| Restart the app | Force-stop it first, so it opens from its start screen rather than where it was left |
| Then wait | Time for the app to open before the next step (3 s by default). A **Wait for text** step after it is more reliable than a long fixed wait |

The agent opens the app through the same command as **Apps → Launch** (`monkey`, or `am start` with an activity). A phone where it fails (app not installed, bad activity) drops out of the run like a failed touch; on a one-phone run the run fails with the reason. The mock fleet pretends to open apps.

## Text steps (OCR)

A text step reads the phone's screen instead of touching a fixed point, so a macro can react to what the app shows: wait for a login screen, tap **Sign in** wherever it is, branch when **Wrong password** shows up.

| Do | Succeeds when | Default if it doesn't |
|---|---|---|
| **Tap text** | the text is found; it is tapped at its center (plus **Offset X / Y**) | fail the run after 10 s |
| **Wait for text** | the text shows | fail the run after 30 s |
| **Wait until gone** | the text is not on screen (loading spinners, "Please wait") | fail the run after 30 s |
| **If text is shown** | the text is on screen (looks once) | next step |
| **Read text** | the text is found, or anything is in the area when **Text** is empty; it is stored in **Store in** | next step |

Each step has:

| Field | Meaning |
|---|---|
| Text | One per line; any of them matches. `{name}` puts in a value a Read step stored |
| Match | **Contains** (anywhere in a line), **Exact words** (whole words: "OK" matches "Cancel OK", not "Bookmark") or **Regex**. A Read step with a regex stores its first group, e.g. `Coins: (\d+)` → `1250` |
| Match case | Off by default |
| Keep looking for / Wait up to | How long to keep reading the screen; 0 looks once. Up to 10 min |
| Look every | Time between reads (250 ms – 60 s) |
| Look only in an area | X, Y, width, height in reference pixels, scaled to each phone like touches. Text outside is ignored, and a smaller area reads faster |
| When found / If not found … | **Next step**, **Go to step N**, **End the run (done)** or **Fail the run**. The labels follow the action (After tapping, If still shown…) |
| Then wait | Pause after the step, as for touches |

**Go to step** is how a macro branches and loops: a check that jumps back to an earlier step repeats until the screen changes. A jump to a step that was turned off or deleted fails the run with that reason. Jumps don't count as cycles; the tab's **Repeat** setting still ends the run.

**Read screen** in the step editor reads the previewed phone (or the first ticked online phone) now. The Preview draws a box round every line it read, green for lines the step's text matches, and lists the lines; tap one to look for it. The step's area is drawn dashed. While a run waits on a text step, the run status shows the step, the number of reads, what it saw and how long a read took, plus the values Read steps stored. While a run is on a text step that found its text, the text is outlined in green on the live preview.

### How it reads

- The agent takes a screenshot over ADB (`screencap`, as the Screenshot tool does), crops it to the area and recognizes the text on the ADBoard computer with the text engine chosen in **Settings → Text reading** ([below](#text-engines)): offline, CPU only, no extra program to install. A full 1080×2400 screen takes the built-in engine about half a second on a 4-core PC; an area is faster.
- Boxes are 0–1 of the screen in its current rotation, the same space touches use, so a found text is tapped in the right place on any resolution, density or orientation.
- The built-in engine recognizes one screen at a time (it already uses every core) and phones queue for it. PaddleOCR reads one screen per 4 cores at the same time, up to 4. A screen that has not changed since that phone's last read reuses that read's text instead of recognizing it again.
- **Stop** ends a wait at once, even in the middle of a read. **Pause** holds a wait too, and paused time does not count against its timeout or the tab's time limit.
- The connection check runs before every read. An unplugged phone ends its own run with "Phone disconnected". Up to 3 failed screenshots in a row are retried; then the step fails with the reason.
- Several phones running the same tab each read their own screen and branch on their own: runs are per phone.
- Phones on another host are read by that host (its ADB, its models, and the engine chosen there).

### Text engines

| | ocrs (built in) | PaddleOCR (optional) |
|---|---|---|
| Reads | Latin letters, digits, common punctuation | also Chinese, Japanese, accented Latin letters and many stylized fonts |
| Says how sure it is | no | yes, for every line: a flow's **Lowest confidence** and the MCP server's `confidence` work |
| Models | 12 MB, `make fetch-deps` | 31 MB, `make fetch-paddle-ocr` (Windows: `scripts\fetch-deps.ps1 -PaddleOcr`) |

Both run inside ADBoard on the same runtime ([rten](https://github.com/robertknight/rten)): PaddleOCR needs its model files, not Python or PaddlePaddle. **Settings → Text reading** shows which engines have their models and switches between them at once, without a restart. A Global Admin's choice is saved in `config/ocr.json`; `ADBOARD_OCR_ENGINE=ocrs` or `paddle` fixes it, and the page then only shows it. Every ADBoard computer has its own choice, for its own phones.

PaddleOCR often leaves out the space between two words of a button ("PLAYNOW"). **Fuzzy** in a flow forgives that; with **Contains** look for one of the words. For Korean, Cyrillic, Arabic or Thai exchange its recognition model, as `tools/ocr-paddle/README.md` says. Neither engine reads text that is turned.

### Setup

The two model files of the built-in engine (12 MB) are not part of the source or the build. `make fetch-deps` (Windows: `scripts\fetch-deps.ps1`) downloads them, checks their checksums and puts them in `tools/ocr/` (Linux) and `dist/windows/vendor/ocr/` (Windows pack). To keep them elsewhere, set `ADBOARD_OCR_MODELS` to their folder. Without them, text steps fail with a note that says how to install them, and the step editor shows the same note. Touch steps never need them.

Very small text and some game fonts may not be read by either engine; try **Read screen** first, and prefer **Contains** with a short, distinctive part of the text. For a button without text, use a flow step that looks for a [picture](#text-picture-or-app-element).

The mock fleet (`ADBOARD_FORCE_MOCK=1`) has no screens: every mock phone "shows" the same sample lines (Settings, Wi-Fi Connected, Sign in, Continue, Cancel OK…), so text steps can be tried without phones.

### Adding another engine

`crates/adboard-agent/src/ocr/mod.rs` has a small `TextEngine` trait (`recognize(image) → lines with boxes`, and how many recognitions may run at once). The capture, cropping, caching and matching around it, and the macro runner, don't depend on the engine, so another engine only needs a new implementation of that trait (`ocr/paddle.rs` is one) and an entry in `EngineId`. Lines carry an optional confidence for engines that report one.

## Flow macros (v2)

**New flow** (beside **New macro**) makes a macro that is a small state machine over what the screen shows: wait for a text, a picture or an element of the app and tap it, check that it worked, branch on a popup, retry, give up. A flow uses positions from 0 to 1, so it works on other screen sizes without a reference screen. **Make a flow copy** (the macro's **…** menu) converts an existing macro into a new flow; the original is left as it is. **Read text** steps become steps that [save a value](#saved-values), with the same name. Multi-touch steps cannot be converted: they are listed and nothing is copied.

### Steps

| Kind | Does |
|---|---|
| **Wait for something, then act** | looks until it shows, then taps or long-presses it (with an offset), saves its text, or does another action |
| **Check the screen** | passes when something is shown, or is gone. Put it after an important tap to confirm it worked |
| **Act without reading** | tap a spot, swipe, type text, press a key, open an app, wait, save a screenshot |
| **Branch** | up to 10 rules tried in order on each look; the first one found decides where to go |

Actions are: tap or long press what was found, save its text, tap, swipe, type text (up to 300 bytes, no line breaks), press a key (from a fixed list; `POWER` is left out, use `SLEEP` / `WAKEUP`), open an app, wait, [save a screenshot](#screenshots), nothing. A branch has rules only: let a rule go to the step that acts. Text is typed over the scrcpy control socket, never through a shell.

### Text, picture or app element

**Find it by** chooses how a step (or one rule of a branch) finds its target:

| | Looks for | Good for |
|---|---|---|
| **Text** | text read from the picture of the screen | anything with words on it |
| **Picture** | a small picture cut from a phone's screen | icons, health bars, buttons without text |
| **App element** | what the Android app itself says is on the screen: an element's id, text or description | ordinary apps; exact and independent of fonts and language when it has an id |

- **Text**: Match is Contains, Exact words, Regex or **Fuzzy** (edit distance that also forgives `0`/`O` and `1`/`l`/`I`; the **lowest similarity** defaults to 85 %). **Lowest confidence** needs a [text engine](#text-engines) that says how sure it is; with the built-in one the field is switched off and says so.
- **Picture**: compared in colour, so a greyed-out button is not the active one. **Lowest likeness** defaults to 85 %. On a phone with another resolution the picture is looked for at the size it should have there, and at two sizes on each side of it within **Size may differ** (10 % by default). When several places are equally alike, the one nearest to the middle of the step's area is meant; on the whole screen, the topmost. A picture is 12 to 400 pixels on each side and at most 48 KB; the pictures of one flow together at most about 1 MB. It is saved inside the macro, so exports carry it. A search that takes over 8 s ends with an error: give the step an area.
- **App element** (Android only): everything filled in has to fit. The id can be written as `play_button` or `com.example.game:id/play_button`. The list comes from `uiautomator dump`, which waits for the screen to hold still, so it takes a second or more and can fail on a screen that keeps moving; it is asked for at most once per picture and given up after 12 s. Games that draw their own screen list nothing. With **When it is not there, read the screen for text** the step then looks for a text instead. An iPhone or a virtual display has no such list, and the step fails saying so.

All three work in steps, branch rules, **Record**, **Dry run** and on phones of another host (which looks for itself). Taps rest on the same screenshot checks whichever way the target was found.

### Saved values

**Save its text as a value** keeps the text that was found under a name (letters, digits and `_`): with **Regex** its first group, e.g. `(\d+) coins`; otherwise the whole line or the element's text; with no text to look for, everything in the area. Later steps write `{name}` in a text or element they look for, or in text they type.

- A value is one line of at most 200 characters without control characters, and a flow keeps at most 32. In a regex a value stands for exactly its own characters.
- A `{name}` nothing saves stays as it is written and is shown as a warning; in a regex it is an error.
- Typing an empty value, or more than 300 bytes with the values filled in, ends the step with an error.
- When a step that saves runs out of time, the old value is cleared, so a later step does not go on with yesterday's number.
- Values are typed over the scrcpy control socket like other text. They are not filled into app names, activities or anything else that reaches a shell.
- They live as long as the run. The run's status and the trace show them.

### Screenshots

**Save a screenshot** keeps a PNG of the screen in Files, always in the phone's own folder: `Screenshots/<serial>/<folder>/<name>.png`. It works in both kinds of step that act. Recorded (v1) macros do not have it: use **Make a flow copy**.

| Setting (field) | Meaning |
|---|---|
| **File name** (`tag`) | up to 120 characters; empty is `{macro}_{step}_{ts}` |
| **Folder** (`subfolder`) | up to 3 folders inside the phone's own, such as `{macro}/{date}` |
| **Use the picture this step looked at** (`reuseFrame`, on) | keeps the picture the text or element was found on, if it is younger than **Oldest screenshot**. Off, or in a step that does not look, a new one is taken. A picture an earlier step looked at is never used: the screen may have changed since |
| **Send it to Discord** (`sendToDiscord`, off) | see [Screenshots on Discord](monitoring.md#screenshots-from-macros) |
| **Caption** (`discordCaption`) | up to 300 characters |
| **At most one every** (`discordCooldownSecs`, 0) | for this step on each phone, up to 86400 s |
| **Send during quiet hours** (`ignoreQuietHours`, off) | |

Name, folder and caption can use `{model}`, `{device}`, `{macro}`, `{step}` (its name, or `step 3`), `{date}` (`2026-01-31`), `{ts}` (`20260131-142530`, this computer's clock) and [saved values](#saved-values). `{model}` is the real hardware (`SM-G935F`), not what a custom ROM claims; when only the claim is known to be wrong it is the phone's name.

- What is filled in can come from an app's screen, so it is made safe: `/ \ : * ? " < > |`, control characters and `..` become `_`, invisible characters go, a value is cut at 60 bytes and a name at 120, and names Windows reserves (`CON`, `NUL`, `COM1`) get a `_` in front. A value never adds a folder.
- A file is never replaced: a name that is taken gets `_2`, `_3`. It appears whole or not at all.
- ADBoard deletes no screenshots. When a phone's folder holds 5000 files the step fails and says so; `ADBOARD_MACRO_SCREENSHOT_LIMIT` changes the number, 0 turns it off.
- A picture that cannot be taken or saved ends the step with an error, which **On an error** decides about. Discord never fails a step.
- **Dry run** takes the picture too, so it fails where a run would, but writes no file and sends nothing. The trace says what the file would be called and whether it would be sent. A name that is taken is not noticed.
- A virtual display and an iPhone are refused, as ADB cannot take their picture.
- A webhook address or any other unknown field in the step is refused. Discord is set up in Settings only.
- Who has Control on a phone may fetch its screenshots, also from these folders.

### Trying again

Each step that looks has **Keep looking for** (0 looks once), **Look every**, **Retries** and **Wait before retry** (doubled each time). It ends with one of **Next step**, **Go to step**, **End the run (done)** or **Fail the run**, separately for success, timeout and error.

### Limits and safety

Every flow has **Most steps** (default 200), **Longest run** (10 min) and **Oldest screenshot** (5 s). A run stops at them whatever it is doing. The tab's **Repeat** setting applies too; new flows play once.

- Before every read and every action the phone must be connected.
- An action rests only on a screenshot younger than **Oldest screenshot**. An older one is taken again, and matched again if the picture changed. A feed that only gives old pictures ends the run with `staleFrame` before anything is sent.
- An area that has not changed since the last look is not read again (the final verdict always reads afresh).
- **Emergency Stop** (shown while a flow runs) stops every phone running that flow at once, including a long press in progress. It works from any browser.
- Closing the browser does not stop a run, like other macros.
- One run per phone, shared with the other macros, the queue and schedules.

A run ends with one reason: `completed`, `aborted`, `ocrTimeout`, `staleFrame`, `offline`, `maxSteps`, `maxRuntime`, `cancelled`, `actionError`, `validationError` or `ocrError`. The flow is checked before it runs; errors refuse it and are shown next to the step.

### Record, dry run, test

**Record** freezes the phone's screen. Click a text to add "wait for it, then tap it"; click elsewhere for a fixed tap; hold for a long press; drag for a swipe. **Find it again by** says how the recorded step finds its target: with **Picture** a click cuts a small square around it, with **App element** it names the element under it (its id if that is unique, else with its text). **Picks an area** drags a rectangle: to read only there, or to cut exactly that as the picture; **Use for step N** (or rule N of a branch) puts it into the selected step. **Find step N** looks for the selected step on the frozen screen and draws every place with its likeness. The agent does all of this with the same crop, reading and matching a run uses. With **Send to phone** (on by default) the gesture is also sent, so you can record the next screen.

**Dry run** plays the whole flow (looks, matches, saved values, retries, timeouts, branches) and draws what it found and where it would touch, but sends nothing and writes no file. It cannot change the screen, so steps that wait for a later screen time out; use **Test from step N** for those.

The studio keeps your edits as a draft until **Save** (one version per save). **Export flow JSON** / **Import flow JSON** move a flow between macros or ADBoards; a saved flow is also part of the usual macro export, as format 3 (older ADBoards refuse it rather than drop it).

Flows need the ADBoard agent and Android phones (screen reading uses ADB). Phones on another host are read by that host, which must run this version too.

## Resume after a restart

A macro's **Settings** has **Resume after ADBoard restarts**, off for every macro until you turn it on. While such a macro plays, ADBoard notes it with its phone in `config/macro_resume.json`; a run that ends or that you stop is crossed out. What is still noted when ADBoard starts again (after a crash, an update or a reboot) is played again **from its first step**, on each phone once it has been connected for 10 seconds.

- A phone that does not come back within an hour is left alone. So is one that somebody started something else on meanwhile.
- The same macro is resumed on a phone at most 3 times an hour, so a macro that takes ADBoard down with it does not do so for ever.
- Dry runs and single steps are not resumed, and nothing is while this ADBoard is in Agent mode.
- Events has `macro.resumed`, and `macro.resume_skipped` with the reason.

## Live view

- **Macros → Preview** has a row of phone chips (name, online dot; "in Control" marks the phone you are controlling) and a **Reference** chip. Tap a phone to draw the touch markers over its **live screen**; Reference shows the blank reference frame. The frame follows the real video size, so it follows rotation too. A badge shows *Live*, *Waiting for picture…*, *Connecting…* or *Video unavailable*. Untick **Live** to edit without streaming.
- The preview opens on the phone you are controlling, else the first online ticked phone, else any online phone. Each tab remembers the last chip you picked.
- While a tab runs, each touch flashes as a fading ring on the live preview and on the main Control screen.

## Macros in Control

**Macro** in the Control tool row (and in the grid bar) opens a Macros panel on the right. It replaces Devices until closed. On phones it opens from the floating controls as a full-screen sheet.

Opened while a phone is selected, the panel belongs to **that phone**. Selecting another phone switches the panel to it. It has:

- **Macro for S23:** the phone's own macro (its saved choice). Changing it changes only this phone. The Macros page, other phones and other browsers stay where they are.
- **Run on:** *This phone* (the default), *Control targets* (whatever Selected / Multi / All points at) or *Tab's phones*
- **Start / Pause / Stop** for this phone alone, with its live status (cycle, step, touches). With the other two choices, Run / Stop act on the tab's phones as before.
- the phone's live screen with the macro's markers and touch rings
- the steps, each with ▶ Test (this phone only in *This phone* mode)
- the **Phones** card
- **Edit in Macros**, which opens the full editor on this phone's macro and live screen

With no phone selected, the panel works on the shared tab and the Control targets.

## Phones: a macro per phone

**Macros → Phones** (also in the Control panel) lists every connected phone. For each phone you can:

- pick its macro; the choice is saved on ADBoard (`config\macro_assignments.json` in the data folder), so it survives refreshes, reconnects and restarts
- **Start**, **Pause** / **Resume** and **Stop** it
- watch its live status: macro, cycle, step, touches and the last message

**Start all** starts every online phone that has a macro and isn't running; **Stop all** stops every run.

Each phone's run is independent:

- S24 can play "Farm" while S23 plays "Collect", each with its own cycles and stop condition.
- Stopping, pausing or failing one phone doesn't affect the others.
- A phone has one run at a time. A second Start on a busy phone is refused and says which macro it is running.
- Before every step the run checks that its phone is still connected. If it isn't, only that phone's run ends, with "Phone disconnected", and the phone is freed.
- Offline phones can't be started.

The tab **Run** button still works: it starts one run per ticked phone, skips busy or offline phones and lists them in the status, and **Stop** stops every phone running that tab.

## Running

Runs live in ADBoard (the agent), not in the browser. A run keeps going when the browser that started it closes, and every open browser sees it live and can pause or stop it. Runs end when ADBoard itself is closed. Phone choices are kept, but runs have to be started again.

The agent plays each step through the same path as `POST /api/input/gesture`. It times touch-down, moves and release on its own clock.

- Each finger uses its own scrcpy pointer id (0–9). Android sees real multi-touch (`ACTION_POINTER_DOWN`/`UP`).
- Every finger that went down is lifted, even if a write fails part-way or the browser disconnects mid-gesture. The gesture runs on its own task.
- One gesture runs at a time per phone. Gestures from different tabs or browsers queue instead of mixing finger slots.
- With no live screen, a one-finger step falls back to `adb shell input swipe`. Multi-touch needs the scrcpy session, which the agent starts if needed.
- A phone that fails ends its own run and the rest continue. **Stop** waits for the gesture in flight, which always finishes with its fingers lifted.

Agent API (the UI uses these; all need the session token):

| Route | Does |
|---|---|
| `GET /api/macro/runs` | Every phone's live run (or last result), paused phones, queue progress |
| `POST /api/macro/runs` `{tab, deviceIds, onlyStepId?, fromStepId?, dryRun?}` | Play a tab: one run per phone. Returns `started` and `skipped`. `fromStepId` and `dryRun` are for flows; a dry run of another macro is refused |
| `POST /api/macro/runs/{tabId}/stop\|pause\|resume\|forget` | Act on every phone running that tab |
| `POST /api/macro/devices/{deviceId}/start` `{tab? \| tabId?, dryRun?, fromStepId?}` | Start one phone. No body plays its saved choice. 409 if it is busy, 400 if offline |
| `POST /api/macro/devices/{deviceId}/stop\|pause\|resume` | Act on one phone only |
| `POST /api/macro/queue/run\|stop` | Play the saved queue from the start, or end it (Global Admin). 409 when it is empty or already playing |
| `GET /api/ocr/status` | Whether text steps can read screens, with which engine, whether it reports a confidence, and which engines have their models |
| `PUT /api/ocr/settings` `{engine}` | Choose `ocrs` or `paddle` (Global Admin). 400 while its models are missing or `ADBOARD_OCR_ENGINE` fixes it |
| `POST /api/macro/validate` `{flow}` | Errors and warnings of a flow (Global Admin) |
| `POST /api/macro/convert` `{tab}` | An original macro as a new flow, or the steps that cannot be (Global Admin) |
| `POST /api/macro/snapshot` `{deviceId}` | Freeze a phone's screen for the studio (Global Admin) |
| `POST /api/macro/preview` `{snapshotId, roi?, find?, match?, template?, node?}` | The text (or the app's elements) in an area of that picture, and where a step's target is (Global Admin) |
| `POST /api/macro/template` `{snapshotId, roi}` | That area as the picture of a step (Global Admin) |
| `POST /api/macro/locate` `{deviceId, roi?, template?}` | Where a picture is on a phone's screen now, or the app's elements (Global Admin; a controller asks its agents with it) |
| `GET /api/macro/hooks` · `POST` / `DELETE /api/macro/hooks/{scheduleId}` | Which schedules have a web address; make a new one (its key is in the answer once); remove it (Global Admin) |
| `POST /hooks/macro/{scheduleId}` | Start what that schedule plays. No sign-in: the key goes in `Authorization: Bearer …` or `?key=` ([below](#when-something-happens)) |
| `POST /api/ocr/read` `{deviceId, area?, query?}` | The text on a phone's screen now, as lines with 0–1 boxes, and the query's matches |

**Repeat** sits next to the Run button, in the Macros editor and in the Control panel:

- **Loop forever:** plays all enabled steps over and over until you press Stop. The status shows `cycle N · ∞ until stopped`.
- **Cycles:** plays all enabled steps that many times.
- **For time:** repeats until the time is up.

The Run button says what will happen ("Run forever on 3 phones", "Run ×10 …", "Run for 5 min …"). The setting is locked while the tab runs.

**Random offset** moves each touch by up to N reference pixels, like Auto Clicker's anti-detection.

## Resolution scaling

Positions are stored in the tab's **reference screen**, the resolution the macro was written for. They are scaled to each phone when it runs.

- **Stretch** (default): same relative spot on every screen (x / width, y / height).
- **Keep aspect:** the reference screen is scaled uniformly and centered (letterboxed) on screens with another shape. Phones with different sizes get separate requests.
- **Other orientation:** *Run anyway* (default) or *Skip phone*. The check uses the phone's reported size (`wm size`), which is its natural orientation, not the current rotation.
- Changing the reference resolution with **Move touches with the resolution** ticked rescales every point, so touches stay on the same spot.
- **Preview → Show on** draws the touches on the reference screen or on any phone's screen size, scaled exactly as the run will scale them. Drag a marker to move it. Arrow keys nudge by 1 px, Shift + arrow by 10 px. **Click to add** drops a tap where you click.

## Import / export

**Export** offers this tab (`<Name>.json`), all tabs (`adboard-macros.json`), or Auto Clicker format. Chrome and Edge ask where to save it; other browsers download it. The whole library, including Shell Automation, is exported from Settings → Data & storage as `adboard-library.json`. **Import** accepts:

| File | Notes |
|---|---|
| ADBoard macros (`"format": "adboard-macros"`) | Full fidelity. Bad values are repaired with a note (a flow is kept as it is and checked when it runs); newer format versions are refused. Flows are format 3 and text steps format 2; files with only touches are still written as format 1, so older ADBoards read them |
| Auto Clicker config (`config.txt`, JSON array) | Each configuration becomes a tab. Auto Clicker does not store the screen size, so the dialog guesses one from the furthest point (for example 900×1600) and lets you pick a preset or a connected phone's size |
| Older ADBoard Shell Automation macro or desk export | Tap / double tap / long press / swipe / scroll / drag / pinch / recorded gesture / wait are converted from percent coordinates. App, file and shell steps stay in Automate |

The dialog shows what will be imported and any notes before anything is saved. **Add as new tabs** or **Replace all tabs** decides where it goes. Corrupt JSON, empty files and unknown files are refused with a reason, and the saved tabs are left as they are.

### Auto Clicker mapping

| Auto Clicker | ADBoard |
|---|---|
| `targets[]` | steps, in order |
| `type` 0 (click) | 1 finger, 10 ms |
| `type` 1 (swipe) `xPos,yPos → xPos1,yPos1`, `duration` (0 = 500 ms) | 1 finger swipe |
| `delayValue` × `delayUnit` (0 ms, 1 s, 2 min) | Then wait |
| `stopConditionChecked` 0 / 1 / 2 | When stopped / After time (`timeValue` s) / After cycles (`numberOfCycles`) |
| `antiDetection` | Random offset 12 px |

Exporting back to Auto Clicker writes the same structure. A multi-touch step becomes one target per finger, because Auto Clicker plays one target at a time. Text steps are left out, with a note. An imported Auto Clicker file exports back unchanged.

## Queue and schedules

Macros has four pages: **Macros**, **Queue**, **Schedules** and **Phones**, on the desktop and in the phone app (`/m/`). The last three are for Global Admins.

The **Queue** plays macros one after another, each on its own ticked phones. A **schedule** starts a macro (on its ticked phones) or the queue by itself, at a time or when something happens. Both run on the agent, with no browser open.

| When | Runs |
|---|---|
| Once | At the date and time given |
| Every… | Every N minutes (1–1440) from a start time |
| Cron expression | Whenever a cron expression matches, e.g. `0 8 * * 1-5` (weekdays at 08:00). Buttons fill in common ones |
| A phone connects | On that phone, once it has stayed connected for **Wait first** (10 s unless changed, up to 10 min) |
| An app crashes | On that phone, after the same wait. **Only this app** takes a package name |
| A web address is called | When another program sends a POST request to the schedule's own address |

Cron expressions have five fields: minute (0–59), hour (0–23), day of month (1–31), month (1–12 or `jan`–`dec`), day of week (0–7 or `sun`–`sat`; 0 and 7 are Sunday). Each field takes `*`, a value, a list (`1,15`), a range (`mon-fri`), or a step (`*/15`, `8-18/2`, `5/20`). The shortcuts `@hourly`, `@daily`, `@weekly`, `@monthly` and `@yearly` work too. When both day fields are set, a day matches if either does: `0 9 1 * mon` is the 1st of the month and every Monday.

- Cron times are **wall-clock times on the ADBoard computer**: `0 8 * * *` is 08:00 there, summer and winter. On the night clocks go forward, a time that doesn't exist (02:30) is skipped; on the night they go back, a time that happens twice runs once.
- While you type, the editor checks the expression, says what is wrong (*Hour: 25 is out of range (0–23)*) and lists the next three runs. If the ADBoard computer is in another time zone than your browser, it says so; the times shown are in yours.
- A missed **Once** or **Every** slot runs once when ADBoard is back. A missed **cron** time is skipped unless it was under 5 minutes ago, so a daily 08:00 job doesn't start at 15:00 because ADBoard was off in the morning.
- A schedule whose tab is already running, or has no online phone, is skipped and says why under it.
- **Edit** opens a schedule in the form; saving changes it and starts it over. **Duplicate** makes a copy that is paused.
- The page says cron times in words where it can (*Weekdays at 08:00*) and shows the next run on ADBoard's clock, in your time.

`GET /api/macro/cron?expr=…&count=3` checks an expression and returns its next runs on the agent's clock.

### When something happens

- **Not again for** (5 minutes unless changed, at least 10 s) keeps a phone with a loose cable, or a game that crashes at every start, from starting a macro over and over. It counts per schedule and, for phone events, per phone. It starts afresh when ADBoard restarts.
- Phone events play one macro, only on the phone it happened to, and only when that phone is ticked in the macro. A phone that disconnects during the wait is left alone; its return is a new event.
- Phones of another ADBoard agent count too.
- A webhook's **key** is shown once, when the schedule is saved or when you ask for a **New key** under **URL and key** (the old one then stops working). ADBoard keeps only a hash of its key, in `config/macro-hooks.json`. Whoever has the key can start that one schedule and nothing else. Deleting the schedule ends it.

```bash
curl -X POST -H "Authorization: Bearer …" http://192.168.1.20:3848/hooks/macro/g6zjdefg
# for a program that cannot send headers; the key then ends up in the log of every proxy on the way:
curl -X POST "http://192.168.1.20:3848/hooks/macro/g6zjdefg?key=…"
```

It answers `200` with what was started, `409` with the reason when nothing was (too soon, phone offline, turned off), `404` for an unknown address or a wrong key, and `429` after too many calls or wrong keys. Behind a reverse proxy that asks for its own sign-in, let `/hooks/` through.

An older ADBoard that opens these schedules never starts them: it sees a date in the far future.

## Sharing and versions

Macros, the queue, schedules and phone choices are shared through ADBoard (`/api/store/{name}`). Writes carry a revision number, so a stale browser never overwrites a newer copy.

- When a browser's copy and ADBoard's differ, both are kept. Tabs are joined by id, and for the same tab the newer edit wins.
- A browser that only holds the empty starter tab never uploads it over real macros.
- Before a shared copy replaces a browser's own, that browser keeps a backup (the last 5).
- ADBoard keeps the last 20 saved copies in `backups\history` in the data folder.
- **Versions** (next to Import / Export) lists both. **Restore** puts one back, after asking; a restore is itself a new version, so it can be undone.

Macros lost before this protection existed were browser data, not code. Bring them back with **Import** from a saved `.json` (or older `.adboard-macros.json`) or Auto Clicker file.

## Limits

- Use Export / Import to move macros to a different ADBoard.
- Macros don't run while ADBoard is closed.
- A real cable unplug mid-run is detected by the connection check before each step. Tests simulate it; check it on real phones.
- Multi-touch and exact timing need the live scrcpy session. The ADB fallback covers one finger only.
- The orientation check in runs uses the phone's reported size. The live preview warns using the real video size.
- Live video needs a browser with H.264 WebCodecs (Chrome, Edge, Safari). Headless test browsers show the markers without the picture.
- Mock fleet (`ADBOARD_FORCE_MOCK=1`): gestures keep their timing and report *Mock (not sent)*.
- Text and app steps run on the agent only. Without an agent (the in-browser preview), a run stops at the first text step and says so.
- Text steps read with a screenshot each time (about 0.2–1 s per read, more over Wi-Fi ADB). For text that changes many times a second, use a touch step with a delay.
