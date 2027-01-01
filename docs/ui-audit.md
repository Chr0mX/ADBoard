# UI audit (reliability and completeness)

Findings from a read-only audit of the desktop app (`/`) and the phone app (`/m/`), the backend routes and their UI, with what was fixed and what is left. Evidence is from reading the code; the checks that were run are listed in the change notes.

## Fixed in this round

| Was | Now |
|---|---|
| A failed device request replaced the real fleet with sample phones, all "online" (`use-adboard.ts`) | Sample phones only in demo mode (no agent configured). A real list is kept, its online phones show as stale, a banner says when it was last confirmed, and the page retries and recovers by itself. Out-of-order answers are dropped. |
| Quiet Mode showed ON even when every call failed | The switch changes only if at least one phone really went quiet; the note says what failed. |
| Quality, Audio and Screen-off switches stayed in a state no phone took | They roll back when no phone accepted the change. |
| Size select changed every online phone from a plain change event | Asks first (it changes all online phones, not only the targets), and remembers the choice only if a phone took it. |
| Files: PC and phone Delete ran at once; failures were silent | Confirmation, and errors are shown. Phone-pane "Download" (it copies to the PC's Downloads) is now "Save to PC". |
| Apps: Force Stop, Uninstall and App delete ran at once on all ticked phones; package field pre-filled `com.example.app` | Confirmation for each; the buttons stay off until a phone is ticked and a package typed, with a line saying so; errors are shown (desktop and phone app). |
| Manage recovery buttons and Developer shell were fire-and-forget or silent with no phone ticked | Results and "tick a phone" messages are shown. |
| Back / Home / Recent failures were invisible | The failure is shown. |
| Sync clipboard pasted on the phones from any tab | Only on Control screens. |
| Settings text said Stream and Quiet Mode act on the target phones | They say Screen size and Quiet Mode change every online phone. |

## Fixed in the reliability round

| Was | Now |
|---|---|
| The phones of a remote agent that went silent (15 to 45 s) stayed "online" | They show as `stale` (a new `stale` device status from the controller) until the agent answers or is dropped. Controls treat them as not ready. |
| A 401 and an unreachable agent looked the same | The page says "ADBoard is running but refused this page. Sign in again." for 401/403; the last phones stay stale in both cases |
| No typing on the phone app (`/m/`) | A **Type on the phone** field with Send, Backspace and Enter under the screen |
| Control mode "All" was invisible on the stage | A "Controlling N phones" chip in the corner of the screen |
| Shell Automation ran Uninstall, Clear data, Force stop and Delete file on any phones without a prompt; Shell steps ran on many phones without a prompt | It asks first. Shell steps ask only when they reach more than one phone. |
| Macros "Match phones to W×H" changed resolution and density at once | It asks first and names the phones |

## Fixed in the P0 to P3 round

Every item that was open here, with where it is now and what checks it. Files without a folder are in `src/components/adboard/`. "Browser" means checked in Chromium against the mock fleet, on the desktop page and at phone width; nothing in this round was tried on a real phone.

### P0

| Was | Now | Where | Checked by |
|---|---|---|---|
| Control mode was a synced preference, so a second browser could start in All | The mode stays in the browser it was chosen in, under a new key that no longer syncs; the "Controlling N phones" chip follows it and also says when input skips the phone on screen | `src/lib/prefs-keys.ts:63`, `src/hooks/use-adboard.ts:115`, `src/lib/ui/control-group.ts:11` | `prefs-keys.test.ts`, `control-group.test.ts`, browser (two profiles) |
| Display size had three unrelated controls | One helper and one question for the two that change phones: **Phone display size & DPI** and **Set this macro's phones to …**. The third, **Size of the new display**, says that the phone's own screen keeps its size | `src/lib/devices/display-size.ts:32`, `resize-phones-dialog.tsx:15`, `src/hooks/use-phone-display-size.tsx:16`, `desk/stream-settings.tsx:266`, `macros/macros-panel.tsx:931`, `desk/virtual-display-card.tsx:141` | `display-size.test.ts`, browser |
| Stream quality and the phones' own display size sat in one row, both called size | Settings → Stream is separate cards that say whom they change: **Video stream** (one set per ADBoard computer), **Phone display size & DPI** (every online Android phone), **Power and Quiet Mode**, **Clipboard**. Custom values wait for **Apply stream settings**. The panel beside the picture keeps its compact row with the same names | `desk/stream-settings.tsx`, `custom-stream-fields.tsx`, `src/lib/scrcpy/stream-settings.ts` | `stream-settings.test.ts` (two), `scripts/stream-settings-check.mjs` |
| Stay awake OFF showed OFF while the phone was still awake | The switch shows what the phones answered; a refusal puts it back and is named | `src/hooks/use-stay-awake.ts:28` | `op-results.test.ts` ("a refused Stay awake keeps the switch where it was"), browser (refused and partly refused) |
| Nothing kept a phone upright: Rotate is one turn, and a tilted phone or a landscape app turned the picture | **Force portrait** shows what each phone answered. A refusal puts the switch back with the reason; a phone without Strict keeps the standard lock and says so. Manage asks before it changes several phones and counts what it skips | `src/hooks/use-force-portrait.ts`, `src/components/adboard/force-portrait.tsx` | `use-force-portrait.test.ts`, `scripts/force-portrait-check.mjs` |
| Pop out used only the standard call, could stay black on a still screen, and its refusals were easy to miss | One helper for every player: Safari's own call where there is one, a redraw so that a still screen is captured, a button in the phone app's top row that waits for the first picture, and a line that says what the window is or why it did not open | `src/lib/ui/video-pip.ts`, `src/hooks/use-picture-in-picture.ts`, `src/components/adboard/pop-out.tsx` | `video-pip.test.ts`, `scripts/pop-out-check.mjs` |
| Control's Rec/Stop did not know Manage's Record | Both were already gone from the page, so there was no state left to share. The operations stay for Shell Automation, iPhones and the API | [reference.md](reference.md#device-operations-and-files) | reading the code |

### P1

| Was | Now | Where | Checked by |
|---|---|---|---|
| Reconnect and Restart ADB ran at once, under five labels | **Reconnect video** and **Restart ADB** everywhere, with one question that names the phones and what is interrupted | `src/lib/ui/phone-recovery.ts:8`, `recovery-dialog.tsx:9`; used in `device-actions.tsx:165`, `device-menu.tsx:185`, `multi-device-toolbar.tsx:112`, `desk/manage-panel.tsx:157` | `phone-recovery.test.ts`, browser |
| `DeviceMenu` items named like actions only opened another tab | They are named for what is there, show the tab they open, and sit in a part of their own | `device-menu.tsx:33` | browser |
| Six pages started from Control's phones and then drifted apart silently | Same start everywhere, and a line that says when the ticks are no longer Control's, with **Use Control targets** | `src/lib/ui/control-targets.ts:32`, `desk/bits.tsx:76`, `desk/bits.tsx:174` | `control-targets.test.ts`, browser |
| Virtual display Close / Close all, Wireless Remove, Macros version restore, Storage "Use this folder" and Discord "Remove webhook" did not ask | They ask and name what goes | `close-displays-dialog.tsx:6`, `wireless-adb.tsx:287`, `macros/macros-panel.tsx:1093`, `desk/storage-panel.tsx:264`, `desk/notifications-card.tsx:173` | browser |
| The phone app's BottomSheet was not a real modal, and Android Back left the page | It holds the focus, closes with Esc and gives the focus back. Back closes whatever is on top: sheets, menus and questions, one at a time | `src/components/adboard-m/bottom-sheet.tsx:14`, `src/lib/ui/sheet-history.ts:35`, `src/hooks/use-back-closes.ts:29` | `sheet-history.test.ts`, browser |
| The taskbar was customised in four places | One editor, used by the desktop Settings, the phone Settings and the phone app's sheet; the limit of 19 and the keys are unchanged | `taskbar-editor.tsx:31` | `taskbar-pins.test.ts`, browser |
| 36 px targets on Control and hover-only explanations | Pressed as 44 px on touch screens; explanations are visible text there | `src/app/globals.css:1255`, `src/components/ui/touch-hint.tsx:5` | browser (every button measured at phone, tablet and desktop size) |

### P2 / P3

| Was | Now | Where | Checked by |
|---|---|---|---|
| Touch was not remembered and had no setting | Remembered in its browser, with a switch in Settings → Control and a **Touch is off** note on the picture and in the grid | `src/hooks/use-adboard.ts:122`, `desk/settings-panel.tsx:85`, `touch-off.tsx:4` | `prefs-keys.test.ts`, browser |
| Virtual display defaults were local to one browser | They follow the person, like the other preferences. Taskbar pins already did. The edge-tab style no longer exists; the Tools layout that replaced it is per browser on purpose, as is Touch ([storage.md](storage.md#what-is-saved-and-how)) | `src/lib/prefs-keys.ts:22` | `prefs-keys.test.ts` |
| Pointer-only phone stage | The picture is a named stop for the Tab key with a visible ring; keys go to the phone only while it has the focus, and Shift+Esc leaves it | `phone-screen.tsx:1214` | browser |
| Menus without arrow keys or focus return, radio buttons without arrow keys | One place for each: arrows, Home, End and first letters in menus; groups of choices are one Tab stop. Where a choice acts on phones, the arrows only move and Space or Enter chooses | `src/hooks/use-menu-keys.ts:12`, `src/components/ui/choice-group.tsx:18`, `src/lib/ui/roving.ts:6` | `roving.test.ts`, browser |
| Repeated row buttons with no item name | Each says which phone, file, app or run it is for | across `desk/`, `macros/` and the phone app | browser (a script that lists controls with the same name) |
| Dead backend code | Eleven agent functions and the `push` operation that only answered with an error are gone. What other programs could be calling stays, documented and listed below | [reference.md](reference.md#api-surface) | `cargo check` with every `allow(dead_code)` removed |
| Undocumented routes and environment settings | All 113 routes and every variable the agent reads are in the reference | [reference.md](reference.md) | a script that compares it with the router |

### Found on the way

| Was | Now | Where | Checked by |
|---|---|---|---|
| The `appState` operation (suspend, disable, uninstall for the user) was allowed with **View Only** through the API and left out of the sign-in log | Needs Full Admin and is logged | `crates/adboard-agent/src/api/guard.rs:123` | `view_only_can_watch_but_every_control_is_refused_by_the_server`, `state_changing_operations_are_logged_with_who_did_them_and_never_their_content` |
| Actions on a virtual display used its key as the adb serial and failed | Each goes to the phone, to the display, or is refused with the reason; access to a display is not access to its phone | `crates/adboard-agent/src/virtual_display.rs:251` | `every_operation_on_a_display_has_one_place_to_go` and the display tests in `device_manager/tests.rs`, `api/tests.rs` and `api/users_tests.rs` |
| iPhones were offered Android-only controls | They are left out, and the page says so | `src/lib/devices/phone-kind.ts:30` | `phone-kind.test.ts`, browser (mock iPhones of both kinds) |

## Still open

- **Per-device settings.** Quality, audio and screen-off are one set per agent (`ScrcpyPrefs` in `crates/adboard-agent/src/session/mod.rs`), applied to the phones named; there is no per-device override and no "exclude from bulk actions". Checked and left for a change of its own: it needs its own file and route, per-phone values in the agent, a field in the protocol and forwarding to other computers. Neither `user_config.json` (one file for the whole ADBoard, writable by Global Admins only) nor `auth.access.json` (who may do what) is the place for it.
- **Kept, but nothing in ADBoard calls them.** Removing them could break somebody's script, so they wait for a decision: the operations `copy`, `tap`, `swipe` and `longPress` of `/api/device/command`; `move` and `copy` of `/api/host/files/op`; `GET /api/sessions/{id}` (the page reads the whole list) and `POST /api/sessions/{id}/start`, `/stop` and `/restart`; `GET /api/users/directory`; `POST /api/diagnostics/video-snapshot`; `/ws/events` (the same socket as `/ws`); and the video socket's `{"type":"viewer"}` message.
- **App controls** (Apps → Controls) are on the desktop page only.
- **Pictures in the guide that show an older page.** Not used any more: `guide/images/manage-screenshot.jpg`, `manage-record.jpg`, `manage-info.jpg`, `developer-info.jpg`, `shell-library.jpg` (it shows the Apps page) and `files.jpg` (it shows only "Connecting…"). `apps-launcher.jpg` is that same "Connecting…" screen, but the landing page (`site/index.html:108`) shows it as the picture of Apps, so it needs a new picture there before it can go. Still used, but from November: all the others except `control-phone.jpg` and `control-phone-tools.jpg`.
- **Two pages on one subject.** `macros.md` and `guide/macros.md` (reference and user guide), `ios.md` and `ios2.md` (the older and the native way to drive an iPhone); `shell-automation.md` only points at the guide.
- Everything marked "browser" still needs a real phone: Android Back across the sheets, touch targets under a thumb, a phone that refuses Stay awake, virtual displays, and both kinds of iPhone.
