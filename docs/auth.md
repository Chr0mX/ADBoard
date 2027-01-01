# Sign-in, users, groups and access: passwords, passkeys, two-step sign-in, proxies and the sign-in log

Back to the [README](../README.md). The set-up for publishing ADBoard (Nginx Proxy Manager, Cloudflare) is in [remote-access.md](./remote-access.md); this page is the reference for how sign-in decides who gets in.

## What protects what

- Once an account exists, **every page** of the web UI needs a signed-in browser. Without a session, a page request is answered with `302` to `/login/?next=<where you were>`. Scripts, styles and icons stay public (the login page needs them and they hold nothing about your phones).
- **Data routes never redirect.** `/api/*` and `/ws/*` answer `401` without credentials. They need the API token, which `GET /api/bootstrap` only hands to a signed-in browser (or a direct visit from the ADBoard computer, below).
- Read-only media downloads (`/api/host/files/raw`, `/api/device/pull`, `/api/apps/icon`) also accept the session cookie, so a plain `<video src>`, `<img src>` or download link works. Nothing that changes state accepts the cookie alone.
- Live phone video, audio and logcat are WebSockets and keep their token subprotocol. Sign-in adds no work to them: a media request costs one header check and, for the cookie route, a SHA-256 and a map lookup. The response bodies are never touched.
- No account yet: only the computer ADBoard runs on can use it. Another computer on the network is told to set a password on the ADBoard computer first (it gets no API token and cannot claim the first account), and requests through a proxy are refused, as before. Set `ADBOARD_ALLOW_OPEN_LAN=1` to keep the old open-network behaviour (the log warns when it is on). The Windows launcher binds all interfaces, which is now safe because of this rule.

## Passwords

Stored as an **Argon2id** hash (19 MiB, 2 passes, 1 lane) with the account in `config/auth.users.json`. Hashes written by older versions (PBKDF2) still work and are replaced by Argon2id the next time you sign in. Checks are constant-time. Passwords and session cookies are never written to a log. `ADBOARD_PASSWORD` sets the first password; `ADBOARD_RESET_PASSWORD=1` replaces a forgotten one.

`config/auth.json` is the account file of versions before users. It is read once, when `auth.users.json` does not exist yet, and never written again. An older version started on the same data therefore knows only the account and password from before the upgrade.

## Passkeys

**Settings → Security** adds, renames and removes passkeys. Sign-in offers "Sign in with a passkey" first and always shows the password form under it, so a missing device, a cancelled prompt or a passkey that fails never locks you out: the page says so and moves the cursor to the password field.

Browsers only offer passkeys on **https://** addresses (or `localhost`), and the address needs a **domain name**: plain `http://192.168.1.5:3848` cannot use passkeys. Behind a proxy, set the public address:

| Variable | Meaning |
|---|---|
| `ADBOARD_PUBLIC_ORIGIN` (or the settings page) | The address people type, e.g. `https://adboard.example.com`. Used for the passkey origin and RP ID, the `Secure` cookie flag and redirects, whatever the request headers say |
| `ADBOARD_WEBAUTHN_RP_ID` | Optional. Defaults to the host of the public origin. Use a parent domain (`example.com`) to share passkeys between subdomains. Changing it makes existing passkeys unusable |

Passkeys are stored in `config/auth.passkeys.json` (owner-only permissions). Each belongs to one account. With one account the passkey button needs no name; with several, you type your username first and then choose "Sign in with a passkey". An unknown name, a disabled account and an account with no passkey all answer the same way. Everyone manages their own passkeys under their name in the top bar (Settings is for Global Admins); a Global Admin can also revoke anyone's from **Users**.

## Two-step sign-in

Passkeys need https and a domain name. **Settings → Security → Set up two-step sign-in** (Standard Users: their name in the top bar) works on every address, also plain `http://192.168.1.5:3848`: after the password, ADBoard asks for a 6-digit code from an authenticator app (RFC 6238: SHA-1, 30 seconds). It is off until a person turns it on for their own account.

