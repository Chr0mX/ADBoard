//! API token and sign-in: token lookup from headers and the WebSocket subprotocol, the per-request auth context
//! (who is calling, from where, signed in or direct-local), the gate for pages and media, the origin/CSRF checks,
//! and the login, logout, session and password routes. Passkeys and the auth log are in `account.rs`.
use super::*;
use crate::auth_log::{self, Entry};
use crate::proxy::{self, ClientInfo};
use crate::principal::{Principal, UserRef};
use crate::users::{Role, User};
use crate::web_auth::{Login, SessionView};
use axum::extract::ConnectInfo;
use std::net::SocketAddr;

/// Browsers cannot set headers on a WebSocket, so the UI offers the token as a
/// subprotocol (`adboard-token.<hex>`) instead of `?token=`, which proxies and
/// Cloudflare would log. The server answers with the plain `adboard` protocol.
pub const WS_PROTOCOL: &str = "adboard";
/// Accepted from UIs built before the ADBoard rename (tabs left open).
pub(super) const LEGACY_WS_PROTOCOL: &str = "rasiel";
pub(super) const WS_TOKEN_PROTOCOL_PREFIXES: [&str; 2] = ["adboard-token.", "rasiel-token."];

pub(super) fn token_from_ws_protocol(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .find_map(|item| {
            let item = item.trim();
            let hex = WS_TOKEN_PROTOCOL_PREFIXES
                .iter()
                .find_map(|prefix| item.strip_prefix(prefix))?;
            if hex.len() % 2 != 0 {
                return None;
            }
            let bytes: Option<Vec<u8>> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                .collect();
            String::from_utf8(bytes?).ok().filter(|t| !t.is_empty())
        })
}

pub(super) fn token_from_request(headers: &HeaderMap, uri: &axum::http::Uri) -> Option<String> {
    if let Some(token) = token_from_ws_protocol(headers) {
        return Some(token);
    }
    if let Some(value) = headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(value.to_string());
    }
    // The page never sends it (WebSockets carry the token as a subprotocol, requests as a header). It is accepted on
    // the WebSocket paths only, for a client that can set neither, and never on a URL a proxy would log with the page.
    if !uri.path().starts_with("/ws") {
        return None;
    }
    uri.query().and_then(|q| {
        q.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            if key == "token" {
                let decoded = percent_decode(value);
                if decoded.is_empty() {
                    None
                } else {
                    Some(decoded)
                }
            } else {
                None
            }
        })
    })
}

pub(super) fn origin_allowed_for_bootstrap(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // Same-origin navigations and non-browser clients omit Origin.
        return true;
    };
    if origin_matches_host(origin, headers) {
        return true;
    }
    allowed_dev_origins()
        .iter()
        .any(|allowed| allowed.as_bytes() == origin.as_bytes())
}

/// The host name from a `Host` header value, without the port or brackets.
pub(crate) fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !name.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => {
            name
        }
        _ => host,
    }
}

/// True when the `Host` header is `localhost`, an IP address, or listed in
/// `ADBOARD_ALLOWED_HOSTS`. Rebinding attacks send a domain name here. A
/// request with no `Host` at all names no domain, and browsers always send
/// one, so that is allowed; an unreadable `Host` is not.
pub(crate) fn host_is_direct(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(header::HOST) else {
        return true;
    };
    let Ok(host) = value.to_str() else {
        return false;
    };
    let name = host_name(host.trim());
    if name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    crate::env::var("ALLOWED_HOSTS")
        .map(|list| {
            list.split(',')
                .any(|allowed| allowed.trim().eq_ignore_ascii_case(name))
        })
        .unwrap_or(false)
}

pub(super) fn origin_matches_host(origin: &str, headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Ok(url) = origin.parse::<axum::http::Uri>() else {
        return false;
    };
    let Some(origin_host) = url.host() else {
        return false;
    };
    let origin_authority = match url.port_u16() {
        Some(port) => format!("{origin_host}:{port}"),
        None => origin_host.to_string(),
    };
    origin_authority.eq_ignore_ascii_case(host) || origin_host.eq_ignore_ascii_case(host)
}

