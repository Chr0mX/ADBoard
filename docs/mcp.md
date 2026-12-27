# MCP server

ADBoard can serve its phones to AI clients that speak the [Model Context Protocol](https://modelcontextprotocol.io). The server is part of `adboard-agent`, at `/mcp` on the agent's own port (Streamable HTTP; there is no stdio mode). It is **off** unless you turn it on.

## Turn it on

In ADBoard: **Settings → MCP server** (a Global Admin, with a password set on ADBoard).

1. Switch **MCP server** on and choose the account it acts as.
2. Type your password and **Save changes**. The token is shown **once**, with a ready command for Claude Code. Only its hash is kept; **Replace token** makes a new one and ends the old one.
3. The card shows the address for clients.

The same card has **Allow control** (input, live macro runs, file transfers) and **Allow other computers**. Both start off. Changes apply at once, with no restart, and are written to the sign-in log. While the server is off, `/mcp` answers 404.

### Or set it where the agent starts

Environment variables (see [.env.example](../.env.example)) win over the web page, which then shows them read-only:

```bash
ADBOARD_MCP=1
ADBOARD_MCP_TOKEN=<a long random string>   # for example: openssl rand -hex 32
ADBOARD_MCP_USER=<an ADBoard account>      # needed once ADBoard has accounts
```

The two switches are `ADBOARD_MCP_CONTROL=1` and `ADBOARD_MCP_REMOTE=1`. Three limits exist only here: `ADBOARD_MCP_SNAPSHOT_MAX_PX` (longest side of a screenshot, 2048), `ADBOARD_MCP_SNAPSHOT_MAX_BYTES` (its size, 4 MB) and `ADBOARD_MCP_MAX_FILE_BYTES` (largest file for `push_file` and `pull_file`, 256 MB).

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
| View on the phone | `list_devices`, `get_device`, `read_screen`, `list_macros`, `get_macro`, `get_runs` |
| Control on the phone | `screenshot`, `start_macro` (dry run), `stop_run` |
| Control on the phone **and** Allow control | `tap`, `long_press`, `swipe`, `type_text`, `press_key`, `open_app`, `start_macro` with `dryRun: false` |
| Global Admin | `validate_flow`, `list_macro_revisions`, `list_files` |
| Global Admin **and** Allow control | `push_file`, `pull_file` |

`screenshot` needs Control because ADBoard's own screenshot does.

Resources, filtered the same way: `adboard://devices`, `adboard://macros`, `adboard://runs`, `adboard://health`.

## Behaviour

- Positions are 0 to 1 across the screen. Pass the `screenWidth` and `screenHeight` that `screenshot` returned as `screen` if a phone is turned and has no live stream.
- `start_macro` is a **dry run** unless `dryRun` is `false`. Only flow macros have a dry run; an older recorded macro needs `dryRun: false`.
- One macro run per phone, the same lock the web UI uses. While a run holds a phone, direct input is refused (`deviceBusy`). `stop_run` stops at once.
- `read_screen` reports a confidence per line when the chosen [text engine](macros.md#text-engines) gives one (PaddleOCR does); with the built-in one it is `null`.
- `push_file` sends a file that is already in ADBoard's Files folder; `pull_file` saves into its `Downloads`. File contents never pass through MCP, paths cannot leave the folder, and nothing on this computer is overwritten.
- A failed tool answers with a code: `invalidArgs`, `validationFailed`, `forbidden`, `notFound`, `deviceOffline`, `staleFrame`, `deviceBusy`, `unavailable`, `rateLimited`, `timeout`, `cancelled` or `internal`.
- Every call is logged in `adboard.log` (account, address, tool, phone, dry or live, outcome, time taken). Calls that act are also in the sign-in log. Arguments are not logged.

## Network

By default only programs on the same computer are accepted. **Allow other computers** (or `ADBOARD_MCP_REMOTE=1`) accepts others, including through a reverse proxy: use HTTPS, or the token travels in the clear. Under a proxy with a base path, the address is `<base>/mcp`. The host name in the request must be an IP address, `localhost`, a name in `ADBOARD_ALLOWED_HOSTS` or the public address set for the proxy. Requests with an `Origin` header (from web pages) are always refused.

## Check it

1. `list_devices`, then `screenshot` and `read_screen` on one phone.
2. `start_macro` without `dryRun`; follow it with `get_runs`; confirm the phone did not move.
3. Switch **Allow control** on, and `press_key` `HOME` on one phone.