- **Turning it on** asks for the password, shows a QR code and the same key as text, and counts only after a code from the app has proved that the app has the key. Then ten **recovery codes** are shown once, to copy or save as a file. Each signs in once in place of an app code.
- **Signing in.** Password, then the code. The code step stays open for five minutes and ends if the password is changed or the account is disabled meanwhile. A passkey signs in without a code, as before. A one-time setup link asks for the code too, so it is no way around it.
- **A code counts once.** One step (30 seconds) of difference between the two clocks is accepted either way. The time step of each accepted code is remembered, also across a restart, and neither it nor an older one is accepted again.
- **Guessing** is held back by the same counts as passwords (below), and knowing the password does not clear them. On top of that an account takes at most 30 app codes a day without a good one in between; a recovery code still works then.
- **Turning it off**, and making new recovery codes (the old ones stop working), ask for the password. All of these need the session cookie, the page's `x-adboard-csrf` value and a same-origin request, like every other change to an account.
- **Phone and recovery codes lost?** A Global Admin turns it off for the person under **Users → Edit** (logged as `two_step_reset`). If it is the only Global Admin: a direct visit from the ADBoard computer needs no sign-in, and `ADBOARD_RESET_PASSWORD=1` with `ADBOARD_PASSWORD` sets the password again and turns two-step sign-in off for that account.

**On disk.** `config/auth.totp.json` holds each secret sealed with AES-256-GCM and bound to its account, the last used time step, and a SHA-256 of each unused recovery code. The key is in a file of its own, `config/auth.totp.key`; both are readable by the owner only. So a copy of the JSON file alone gives nobody a code, but somebody who can read the whole `config` folder has both. If the key is lost, recovery codes still work and app codes do not. If the file is damaged it is put aside (`auth.totp.json.unreadable`) and the accounts that had two-step sign-in **keep asking for a code**: `auth.users.json` remembers which ones they are, so losing the file never opens them.

## Users, groups and access

