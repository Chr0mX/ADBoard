# Remote access (Nginx Proxy Manager + Cloudflare)

Back to the [README](../README.md).

ADBoard can be published on a hostname such as `adboard.example.com` behind Nginx Proxy Manager, with Cloudflare's proxy in front. The UI talks to the same origin and switches to `wss://` on HTTPS, so no URLs need changing.

**Create an account first.** Without one, ADBoard refuses to hand out its API token to any request that arrived through a proxy (it shows "Password required for remote access"). Anyone who reaches the site could otherwise control the phones, run ADB shell commands and browse host files.

- Open ADBoard on the host's own network (e.g. `http://127.0.0.1:3848`) and click **Set password** in the header, or start it once with `ADBOARD_PASSWORD` (username `admin`, or `ADBOARD_USERNAME`).
- Visitors through the proxy are sent to a sign-in page (passkey first if you registered one, username and password always). Sessions last 30 days (`ADBOARD_SESSION_TTL_HOURS`) in an HttpOnly, SameSite=Lax cookie that is `Secure` on https.
- Signed-in users change the password, add passkeys, turn on two-step sign-in (a code from an app after the password) and read the sign-in log in **Settings**. A password change needs the current password and signs out every other browser.
- Accounts are stored with Argon2id password hashes in `config\auth.users.json` in the [data folder](storage.md) (`ADBOARD_AUTH_FILE` moves the `auth.*` files together). There can be several accounts, each a Global Admin or a Standard User limited to the phones it is given: see [auth.md](auth.md#users-groups-and-access). `ADBOARD_PASSWORD` only sets the first password; to recover a forgotten one, start with `ADBOARD_PASSWORD=… ADBOARD_RESET_PASSWORD=1`.
- `ADBOARD_ALLOW_PROXY_WITHOUT_PASSWORD=1` skips all of this when Cloudflare Access already guards the hostname.

**Tell ADBoard about the proxy.** In **Settings → Access and proxy** enter the public address (`https://adboard.example.com`) and choose "A proxy on this computer" (or the proxy's address) under Trusted proxy, or set `ADBOARD_PUBLIC_ORIGIN` and `ADBOARD_TRUST_PROXY=loopback` in the environment (a variable locks that field on the page), so it logs real visitor addresses, marks cookies `Secure` and can offer passkeys. Forwarding headers are ignored unless you name the proxy. Everything about this, including nginx, Caddy, Traefik and Cloudflare Tunnel settings, is in [Sign-in](auth.md).

On Windows: `.\Start-ADBoard.ps1 -Bind 0.0.0.0 -Password '…'` sets the first password. Until the first password exists, only the ADBoard computer itself can use ADBoard; other computers on the network are asked to set a password there first (or set `ADBOARD_ALLOW_OPEN_LAN=1` to keep the old open behaviour).

**Nginx Proxy Manager** (proxy host):
- Scheme `http`, forward to the ADBoard host, port `3848`. Turn on **Websockets Support**.
- SSL: request a certificate (or use a Cloudflare Origin certificate) and turn on **Force SSL**.
- Advanced tab, so long-lived video sockets are not cut:
  ```nginx
  proxy_read_timeout 3600s;
  proxy_send_timeout 3600s;
  proxy_buffering off;
  client_max_body_size 64m;
  ```
- Use its own subdomain. Serving ADBoard under a path such as `example.com/adboard` is not supported.
- Also add `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, `proxy_set_header X-Real-IP $remote_addr;` and `proxy_set_header X-Forwarded-Proto $scheme;` (Nginx Proxy Manager adds them with **Websockets Support** and its standard options). Without a forwarding header, a proxy on the ADBoard computer looks like a local visitor; see the caution in [Sign-in](auth.md).

**Cloudflare:**
- SSL/TLS mode **Full (strict)**; Network → **WebSockets** on (default).
- Turn **Rocket Loader off** (it rewrites scripts).
- Leave caching at defaults: ADBoard sends `no-cache` for the page, `sw.js` and the manifest, `no-store` for `/api/*`, and long-lived `immutable` caching only for hashed `/_next/static/*` files.
- Bot Fight Mode or "I'm Under Attack" can challenge the app's background requests; skip them for this hostname or use Cloudflare Access.
- Cloudflare Free and Pro accept at most 100 MB per request. ADBoard sends files over 64 MB in 32 MB chunks, so APK installs and file pushes up to 256 MB still work.
- Optional: firewall port 3848 so only the Nginx Proxy Manager host can reach it.

ADBoard pings every WebSocket every 25 s, under Cloudflare's 100 s and nginx's default 60 s idle limits, so a still phone screen does not drop the video. The API token is not put in URLs by the page (browsers send it as a WebSocket subprotocol, servers as the `x-adboard-token` header), so it stays out of proxy and Cloudflare logs; a `?token=` in the query string is accepted only on `/ws` paths, for a client that can set neither. Remote agents can join a controller published this way with `ADBOARD_CONTROLLER_URL=wss://adboard.example.com/ws/agent` and the same `ADBOARD_TOKEN` on both sides. The agent token is full control, so ADBoard sends it over `ws://` or `http://` only to a private network address (10.x, 172.16-31.x, 192.168.x, 100.64-127.x, link-local, unique-local IPv6, `localhost`, single-label names, `.local`, `.lan`, `.internal`, `.home.arpa`, `.ts.net`); for anything else use `wss://`/`https://`, or set `ADBOARD_ALLOW_PLAINTEXT_MESH=1` if you accept sending it unencrypted. An agent's advertised HTTP address must be a plain http(s) address (no user name, path or query, no link-local or unspecified address) or it is ignored.
