# MCP server

ADBoard can serve its phones to AI clients that speak the [Model Context Protocol](https://modelcontextprotocol.io). The server is part of `adboard-agent`, at `/mcp` on the agent's own port (Streamable HTTP; there is no stdio mode). It is **off** unless you turn it on.

## Turn it on

In ADBoard: **Settings → MCP server** (a Global Admin, with a password set on ADBoard).

1. Switch **MCP server** on and choose the account it acts as.
2. Type your password and **Save changes**. The token is shown **once**, with a ready command for Claude Code. Only its hash is kept; **Replace token** makes a new one and ends the old one.
3. The card shows the address for clients.

The same card has **Allow control** (input, live macro runs, file transfers, installing apps, saving macros) and **Allow other computers**. Both start off. Changes apply at once, with no restart, and are written to the sign-in log. While the server is off, `/mcp` answers 404.

### Or set it where the agent starts

Environment variables (see [.env.example](../.env.example)) win over the web page, which then shows them read-only:

```bash
ADBOARD_MCP=1
ADBOARD_MCP_TOKEN=<a long random string>   # for example: openssl rand -hex 32
ADBOARD_MCP_USER=<an ADBoard account>      # needed once ADBoard has accounts
```

The two switches are `ADBOARD_MCP_CONTROL=1` and `ADBOARD_MCP_REMOTE=1`. Three limits exist only here: `ADBOARD_MCP_SNAPSHOT_MAX_PX` (longest side of a screenshot, 2048), `ADBOARD_MCP_SNAPSHOT_MAX_BYTES` (its size, 4 MB) and `ADBOARD_MCP_MAX_FILE_BYTES` (largest file for `push_file`, `pull_file` and `install_apk`, 256 MB).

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
| View on the phone | `list_devices`, `get_device`, `read_screen`, `list_macros`, `get_macro`, `get_runs`, `get_events`, `get_crashes` |
| Control on the phone | `screenshot`, `start_macro` (dry run), `stop_run` |
| Control on the phone **and** Allow control | `tap`, `long_press`, `swipe`, `type_text`, `press_key`, `open_app`, `start_macro` with `dryRun: false` |
| Full Admin on the phone | `get_logcat` |
| Global Admin | `validate_flow`, `list_macro_revisions`, `list_files` |
| Global Admin **and** Allow control | `push_file`, `pull_file`, `install_apk`, `save_macro` |

`screenshot` needs Control because ADBoard's own screenshot does, and `get_logcat` needs Full Admin because the Logcat tab does. The log is the whole phone's, so naming a virtual display needs Full Admin on its phone as well; so do the command output and crash traces filed under a display.

Resources, filtered the same way: `adboard://devices`, `adboard://macros`, `adboard://runs`, `adboard://health`.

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
- ADBoard only knows crashes that happened while it was running and the phone was connected.
- `get_logcat` reads the log once and ends; nothing keeps running on the phone. It looks through the newest 5,000 lines for the wanted level. For a phone on another ADBoard agent it is the agent's last 300 lines and what arrives within 4 seconds. Lines are cut at 500 characters, and values after `password=`, `token=` and the like are hidden, but a log can still hold private things its apps wrote. Six looks in 10 seconds per phone. iPhones have no logcat.

## Installing and saving

- `install_apk` `{deviceId, file}` installs an APK that is already in the **APKs** folder of ADBoard's Files (`file` is `APKs/<name>.apk`), as an update when the app is there. No other folder, path on this computer or web address is accepted. It is refused with `deviceBusy` while a macro runs on the phone, and is written to the event history and the sign-in log.
- `save_macro` `{macroId?, name?, flow, targetIds?, ifUpdatedAt?}` saves a flow. Without `macroId` it makes a new macro (which needs a `name`); with it, the flow of that macro is replaced and everything not given stays. Recorded touch macros cannot be changed this way.
  - The flow is checked first, as `validate_flow` does. With errors nothing is written, and the answer (`validationFailed`) has them in `issues`, each with its `stepId`, `field` and `message`.
  - The library's earlier version is kept in `backups/history/` before anything is written; if that fails, nothing is saved. `previousRevision` in the answer names it, `list_macro_revisions` lists them, and **Versions** in Macros puts one back.
  - `ifUpdatedAt` is the macro's `updatedAt` from `get_macro`. If somebody changed the macro since, the answer is `conflict` and nothing is written. Without it the flow is replaced whatever is there.
  - Pictures a flow looks for are not sent to the client: `get_macro` shows each as `kept:…`. Send that back and the picture stays.
  - Saving starts nothing. Try the macro with `start_macro`, which is a dry run by default.

## Behaviour

- Positions are 0 to 1 across the screen. Pass the `screenWidth` and `screenHeight` that `screenshot` returned as `screen` if a phone is turned and has no live stream.
- `start_macro` is a **dry run** unless `dryRun` is `false`. Only flow macros have a dry run; an older recorded macro needs `dryRun: false`.
- One macro run per phone, the same lock the web UI uses. While a run holds a phone, direct input is refused (`deviceBusy`). `stop_run` stops at once.
- `read_screen` reports a confidence per line when the chosen [text engine](macros.md#text-engines) gives one (PaddleOCR does); with the built-in one it is `null`.
- `push_file` sends a file that is already in ADBoard's Files folder; `pull_file` saves into its `Downloads`. File contents never pass through MCP, paths cannot leave the folder, and nothing on this computer is overwritten.
- A failed tool answers with a code: `invalidArgs`, `validationFailed`, `forbidden`, `notFound`, `deviceOffline`, `staleFrame`, `deviceBusy`, `conflict`, `unavailable`, `rateLimited`, `timeout`, `cancelled` or `internal`.
- Every call is logged in `adboard.log` (account, address, tool, phone, dry or live, outcome, time taken). Calls that act are also in the sign-in log. Arguments are not logged.

## Network

By default only programs on the same computer are accepted. **Allow other computers** (or `ADBOARD_MCP_REMOTE=1`) accepts others, including through a reverse proxy: use HTTPS, or the token travels in the clear. Under a proxy with a base path, the address is `<base>/mcp`. The host name in the request must be an IP address, `localhost`, a name in `ADBOARD_ALLOWED_HOSTS` or the public address set for the proxy. Requests with an `Origin` header (from web pages) are always refused.

## Check it

1. `list_devices`, then `screenshot` and `read_screen` on one phone.
2. `start_macro` without `dryRun`; follow it with `get_runs`; confirm the phone did not move.
3. `get_events` with `severity` `warning`; with Full Admin on a phone, `get_logcat` with `lines` 20.
4. Switch **Allow control** on, and `press_key` `HOME` on one phone.
