# Sign-in: passwords, passkeys, proxies and the sign-in log

Back to the [README](../README.md). The set-up for publishing ADBoard (Nginx Proxy Manager, Cloudflare) is in [remote-access.md](./remote-access.md); this page is the reference for how sign-in decides who gets in.

## What protects what

- Once an account exists, **every page** of the web UI needs a signed-in browser. Without a session, a page request is answered with `302` to `/login/?next=<where you were>`. Scripts, styles and icons stay public (the login page needs them and they hold nothing about your phones).
- **Data routes never redirect.** `/api/*` and `/ws/*` answer `401` without credentials. They need the API token, which `GET /api/bootstrap` only hands to a signed-in browser (or a direct visit from the ADBoard computer, below).
- Read-only media downloads (`/api/host/files/raw`, `/api/device/pull`, `/api/apps/icon`) also accept the session cookie, so a plain `<video src>`, `<img src>` or download link works. Nothing that changes state accepts the cookie alone.
- Live phone video, audio and logcat are WebSockets and keep their token subprotocol. Sign-in adds no work to them: a media request costs one header check and, for the cookie route, a SHA-256 and a map lookup. The response bodies are never touched.
- No account yet: nothing changes. ADBoard stays open on the LAN and refuses requests that came through a proxy (the existing "Set password" flow).

## Passwords

Stored as an **Argon2id** hash (19 MiB, 2 passes, 1 lane) in `config/auth.json`. Hashes written by older versions (PBKDF2) still work and are replaced by Argon2id the next time you sign in. Checks are constant-time. Passwords and session cookies are never written to a log. `ADBOARD_PASSWORD` sets the first password; `ADBOARD_RESET_PASSWORD=1` replaces a forgotten one.

Because the file format changed, an install that has been upgraded cannot go back to a version older than this one without re-setting its password.

## Passkeys

**Settings → Security** adds, renames and removes passkeys. Sign-in offers "Sign in with a passkey" first and always shows the password form under it, so a missing device, a cancelled prompt or a passkey that fails never locks you out: the page says so and moves the cursor to the password field.

Browsers only offer passkeys on **https://** addresses (or `localhost`), and the address needs a **domain name**: plain `http://192.168.1.5:3848` cannot use passkeys. Behind a proxy, set the public address:

| Variable | Meaning |
|---|---|
| `ADBOARD_PUBLIC_ORIGIN` (or the settings page) | The address people type, e.g. `https://adboard.example.com`. Used for the passkey origin and RP ID, the `Secure` cookie flag and redirects, whatever the request headers say |
| `ADBOARD_WEBAUTHN_RP_ID` | Optional. Defaults to the host of the public origin. Use a parent domain (`example.com`) to share passkeys between subdomains. Changing it makes existing passkeys unusable |

Passkeys are stored in `config/auth.passkeys.json` (owner-only permissions). They belong to the single ADBoard account.

## Sessions and cookies

A signed-in browser gets the `adboard_session` cookie: **HttpOnly**, **SameSite=Lax**, and **Secure** when the visit came over https: through the public address (`ADBOARD_PUBLIC_ORIGIN` is https and the request used that address or came through a proxy), or a trusted proxy said `X-Forwarded-Proto: https`. A direct visit over plain http, for example from a LAN address, gets an ordinary cookie so it can still sign in. The server keeps only a SHA-256 of the cookie value, in memory, so a restart signs everyone out.

| Variable | Default | Meaning |
|---|---|---|
| `ADBOARD_SESSION_TTL_HOURS` | `720` (30 days) | How long a session lasts |

Sign out ends that browser. **Settings → Security → Sign out other browsers** ends the rest, and so does changing the password. Changes to the account (password, passkeys) also need the page's per-session `x-adboard-csrf` header and a same-origin `Origin`, so another website cannot make them for you.

## Brute-force protection

Five wrong passwords (or passkeys) within 15 minutes block that address, and that user name, for 30 s; every further failure doubles the wait, up to 15 min. Blocked requests get `429` with `Retry-After` and cost no password hashing. A good sign-in clears the user name's count. Everything is logged as `rate_limited`.

## Settings page: Access and proxy

**Settings → Access and proxy** (signed in, or as the local admin) holds the settings below, so a restart and an environment file are not needed:

- **Sign-in on this computer**: Automatic, Always on or Always off (see "Skipping sign-in on the ADBoard computer").
- **Public address**, **Trusted proxy** (off, a number of proxies, or addresses/ranges; "A proxy on this computer" fills `loopback`) and, under Advanced, the **Passkey domain**.
- **What ADBoard sees right now**: your address, who connected, whether a proxy header came with this page and was believed, the address and passkey domain in use. It warns when a proxy is forwarding requests that ADBoard does not trust, or when the bypass is on behind a proxy, and offers to fill in the fix.