/// Compare the token a request carries with the real one without stopping at
/// the first difference, so the time taken does not hint at how much matched.
pub(crate) fn tokens_match(provided: &str, expected: &str) -> bool {
    let (a, b) = (provided.as_bytes(), expected.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u32;
    for i in 0..a.len().max(b.len()) {
        diff |= u32::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Who is calling, worked out once per request by [`auth_context`].
#[derive(Clone, Debug)]
pub(crate) struct RequestAuth {
    pub client: ClientInfo,
    /// A direct visit from this computer (see `ProxyConfig::is_direct_loopback`).
    pub bypass: bool,
    /// The cookie session of an account that is still active. Ignored on a direct local visit.
    pub session: Option<SessionView>,
    /// The account behind the cookie, or the local admin; `None` means signed out.
    pub principal: Option<Principal>,
}

impl RequestAuth {
    pub fn signed_in(&self) -> bool {
        self.principal.is_some()
    }
}

/// Resolve the client, the localhost bypass and the session cookie, and note the bypass in the audit log.
/// Never touches the body, so streaming responses and uploads pass through unchanged.
pub(super) async fn auth_context(
    Extension(auth): Extension<Arc<WebAuth>>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let headers = request.headers();
    let proxy = auth.proxy();
    let client = proxy.resolve(peer, headers);
    let bypass = proxy.is_direct_loopback(peer, headers);
    // A direct visit from the ADBoard computer is the local admin whatever cookie the browser holds.
    let session = if bypass || !headers.contains_key(header::COOKIE) { None } else { auth.session_lookup(headers) };
    let user = session.as_ref().and_then(|s| auth.user_ref(&s.user_id));
    let (session, principal) = match (session, user, bypass) {
        (_, _, true) => (None, auth.password_required().then_some(Principal::LocalAdmin)),
        (Some(session), Some(user), false) => (Some(session), Some(Principal::User(user))),
        _ => (None, None),
    };
    if bypass && auth.password_required() && !path_is_static_asset(request.uri().path()) {
        let username = auth.users().primary_admin().map(|u| u.username).unwrap_or_default();
        auth.log.record_bypass(
            Entry::new(auth_log::LOCALHOST_BYPASS, "localhost_bypass", &username, &client)
                .agent(headers)
                .why("direct request from this computer"),
        );
    }
    request.extensions_mut().insert(RequestAuth { client, bypass, session, principal });
    next.run(request).await
}

fn path_is_static_asset(path: &str) -> bool {
    !path.starts_with("/api/") && !path.starts_with("/ws") && !path_is_page(path)
}

/// An HTML page of the exported UI: a folder URL, `.html`, or a name without an extension.
pub(super) fn path_is_page(path: &str) -> bool {
    if path.starts_with("/_next/") || path.starts_with("/api/") || path.starts_with("/ws") {
        return false;
    }
    let last = path.rsplit('/').next().unwrap_or("");
    last.is_empty() || last.ends_with(".html") || !last.contains('.')
}

fn page_is_public(path: &str) -> bool {
    matches!(path.trim_end_matches('/'), "/login" | "/login.html" | "/login/index.html")
}

fn is_media_get(method: &Method, path: &str) -> bool {
    method == Method::GET && matches!(path, "/api/host/files/raw" | "/api/device/pull" | "/api/apps/icon")
}

fn login_redirect(ra: &RequestAuth, uri: &axum::http::Uri) -> Response {
    let base = &ra.client.base_path;
    let target = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
    let mut location = format!("{base}/login/");
    if let Some(next) = proxy::safe_next(target) {
        location.push_str("?next=");
        location.push_str(&percent_encode(&next));
    }
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store")
        .body(axum::body::Body::empty())
        .expect("redirect")
}

pub(crate) fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The gate for everything that is not a page or an open sign-in route. It works out **who** is calling: the shared
/// server token is the Server principal, a browser's own token is its user, and a plain media link falls back to the
/// cookie. The principal is stored with the request for the handlers.
pub(super) async fn require_api_token(
    State(state): State<AppState>,
    Extension(auth): Extension<Arc<WebAuth>>,
    mut request: Request,
    next: Next,
) -> Result<Response, Response> {
    let path = request.uri().path().to_string();
    let ra = request.extensions().get::<RequestAuth>().cloned();
    if path_is_open(&path) {
        return Ok(next.run(request).await);
    }
    if path_is_static_ui(&path) {
        // Pages (not scripts, styles or icons) need a sign-in once an account exists. Browsers are sent to the
        // login page; nothing about the phones is in the page itself.
        let page = path_is_page(&path) && !page_is_public(&path);
        let readable = matches!(*request.method(), Method::GET | Method::HEAD);
        if let (true, true, true, Some(ra)) = (page, readable, auth.password_required(), ra.as_ref()) {
            if !ra.signed_in() {
                return Ok(login_redirect(ra, request.uri()));
            }
        }
        return Ok(next.run(request).await);
    }
    // A page on another site can open a WebSocket to this address from the browser; it cannot know a token, but a socket
    // from a foreign origin is refused up front anyway. (Agents and scripts send no Origin header.)
    if (path == "/ws" || path.starts_with("/ws/")) && path != "/ws/agent" {
        if let Some(ra) = ra.as_ref() {
            if request.headers().contains_key(header::ORIGIN) && !same_origin_ok(&auth, ra, request.headers()) {
                return Err(auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard."));
            }
        }
    }
    let provided = token_from_request(request.headers(), request.uri());
    let principal = match provided {
        // An agent also accepts the controller it follows: that controller proxies commands with its own token.
        Some(token) if tokens_match(&token, state.api_token()) || state.node().is_uplink_token(&token) => Some(Principal::Server),
        Some(token) => auth.token_principal(&token),
        None => None,
    }
    // Plain <video>/<img>/download links cannot carry the token header: a signed-in browser's cookie is enough
    // for these read-only media routes. Everything else still needs the token.
    .or_else(|| {
        // A page on another site (or another origin on the same domain) must not borrow the cookie or the local visit
        // to load these: browsers say who asked in Sec-Fetch-Site; a request that never says is not from a browser page.
        let from_here = request
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            .is_none_or(|site| matches!(site, "same-origin" | "none"));
        if from_here && is_media_get(request.method(), &path) {
            ra.as_ref().and_then(|ra| ra.principal.clone())
        } else {
            None
        }
    });
    match principal {
        Some(principal) => {
            request.extensions_mut().insert(principal);
            Ok(next.run(request).await)
        }
        None => Err(StatusCode::UNAUTHORIZED.into_response()),
    }
}

pub(super) const LOCAL_SETUP_REQUIRED: &str = "ADBoard has no password yet, so only the computer it runs on may use it. Open ADBoard on that computer and set a password, or start it with ADBOARD_PASSWORD. (ADBOARD_ALLOW_OPEN_LAN=1 keeps the old open-network behaviour.)";

pub(super) const PROXY_NEEDS_PASSWORD: &str = "ADBoard is being reached through a reverse proxy without a password. Set ADBOARD_PASSWORD on the ADBoard host (or ADBOARD_ALLOW_PROXY_WITHOUT_PASSWORD=1 if Cloudflare Access or similar already protects it).";

pub(super) fn auth_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// 429 with Retry-After.
pub(super) fn too_many(retry_after: u64) -> Response {
    let mut response = auth_error(
        StatusCode::TOO_MANY_REQUESTS,
        &format!("Too many attempts. Try again in {retry_after} s."),
    );
    if let Ok(value) = HeaderValue::from_str(&retry_after.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// Who a failed sign-in is held against: the visitor's address and the account name.
/// * Behind a proxy ADBoard does not trust, every visitor has the proxy's address, so that key is the shared kind
///   (it takes many failures to block; see `rate_limit.rs`), and the per-account key does the real work.
/// * An IPv6 visitor is counted by its /64, since a host owns the whole prefix and could rotate inside it.
/// * Names that are not accounts share one key, so made-up names cannot fill the table.
pub(super) fn rate_keys(auth: &WebAuth, ra: &RequestAuth, username: &str) -> [String; 2] {
    let name = username.trim().to_lowercase();
    let known = auth.users().find(&name).is_some();
    [ip_key(ra), format!("user:{}", if known { name.as_str() } else { "?" })]
}

pub(super) fn ip_key(ra: &RequestAuth) -> String {
    let ip = match ra.client.client_ip {
        Some(std::net::IpAddr::V6(v6)) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
        _ => ra.client.ip_text(),
    };
    if ra.client.forwarded_present && !ra.client.proxy_trusted {
        format!("proxy:{ip}")
    } else {
        format!("ip:{ip}")
    }
}

pub(super) fn blocked(auth: &WebAuth, keys: &[String]) -> Option<u64> {
    keys.iter().filter_map(|key| auth.limiter.check(key).retry_after_secs()).max()
}

/// Same-origin check for state-changing requests. Browsers always send `Origin` on a POST/PATCH/DELETE, so a cross-site page
/// is refused; a client that sends neither `Origin` nor `Sec-Fetch-Site` is not a browser and is let through.
pub(super) fn same_origin_ok(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap) -> bool {
    match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(origin) => {
            origin.eq_ignore_ascii_case(&auth.proxy().origin_for(&ra.client))
                || origin_allowed_for_bootstrap(headers)
        }
        None => match headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            None | Some("same-origin") | Some("none") => true,
            Some(_) => false,
        },
    }
}

/// `Secure` when the visitor reached ADBoard over https (the public address, or a trusted proxy's word). A direct
/// visit over plain http, for example from a LAN address, gets an ordinary cookie so it can still sign in.
pub(super) fn secure_cookies(_auth: &WebAuth, ra: &RequestAuth) -> bool {
    ra.client.https
}

pub(super) fn with_session_cookie(auth: &WebAuth, ra: &RequestAuth, id: &str, mut response: Response) -> Response {
    response.headers_mut().insert(
        header::SET_COOKIE,
        web_auth::session_set_cookie(id, secure_cookies(auth, ra), &ra.client.base_path, auth.session_ttl()),
    );
    response
}

/// The signed-in party behind an account route.
pub(super) enum Actor {
    Session(SessionView, Arc<UserRef>),
    /// Direct visit from this computer.
    Local,
}

impl Actor {
    /// Key that ties a passkey ceremony to the browser that started it.
    pub fn owner(&self) -> String {
        match self {
            Actor::Session(view, _) => view.key.clone(),
            Actor::Local => "local".into(),
        }
    }

    pub fn csrf(&self) -> String {
        match self {
            Actor::Session(view, _) => view.csrf.clone(),
            Actor::Local => "local".into(),
        }
    }

    pub fn principal(&self) -> Principal {
        match self {
            Actor::Session(_, user) => Principal::User(Arc::clone(user)),
            Actor::Local => Principal::LocalAdmin,
        }
    }

    pub fn is_global_admin(&self) -> bool {
        self.principal().is_global_admin()
    }
}

/// The account an actor's own-account actions apply to: their own, or (a direct local visit) the first Global Admin.
pub(super) fn acting_user(auth: &WebAuth, actor: &Actor) -> Option<User> {
    match actor {
        Actor::Session(_, user) => auth.users().get(&user.id),
        Actor::Local => auth.users().primary_admin(),
    }
}

/// Signed in (cookie, or direct local visit); for changes also a same-origin request carrying the CSRF header.
pub(super) fn require_actor(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap, change: bool) -> Result<Actor, Response> {
    let actor = match (&ra.session, &ra.principal) {
        (Some(view), Some(Principal::User(user))) => Actor::Session(view.clone(), Arc::clone(user)),
        (None, Some(Principal::LocalAdmin)) => Actor::Local,
        _ => return Err(auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.")),
    };
    if change {
        if !same_origin_ok(auth, ra, headers) {
            return Err(auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard."));
        }
        let sent = headers.get("x-adboard-csrf").and_then(|v| v.to_str().ok()).unwrap_or("");
        if sent.is_empty() || !tokens_match(sent, &actor.csrf()) {
            return Err(auth_error(StatusCode::FORBIDDEN, "Reload the page and try again (security token missing)."));
        }
    }
    Ok(actor)
}

/// Like [`require_actor`], and the actor must be a Global Admin (or the local admin).
pub(super) fn require_admin(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap, change: bool) -> Result<Actor, Response> {
    let actor = require_actor(auth, ra, headers, change)?;
    if !actor.is_global_admin() {
        return Err(auth_error(StatusCode::FORBIDDEN, "This needs a Global Admin."));
    }
    Ok(actor)
}

/// Re-ask for the password before a sensitive change: rate-limited, logged, and the same for every kind of visitor.
/// A direct local visit proves the first Global Admin's password.
pub(super) async fn verify_current_password(
    auth: &Arc<WebAuth>,
    ra: &RequestAuth,
    headers: &HeaderMap,
    account: &User,
    password: &str,
    what: &str,
) -> Result<(), Response> {
    let keys = rate_keys(auth, ra, &account.username);
    if let Some(wait) = blocked(auth, &keys) {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "password", &account.username, &ra.client)
                .agent(headers)
                .why(what),
        );
        return Err(too_many(wait));
    }
    if !auth.verify_user_password(&account.id, password).await {
        for key in &keys {
            auth.limiter.failure(key);
        }
        auth.log.record(
            Entry::new(auth_log::LOGIN_FAILED, "password", &account.username, &ra.client)
                .agent(headers)
                .why(&format!("wrong current password ({what})")),
        );
        return Err(auth_error(StatusCode::UNAUTHORIZED, "Current password is wrong."));
    }
    auth.limiter.success(&keys[1]);
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapBody {
    token: String,
}

pub(super) async fn bootstrap(
    State(state): State<AppState>,
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if !origin_allowed_for_bootstrap(&headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if auth.password_required() {
        // Accounts exist: every browser gets its own token, tied to its session and user. The shared server token is
        // never handed out.
        let token = match (&ra.principal, &ra.session) {
            (Some(Principal::LocalAdmin), _) => auth.issue_token_for_local_admin(),
            (Some(Principal::User(user)), Some(session)) => {
                if auth.users().get(&user.id).is_some_and(|u| u.must_change_password) {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(serde_json::json!({ "error": "Choose a new password first.", "mustChangePassword": true })),
                    )
                        .into_response();
                }
                auth.issue_token_for_user(&user.id, &session.key)
            }
            _ => return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard."),
        };
        return Json(BootstrapBody { token }).into_response();
    } else if auth.open_lan_blocked(ra.client.socket_ip) {
        // No password yet: the API token is full control, so only this computer may have it.
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": LOCAL_SETUP_REQUIRED, "localSetupRequired": true })),
        )
            .into_response();
    } else if auth.proxy_blocked(&headers) {
        return auth_error(StatusCode::FORBIDDEN, PROXY_NEEDS_PASSWORD);
    } else if !host_is_direct(&headers) {
        // DNS rebinding: a page on another domain can point its name at this
        // agent and read the token here. Without a password, only addresses
        // and names listed in ADBOARD_ALLOWED_HOSTS may read it.
        return auth_error(
            StatusCode::FORBIDDEN,
            "Use this computer's IP address, or add the name to ADBOARD_ALLOWED_HOSTS.",
        );
    }
    // No accounts yet: ADBoard is open on the LAN, as it always was.
    Json(BootstrapBody { token: state.api_token().to_string() }).into_response()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionBody {
    auth_required: bool,
    authenticated: bool,
    proxy_blocked: bool,
    /// Signed-in username (only when authenticated).
    username: Option<String>,
    display_name: Option<String>,
    /// `global_admin` or `standard` (a direct local visit is a Global Admin).
    role: Option<Role>,
    is_global_admin: bool,
    /// The account must choose a new password before anything else.
    must_change_password: bool,
    /// No account yet and this is a direct LAN request: the UI may offer "Set password".
    can_set_password: bool,
    /// No account yet and this visitor is not on the ADBoard computer: the first password must be set there.
    local_setup_required: bool,
    /// Signed in only because this is a direct visit from the ADBoard computer.
    via_bypass: bool,
    /// `password` or `passkey` for a cookie session, `localhost_bypass` for a direct visit.
    method: Option<&'static str>,
    /// Send back in `x-adboard-csrf` on account changes (only when authenticated).
    csrf: Option<String>,
    /// A passkey is registered, so the login page can offer it.
    passkey_available: bool,
    /// Only one account exists, so sign-in needs no user name for a passkey.
    single_account: bool,
    /// What this person may open: who sees the Users, Groups and sign-in log pages.
    capabilities: Capabilities,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    manage_users: bool,
    view_audit_log: bool,
    manage_settings: bool,
    /// Global Admin, or Full Admin on at least one group.
    manage_groups: bool,
    /// Global Admin, or Full Admin on at least one phone or group (so they get the access screens).
    administers_phones: bool,
}

pub(super) async fn session_status(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Json<SessionBody> {
    let auth_required = auth.password_required();
    let authenticated = auth_required && ra.signed_in();
    let account = match &ra.principal {
        Some(Principal::User(user)) => auth.users().get(&user.id),
        Some(Principal::LocalAdmin) => auth.users().primary_admin(),
        _ => None,
    };
    let (method, csrf) = match (&ra.session, authenticated) {
        (Some(view), true) => (Some(view.method), Some(view.csrf.clone())),
        (None, true) => (Some("localhost_bypass"), Some("local".to_string())),
        _ => (None, None),
    };
    let via_bypass = authenticated && ra.session.is_none();
    Json(SessionBody {
        auth_required,
        authenticated,
        proxy_blocked: auth.proxy_blocked(&headers),
        username: if authenticated { account.as_ref().map(|u| u.username.clone()) } else { None },
        display_name: if authenticated { account.as_ref().map(|u| u.label().to_string()) } else { None },
        role: if authenticated { Some(if via_bypass { Role::GlobalAdmin } else { account.as_ref().map(|u| u.role).unwrap_or_default() }) } else { None },
        is_global_admin: authenticated && ra.principal.as_ref().is_some_and(Principal::is_global_admin),
        must_change_password: authenticated && !via_bypass && account.as_ref().is_some_and(|u| u.must_change_password),
        can_set_password: !auth_required && !web_auth::is_proxied(&headers) && !auth.open_lan_blocked(ra.client.socket_ip),
        local_setup_required: auth.open_lan_blocked(ra.client.socket_ip),
        via_bypass,
        method,
        csrf,
        passkey_available: auth_required && !auth.passkeys.users_with_passkeys().is_empty(),
        single_account: auth.users().list().len() == 1,
        capabilities: {
            let admin = authenticated && ra.principal.as_ref().is_some_and(Principal::is_global_admin);
            let snap = auth.access.snapshot();
            let user = match &ra.principal {
                Some(Principal::User(u)) if authenticated => Some(u.id.clone()),
                _ => None,
            };
            Capabilities {
                manage_users: admin,
                view_audit_log: admin,
                manage_settings: admin,
                manage_groups: admin || user.as_deref().is_some_and(|id| snap.manages_any_group(id)),
                administers_phones: admin || user.as_deref().is_some_and(|id| snap.admins_any(id)),
            }
        },
    })
}

#[derive(serde::Deserialize)]
pub(super) struct LoginBody {
    #[serde(default)]
    username: Option<String>,
    password: String,
}

/// The sign-in response: where the session stands, and whether the person must pick a new password first.
pub(super) fn signed_in_response(auth: &WebAuth, ra: &RequestAuth, user: &User, method: &'static str, extra: serde_json::Value) -> Response {
    let (id, csrf) = auth.create_session_for(&user.id, method);
    auth.users().record_login(&user.id, &ra.client.ip_text());
    let mut body = serde_json::json!({
        "ok": true,
        "csrf": csrf,
        "mustChangePassword": user.must_change_password,
        "role": user.role,
    });
    if let (Some(map), Some(more)) = (body.as_object_mut(), extra.as_object()) {
        map.extend(more.clone());
    }
    with_session_cookie(auth, ra, &id, Json(body).into_response())
}

pub(super) async fn login(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if !auth.password_required() {
        return auth_error(StatusCode::BAD_REQUEST, "No password is configured on this ADBoard host.");
    }
    let only = auth.users().list();
    let username = body
        .username
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .map(str::to_string)
        // A single-account install has always signed in as "admin" by default; keep that working.
        .unwrap_or_else(|| if only.len() == 1 { only[0].username.clone() } else { web_auth::DEFAULT_USERNAME.to_string() });
    let keys = rate_keys(&auth, &ra, &username);
    // Before any hashing: a blocked guesser costs nothing.
    if let Some(wait) = blocked(&auth, &keys) {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "password", &username, &ra.client)
                .agent(&headers)
                .why(&format!("blocked for another {wait} s")),
        );
        return too_many(wait);
    }
    match auth.authenticate(&username, &body.password).await {
        Login::Ok(user) if auth.needs_code(&user) => ask_for_code(&auth, &ra, &headers, &user, "the password was right"),
        Login::Ok(user) => {
            auth.limiter.success(&keys[1]);
            auth.log.record(Entry::new(auth_log::LOGIN_SUCCESS, "password", &user.username, &ra.client).agent(&headers));
            signed_in_response(&auth, &ra, &user, "password", serde_json::Value::Null)
        }
        outcome => {
            for key in &keys {
                auth.limiter.failure(key);
            }
            let reason = if matches!(outcome, Login::Disabled) { "account is disabled" } else { "wrong username or password" };
            auth.log.record(Entry::new(auth_log::LOGIN_FAILED, "password", &username, &ra.client).agent(&headers).why(reason));
            warn!(proxied = ra.client.forwarded_present, "failed sign-in");
            // The person is only ever told "wrong username or password", whichever it was.
            auth_error(StatusCode::UNAUTHORIZED, "Wrong username or password.")
        }
    }
}

/// Two-step sign-in, first half: nobody is signed in yet, and failures so far still count (somebody who knows the
/// password must not clear them between guesses at the code).
fn ask_for_code(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap, user: &User, why: &str) -> Response {
    auth.log.record(Entry::new(auth_log::CODE_ASKED, "password", &user.username, &ra.client).agent(headers).why(why));
    let challenge = auth.totp.start_challenge(&user.id, &user.password_stamp());
    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "error": "Enter the code from your authenticator app.",
            "codeRequired": true,
            "challenge": challenge,
            "expiresIn": crate::totp::CHALLENGE_TTL.as_secs(),
        })),
    )
        .into_response()
}