ADBoard has several accounts. An account is either a **Global Admin** (the server's owner: everything, every phone, every page) or a **Standard User** (only what they are given). The first account, the one that existed before, became a Global Admin when this version first started; nothing else about it changed, and its old file is left as it was.

**Who may do what** is set per person on **phones** and on **groups** of phones, at one of four levels:

| Level | What the person can do |
|---|---|
| **No Access** (the default) | Nothing. The phone is hidden: it is not in the lists, not in search, not in the live feed, and its id answers exactly like an id that does not exist |
| **View Only** | See the phone's status and details and watch its screen. No touch, typing, navigation, power, apps, screenshots or settings; every one of those is refused by the server, not just greyed out |
| **Control** | Everything View Only allows, plus touch, typing, clipboard, navigation, power, volume, launching and stopping apps, screenshots and screen recordings, and running existing macros on that phone. Not settings, installs, files, shell, names or groups |
| **Full Admin** (of that phone or group) | Everything Control allows, plus the phone's settings, name and notes, its groups, installs and uninstalls, clearing app data, files, shell, stream quality, virtual displays, and who else may use it |

*Full Admin* on a phone or group is not the same as being a Global Admin: it never opens Users, the sign-in log, Settings, Hosts, Storage or the other server-wide pages.

A group is also a tag: a phone can be in several, each with a name and a colour, and its badge shows wherever the phone is listed. Access can be given on a group (every phone in it) and on a single phone.

- **Which level wins.** A level set on a phone for a person beats everything else, even when it is lower (an explicit No Access hides a phone that a group would show). Otherwise the **highest** level among the groups containing the phone applies, and with none, No Access. The Users page shows each phone's effective level and where it came from ("Set on this phone", "From group Lab").
- **Virtual displays have their own access.** A [virtual display](virtual-display.md) is listed as one more phone and a person's level on it is set like a phone's; the level on its phone does not carry over, in either direction. Access to a display covers that screen: watching it, touching it, typing and opening apps on it. Whatever the phone itself has to do (power, settings, files, installs, stopping an app, any shell line, its log) needs the level on the phone. Closing a display and the list in Settings are Global Admin only.
- **Who manages access.** Global Admins make, rename, colour and delete groups, create people and change anyone's access. A phone's Full Admin edits that phone's name, notes, groups and access list; a group's Full Admin edits that group's name, colour, phones and access list. Nobody can give more than they hold, and nobody but a Global Admin can change a Global Admin.
- **Automation.** Standard Users run existing macros, and only on phones where they have Control. The macro library, shell scripts, schedules and queues (which run later with nobody present) are Global Admin only. A schedule can have a [web address](macros.md#when-something-happens) (`/hooks/macro/…`): it is outside the sign-in, holds a random 192-bit key of which ADBoard keeps a hash, starts that one schedule only, and wrong keys are slowed down like wrong passwords and written to the sign-in log.
- **Not shared with Standard Users.** The event history, notification settings and automatic actions, Hosts and wireless pairing, system storage and backup, the host Files folder, the sign-in log and the Settings pages. A Standard User can still fetch the screenshots and recordings of the phones they control.
- **Disabling, deleting and lowering take effect at once.** The person's sessions end, their live video, audio and event connections close within a moment, and a lowered level drops the connections that needed the old one. Nothing is cached in the browser that outlives it.
- **Lockout protection.** The last active Global Admin cannot be deleted, disabled or made a Standard User, by anyone, including themselves. `ADBOARD_RESET_PASSWORD=1` with `ADBOARD_PASSWORD` still recovers a forgotten admin password (it also re-activates that account, makes it a Global Admin and turns its two-step sign-in off).

**Adding people.** On **Users → Add user** give a username (unique, ignoring case), an optional display name and notes, a role, and either an initial password (optionally "choose your own at first sign-in") or a **one-time setup link**: you get a link such as `https://adboard.example.com/login/?setup=…` to send them; it works once and expires after 24 hours, and only a hash of it is kept. Editing a person covers their profile, role, enable/disable, password reset (which signs them out everywhere), passkeys, turning off their two-step sign-in, and delete. The table shows each person's last sign-in time and address.

**Every request is checked by the server.** Each browser gets its own API token, tied to its session and account; the shared server token is no longer given to browsers (it stays valid for ADBoard's own agents and scripts, so keep it secret). A route table classifies every API and WebSocket route as open, any signed-in person, a phone at a given level, or Global Admin only, and a test fails if a route is added without a class. A phone a person cannot see gets the same `404` as a phone that does not exist; a phone they can see but not operate gets a `403` that says what level they have and what is needed. These are JSON errors, never a redirect to the sign-in page. Permission lookups are a hash lookup on an in-memory snapshot (about a microsecond); streams are checked when they connect and again only when someone's access changes, so video is not slowed.

## Sessions and cookies

A signed-in browser gets the `adboard_session` cookie: **HttpOnly**, **SameSite=Lax**, and **Secure** when the visit came over https: through the public address (`ADBOARD_PUBLIC_ORIGIN` is https and the request used that address or came through a proxy), or a trusted proxy said `X-Forwarded-Proto: https`. A direct visit over plain http, for example from a LAN address, gets an ordinary cookie so it can still sign in. The server keeps only a SHA-256 of the cookie value. A session ends after 7 days without any use (`ADBOARD_SESSION_IDLE_HOURS`, default 168; using ADBoard keeps it alive) and after `ADBOARD_SESSION_TTL_HOURS` whatever happens. A browser tab that finds itself signed out keeps what is on screen and shows a "You were signed out" notice with a button to sign in again.

| Variable | Default | Meaning |
|---|---|---|
| `ADBOARD_SESSION_TTL_HOURS` | `720` (30 days) | The longest a session lasts, however much it is used |
| `ADBOARD_SESSION_IDLE_HOURS` | `168` (7 days) | A session nobody uses for this long ends |
| `ADBOARD_PERSIST_SESSIONS` | `1` | `0` keeps sessions in memory only: every restart signs everyone out, and a session file from before is removed |

The first two take whole hours from 1 to 8760 (a year); anything else is ignored and the default applies.

**A restart signs nobody out.** Sessions are saved in `config/auth.sessions.json` (owner-only): the SHA-256 of the cookie, the account, when it began and was last used, and a stamp of the account's password. There is no cookie or token in it, so the file signs nobody in. Signing out, "Sign out other browsers", disabling or deleting a person and every kind of password change write the file at once; the last-used times are written every five minutes and on a clean stop. When ADBoard starts it takes up a session only if it is within both time limits as they are set now, the account still exists and is active, and the password is still the one it was made under, so a password reset through `ADBOARD_RESET_PASSWORD` or a restored user file ends it too. A damaged file starts empty with a warning in the log. If the file cannot be written it is removed, because an old copy could bring back a session that was ended.

A page left open across a restart fetches a new API token by itself and goes on.

Sign out ends that browser. **Settings → Security → Sign out other browsers** ends the rest, and so does changing the password. Changes to the account (password, passkeys) also need the page's per-session `x-adboard-csrf` header and a same-origin `Origin`, so another website cannot make them for you.

## Brute-force protection

Five wrong passwords (or passkeys) within 15 minutes block that address (an IPv6 visitor counts by its /64), and that user name, for 30 s; names that are not accounts share one count, and behind a proxy ADBoard does not trust (every visitor then has the proxy's address) the address needs 100 failures before it is blocked, so a stranger cannot lock everyone out; every further failure doubles the wait, up to 15 min. Blocked requests get `429` with `Retry-After` and cost no password hashing. A good sign-in clears the user name's count. Everything is logged as `rate_limited`.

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

When trusted, ADBoard reads `X-Forwarded-For`, `X-Real-IP`, `Forwarded`, `X-Forwarded-Proto`, `X-Forwarded-Host` and `X-Forwarded-Prefix`. `ADBOARD_PUBLIC_ORIGIN` always wins for the address, scheme and host. `ADBOARD_BASE_PATH` (or a trusted `X-Forwarded-Prefix`) is used for the login redirect and the cookie path only; it does not make the UI itself work under a sub-path (next paragraph).

Whole-app hosting under a sub-path (`example.com/adboard/`) is **not** supported: the exported UI and its `/api` calls are root-absolute. Give ADBoard its own (sub)domain.

What your proxy must forward:

```nginx
# nginx
location / {
  proxy_pass http://127.0.0.1:3848;
  client_max_body_size 64m;          # the page uploads in 32 MB chunks; nginx's default of 1 MB would refuse them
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

Events: `login_success`, `login_failed`, `logout`, `passkey_registered`, `passkey_removed`, `passkey_login_success`, `passkey_login_failed`, `password_changed`, `code_asked` (the password was right, the code comes next), `code_failed`, `recovery_code_used`, `recovery_codes_renewed`, `two_step_enabled`, `two_step_disabled`, `rate_limited`, `localhost_bypass`, `settings_changed`, and the account events below. `client_ip` is the address ADBoard acted on; `socket_ip` is who actually connected; `forwarded` is the header as received and `proxy_trusted` says whether it was believed. Passwords, hashes, codes, session values and passkey data are never written. `localhost_bypass` is written once per address per window so a page of media requests is one line.

Account and access changes go in the same file and format, with two optional fields: `actor` (who did it) and `target` (the person, group or phone it was done to). Events: `user_created`, `user_updated`, `user_disabled`, `user_enabled`, `user_deleted`, `password_reset`, `passkey_revoked`, `two_step_reset`, `group_created`, `group_updated`, `group_deleted`, `phone_group_added`, `phone_group_removed`, `phone_updated`, `permission_granted`, `permission_changed`, `permission_revoked`. Two more record who changed or controlled something: `device_action` (a device command that is not a read, such as reboot, Force portrait on or off, delete, shell, text or a macro run, with the phone and what kind; paths and package names are kept, but never typed text, shell commands or clipboard) and `file_action` (push, pull, install, and Files-folder upload, download, delete and rename, with the phone or path, the size and whether it worked). A refused attempt is `access_denied` with the person, what they tried (`action`), the phone or page (`target`) and their address; repeats of the same attempt are written once a minute so a page that polls cannot fill the log. Only Global Admins see the log.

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

## Checking users and access by hand

Run these once after upgrading; each takes a minute. You need a Global Admin, and three test accounts you can sign in to in separate browsers or private windows: one with **View Only** on a phone, one with **Control**, one that is **Full Admin of one phone**. (Create them on **Users → Add user**, then **Phone access**.)

1. **View Only.** Sign in as the View Only person and open that phone: the picture plays smoothly and stays smooth for a few minutes, and a small "View only" label shows on it. Touch, drag, type, press Back/Home/Recent/Power and use Shot, Rec, APK, and the phone menu: nothing reaches the phone, and the controls are greyed. In the browser's network tab no `/api/input/*` request is sent; if you send one by hand (`curl -H "x-adboard-token: <their token>" -X POST …/api/input/tap -d '{"targetIds":["<id>"],…}'`) the answer is `403` with `"have":"view"`. Recorded videos and files are not part of a Standard User's access, so seeking in a file is a Global Admin check: open a recording in **Files** as a Global Admin and drag the slider (the file route answers `206` with the right `Content-Range`).
2. **Hidden phones.** As the Control person, the phone they have no access to is absent from the phone list, the count in the top bar, the group filter and the Manage targets. Open `/api/sessions/<its id>` and `/ws/devices/<its serial>/video` directly: both answer `404 No such phone`, exactly as for an id that never existed.
3. **Groups and overrides.** Put two phones in a group and give a person View Only on the group: both appear, read-only. Give the same person Control on one phone: that phone becomes controllable, the other stays View Only. Give them No Access on the other phone: it disappears although the group still includes it. In **Users → Phone access** each row says where its level came from.
4. **Taking access away while someone is connected.** With the View Only person watching, lower them to No Access, or disable them: the picture stops and the phone leaves their list within a second, and a disabled person is on the sign-in page within a few seconds. A person lowered from Control to View Only sees the label appear without reloading.
5. **Phone and group Full Admins are not Global Admins.** The Full Admin of one phone can open that phone's **Details and access** (rename, notes, groups, who may use it), Manage and Apps for that phone, but there is no **Users**, **Settings**, **Hosts**, **Storage** or **Events**, and `GET /api/users`, `POST /api/users` and `GET /api/auth/log` answer `403`.
6. **Nothing else changed.** Passkey sign-in still works (with several accounts you type the username first); the sign-in log shows real client addresses behind your proxy; the direct visit from the ADBoard computer still needs no sign-in and a proxied request is still asked to sign in; the theme looks the same in light and dark; live video starts as fast and plays as smoothly for a Global Admin as before.

## Not covered

- Passkeys were exercised with Chromium's virtual authenticator and a software authenticator, not with a phone, Windows Hello, Touch ID or a hardware key.
- No real nginx, Caddy, Traefik or Cloudflare was in front during testing; the proxy behaviour is tested by sending the headers they send.
- Two-step sign-in was checked against the RFC 6238 test values, through the routes and in Chromium with codes computed by the test; no authenticator app on a real phone was used.
- Real phones, a real remote ADBoard host over the mesh, and real passkey hardware were not available while this was built. Every rule was tested on the mock phone fleet (`cargo test -p adboard-agent users_tests`) and in Chromium at desktop and 390 px width with a Global Admin, a View Only, a Control and a phone-Full-Admin account.
- Phones that belong to another ADBoard host reach a person through the same checks, but only the local mock fleet exercised them.