Saving asks for your password again (these settings decide who is let in), needs the page's security token, is checked field by field, takes effect on the next request and is written to the sign-in log as `settings_changed` (addresses and modes only). A local visit that turns the bypass off stays signed in. Turning the bypass on, or changing the domain passkeys were made for, asks for confirmation first.

**The environment wins.** A setting that has an `ADBOARD_*` variable (`ADBOARD_PUBLIC_ORIGIN`, `ADBOARD_TRUST_PROXY`, `ADBOARD_WEBAUTHN_RP_ID`, `ADBOARD_AUTH_BYPASS_LOCALHOST`) is shown read-only with its variable's name; only the fields the environment leaves alone can be changed on the page. `ADBOARD_BASE_PATH` is environment-only. Saved values live in `config/auth.settings.json` in the data folder. If a saved setting ever locks you out (for example a wrong public address), delete that file, or set the variable, and restart.

## Reverse proxies: say who to trust

Forwarding headers can be typed by anyone, so ADBoard ignores them unless the connection comes from a proxy you named.

| `ADBOARD_TRUST_PROXY` | Meaning |
|---|---|
| `off` (default) | Never believe forwarding headers. The address in the log is the proxy's |
| `1`, `2`, … | That many proxies sit in front; believe the client address that many hops from the right of `X-Forwarded-For` |
| `10.0.0.0/8,192.168.1.5` | Believe them only from these addresses; the chain is read from the right, skipping trusted hops. `loopback` means `127.0.0.0/8` and `::1` |

When trusted, ADBoard reads `X-Forwarded-For`, `X-Real-IP`, `Forwarded`, `X-Forwarded-Proto`, `X-Forwarded-Host` and `X-Forwarded-Prefix`. `ADBOARD_PUBLIC_ORIGIN` always wins for the address, scheme and host. `ADBOARD_BASE_PATH` (or a trusted `X-Forwarded-Prefix`) is used for the login redirect and the cookie path.

Whole-app hosting under a sub-path (`example.com/adboard/`) is **not** supported: the exported UI and its `/api` calls are root-absolute. Give ADBoard its own (sub)domain.

What your proxy must forward:

```nginx
# nginx
location / {
  proxy_pass http://127.0.0.1:3848;
  proxy_http_version 1.1;
  proxy_set_header Upgrade $http_upgrade;
  proxy_set_header Connection "upgrade";
  proxy_set_header Host $host;
  proxy_set_header X-Real-IP $remote_addr;
  proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
  proxy_set_header X-Forwarded-Proto $scheme;
  proxy_buffering off;               # live video and Range downloads stream
  proxy_read_timeout 3600s;
}
```
```
# Caddy: headers and WebSockets are forwarded by default
adboard.example.com {
  reverse_proxy 127.0.0.1:3848
}
```
```yaml
# Traefik (dynamic config): forwarded headers are added by default; trust only your own entrypoint
http:
  routers: { adboard: { rule: "Host(`adboard.example.com`)", service: adboard, tls: {} } }
  services: { adboard: { loadBalancer: { servers: [{ url: "http://127.0.0.1:3848" }] } } }
```
Cloudflare Tunnel (`cloudflared`) runs on the ADBoard computer and sends `CF-Connecting-IP`, `X-Forwarded-For` and `X-Forwarded-Proto`. Use `ADBOARD_TRUST_PROXY=loopback` and `ADBOARD_PUBLIC_ORIGIN=https://adboard.example.com`.

Typical settings behind a proxy on the same computer:

```
ADBOARD_PUBLIC_ORIGIN=https://adboard.example.com
ADBOARD_TRUST_PROXY=loopback
ADBOARD_PASSWORD=choose-a-long-passphrase
```

## Skipping sign-in on the ADBoard computer

`ADBOARD_AUTH_BYPASS_LOCALHOST` skips sign-in for visits from the same computer, so opening `http://127.0.0.1:3848` or `http://localhost:3848` never asks. The settings, passkey management and the log stay usable there; the page shows "Local admin on this computer". A request counts as local only when **all** of these hold:

1. the TCP connection itself comes from `127.0.0.1`, `::1` or `::ffff:127.0.0.1` (not the first `X-Forwarded-For` entry);
2. none of `X-Forwarded-For`, `X-Real-IP`, `Forwarded`, `CF-Connecting-IP`, `X-Client-IP` (nor `X-Forwarded-Proto/Host/Prefix`, `CF-Ray`, `Via`) is present;
3. the `Host` is `localhost` or an IP address (or listed in `ADBOARD_ALLOWED_HOSTS`).

Default: **on**, except that it switches itself **off** when a public address or trusted proxy is configured (here or in the environment). Choosing **Always on** or **Always off** on the settings page, or setting `ADBOARD_AUTH_BYPASS_LOCALHOST=1` or `0`, always wins; the variable also locks the page's field.