/// Codes tried for one account since the last good one, per day. The failure count alone would let somebody who has the
/// password try a few hundred a day; recovery codes are far too long to guess and are not held back.
const CODES_PER_DAY: u32 = 30;

#[derive(serde::Deserialize)]
pub(super) struct LoginCodeBody {
    challenge: String,
    code: String,
}

/// Two-step sign-in, second half: the code from the app, or a recovery code.
pub(super) async fn login_code(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<LoginCodeBody>,
) -> Response {
    use crate::totp::Check;
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    // The account may have been disabled, or its password changed, while the person looked for the phone.
    let user = auth
        .totp
        .challenge(&body.challenge)
        .and_then(|(id, stamp)| auth.users().get(&id).filter(|u| u.is_active() && u.password_stamp() == stamp && auth.needs_code(u)));
    let Some(user) = user else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "This sign-in took too long. Enter your password again.", "expired": true })),
        )
            .into_response();
    };
    let keys = rate_keys(&auth, &ra, &user.username);
    let day_key = format!("code:{}", user.id);
    let wait = blocked(&auth, &keys).or_else(|| {
        crate::totp::is_app_code(&body.code)
            .then(|| auth.limiter.burst(&day_key, CODES_PER_DAY, std::time::Duration::from_secs(24 * 3600)).retry_after_secs())
            .flatten()
    });
    if let Some(wait) = wait {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "code", &user.username, &ra.client)
                .agent(&headers)
                .why(&format!("blocked for another {wait} s")),
        );
        return too_many(wait);
    }
    let check = auth.totp.verify(&user.id, &body.code);
    let refusal = match check {
        Check::Code | Check::Recovery(_) => None,
        Check::Reused => Some(("a code that was already used", "That code was already used. Wait for the next one.")),
        Check::Wrong => Some(("wrong code", "That code is not right. Type the one your app shows now, or a recovery code.")),
    };
    if let Some((reason, message)) = refusal {
        for key in &keys {
            auth.limiter.failure(key);
        }
        auth.log.record(Entry::new(auth_log::CODE_FAILED, "code", &user.username, &ra.client).agent(&headers).why(reason));
        return auth_error(StatusCode::UNAUTHORIZED, message);
    }
    auth.totp.end_challenge(&body.challenge);
    auth.limiter.success(&keys[1]);
    auth.limiter.forget_burst(&day_key);
    let extra = if let Check::Recovery(left) = check {
        auth.log.record(
            Entry::new(auth_log::RECOVERY_CODE_USED, "code", &user.username, &ra.client).agent(&headers).why(&format!("{left} left")),
        );
        serde_json::json!({ "recoveryCodesLeft": left })
    } else {
        serde_json::Value::Null
    };
    auth.log.record(Entry::new(auth_log::LOGIN_SUCCESS, "password", &user.username, &ra.client).agent(&headers).why("password and code"));
    signed_in_response(&auth, &ra, &user, "password", extra)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SetupBody {
    token: String,
    password: String,
}

/// A new user opens their one-time setup link and chooses a password.
pub(super) async fn login_setup(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<SetupBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    let ip_key = ip_key(&ra);
    if let Some(wait) = blocked(&auth, std::slice::from_ref(&ip_key)) {
        return too_many(wait);
    }
    let Some(user) = auth.users().find_by_setup_token(body.token.trim()) else {
        auth.limiter.failure(&ip_key);
        auth.log.record(Entry::new(auth_log::LOGIN_FAILED, "password", "", &ra.client).agent(&headers).why("setup link is not valid"));
        return auth_error(StatusCode::UNAUTHORIZED, "This setup link is not valid any more. Ask an admin for a new one.");
    };
    let user = match auth.users().set_password(&user.id, &body.password, false) {
        Ok(user) => user,
        Err(message) => return auth_error(StatusCode::BAD_REQUEST, &message),
    };
    // Whoever was signed in with an earlier password is signed out.
    auth.end_sessions_of(&user.id);
    if auth.needs_code(&user) {
        return ask_for_code(&auth, &ra, &headers, &user, "chose a password from a setup link");
    }
    auth.log.record(Entry::new(auth_log::LOGIN_SUCCESS, "password", &user.username, &ra.client).agent(&headers).why("chose a password from a setup link"));
    signed_in_response(&auth, &ra, &user, "password", serde_json::Value::Null)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChangePasswordBody {
    #[serde(default)]
    current_password: String,
    #[serde(default)]
    username: Option<String>,
    new_password: String,
}

/// Change your own password (signed in, with the current password), or set the first one from a direct LAN request.
/// Ends your other sessions; other people's are not touched.
pub(super) async fn change_password(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if !auth.password_required() {
        if web_auth::is_proxied(&headers) {
            return auth_error(
                StatusCode::FORBIDDEN,
                "Set the first password on the ADBoard host's network, or with ADBOARD_PASSWORD.",
            );
        }
        if auth.open_lan_blocked(ra.client.socket_ip) {
            return auth_error(StatusCode::FORBIDDEN, LOCAL_SETUP_REQUIRED);
        }
        let username = body.username.as_deref().filter(|u| !u.trim().is_empty()).unwrap_or(web_auth::DEFAULT_USERNAME).to_string();
        let user = match auth.set_credentials(&username, &body.new_password) {
            Ok(user) => user,
            Err(message) => return auth_error(StatusCode::BAD_REQUEST, &message),
        };
        info!(username = %user.username, "ADBoard first account created");
        auth.log.record(Entry::new(auth_log::PASSWORD_CHANGED, "password", &user.username, &ra.client).agent(&headers).why("first account created"));
        return signed_in_response(&auth, &ra, &user, "password", serde_json::json!({ "username": user.username }));
    }
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    if let Err(denied) = verify_current_password(&auth, &ra, &headers, &account, &body.current_password, "password change").await {
        return denied;
    }
    if let Some(name) = body.username.as_deref().map(str::trim).filter(|n| !n.is_empty() && *n != account.username) {
        // Names are what the audit log and the access lists go by: only a Global Admin changes one.
        if !account.is_global_admin() {
            return auth_error(StatusCode::FORBIDDEN, "Only a Global Admin can change a username.");
        }
        if let Err(message) = auth.users().update(&account.id, crate::users::UserPatch { username: Some(name.to_string()), ..Default::default() }) {
            return auth_error(StatusCode::BAD_REQUEST, &message);
        }
    }
    let user = match auth.users().set_password(&account.id, &body.new_password, false) {
        Ok(user) => user,
        Err(message) => return auth_error(StatusCode::BAD_REQUEST, &message),
    };
    auth.end_sessions_of(&user.id);
    info!(username = %user.username, "ADBoard account password changed");
    auth.log.record(
        Entry::new(auth_log::PASSWORD_CHANGED, "password", &user.username, &ra.client)
            .agent(&headers)
            .why("every other session of this account was signed out"),
    );
    if matches!(actor, Actor::Local) {
        // A direct local visit keeps its own access; no browser session is needed.
        return Json(serde_json::json!({ "ok": true, "username": user.username, "csrf": "local" })).into_response();
    }
    signed_in_response(&auth, &ra, &user, "password", serde_json::json!({ "username": user.username }))
}

pub(super) async fn logout(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if let (Some(session), Some(principal)) = (ra.session.as_ref(), ra.principal.as_ref()) {
        auth.log.record(Entry::new(auth_log::LOGOUT, session.method, &principal.name(), &ra.client).agent(&headers));
    }
    auth.end_session(&headers);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        web_auth::session_clear_cookie(secure_cookies(&auth, &ra), &ra.client.base_path),
    );
    response
}