> **Caution.** A proxy on the same computer that forwards *no* identifying header (a bare nginx `proxy_pass` with no `proxy_set_header`) looks exactly like a local visitor to ADBoard, so with the bypass on it would let the whole internet in. If you run a proxy on the ADBoard computer, either forward `X-Forwarded-For`/`X-Real-IP` as shown above or set `ADBOARD_AUTH_BYPASS_LOCALHOST=0`.

Changing the password from a local visit still asks for the current password.

## The sign-in log

**Settings → Sign-in log**, filterable by event, user name and address, 25 entries a page, newest first. It is the file `logs/auth.jsonl` (owner-only), one JSON object per line:

```json
{"ts":"2026-12-21T04:27:13.412Z","event":"login_failed","method":"password","username":"admin","client_ip":"203.0.113.9","socket_ip":"127.0.0.1","forwarded":"203.0.113.9","proxy_trusted":true,"user_agent":"Mozilla/5.0 …","reason":"wrong username or password"}
```

Events: `login_success`, `login_failed`, `logout`, `passkey_registered`, `passkey_removed`, `passkey_login_success`, `passkey_login_failed`, `password_changed`, `rate_limited`, `localhost_bypass`. `client_ip` is the address ADBoard acted on; `socket_ip` is who actually connected; `forwarded` is the header as received and `proxy_trusted` says whether it was believed. Passwords, hashes, session values and passkey data are never written. `localhost_bypass` is written once per address per window so a page of media requests is one line.

| Variable | Default | Meaning |
|---|---|---|
| `ADBOARD_AUTH_LOG_FILE` | `logs/auth.jsonl` in the data folder | Where the log goes |
| `ADBOARD_AUTH_LOG_MAX_MB` | `5` | Rotate at this size |
| `ADBOARD_AUTH_LOG_KEEP` | `5` | Files kept (`auth.jsonl`, `auth.1.jsonl`, …) |
| `ADBOARD_AUTH_LOG_BYPASS_WINDOW_SECS` | `600` | One `localhost_bypass` line per address per this many seconds |

## Verifying it yourself

Replace `HOST` with the ADBoard computer's LAN address (a request to it counts as remote) and use your own password.

```sh
# 1. Remote, signed out: pages redirect, data and media answer 401
curl -si http://HOST:3848/ | head -3                         # 302 → /login/?next=%2F
curl -s -o /dev/null -w '%{http_code}\n' http://HOST:3848/api/devices                    # 401
curl -s -o /dev/null -w '%{http_code}\n' 'http://HOST:3848/api/host/files/raw?path=x'    # 401

# 2. Direct from this computer: no sign-in
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:3848/api/bootstrap             # 200
curl -s http://127.0.0.1:3848/api/session                                                # "viaBypass":true

# 3. Same, with any forwarding header: sign-in required again
curl -s -o /dev/null -w '%{http_code}\n' -H 'X-Forwarded-For: 203.0.113.9' http://127.0.0.1:3848/api/bootstrap   # 401

# 4. Password sign-in and the log
curl -s -X POST -H 'Content-Type: application/json' -d '{"username":"admin","password":"wrong"}' http://HOST:3848/api/login
curl -s -c jar -X POST -H 'Content-Type: application/json' -d '{"username":"admin","password":"YOUR-PASSWORD"}' http://HOST:3848/api/login
tail -2 logs/auth.jsonl        # client_ip is HOST's address, socket_ip the same, proxy_trusted false

# 5. Passkeys: the options carry the RP ID and origin ADBoard will accept
curl -s -b jar -X POST -H 'Content-Type: application/json' -H "x-adboard-csrf: $(curl -s -b jar http://HOST:3848/api/session | python3 -c 'import sys,json;print(json.load(sys.stdin)["csrf"])')" -d '{}' https://adboard.example.com/api/account/passkeys/options | python3 -m json.tool | grep -E '"id"|"rp"'

# 6. Range requests on a file (recordings, downloads) with the session cookie
curl -si -b jar -H 'Range: bytes=10-19' 'http://HOST:3848/api/host/files/raw?path=Recordings/example.mp4' | head -8
# HTTP/1.1 206 Partial Content, content-range: bytes 10-19/…, accept-ranges: bytes
```

The same checks run as tests in `crates/adboard-agent/src/api/auth_tests.rs` (`cargo test -p adboard-agent auth_tests`), including a full passkey registration and sign-in with a software authenticator.

## Not covered

- Passkeys were exercised with Chromium's virtual authenticator and a software authenticator, not with a phone, Windows Hello, Touch ID or a hardware key.
- No real nginx, Caddy, Traefik or Cloudflare was in front during testing; the proxy behaviour is tested by sending the headers they send.
- One account only. Sessions do not survive a restart.
