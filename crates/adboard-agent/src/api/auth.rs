//! API token and sign-in: token lookup from headers and the WebSocket subprotocol, the per-request auth context
//! (who is calling, from where, signed in or direct-local), the gate for pages and media, the origin/CSRF checks,
//! and the login, logout, session and password routes. Passkeys and the auth log are in `account.rs`.
use super::*;
use crate::auth_log::{self, Entry};
use crate::proxy::{self, ClientInfo};
use crate::web_auth::SessionView;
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
pub(super) fn tokens_match(provided: &str, expected: &str) -> bool {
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
    pub session: Option<SessionView>,
}

impl RequestAuth {
    pub fn signed_in(&self) -> bool {
        self.bypass || self.session.is_some()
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
    let session = if headers.contains_key(header::COOKIE) { auth.session_lookup(headers) } else { None };
    if bypass && session.is_none() && auth.password_required() && !path_is_static_asset(request.uri().path()) {
        let username = auth.username().unwrap_or_default();
        auth.log.record_bypass(
            Entry::new(auth_log::LOCALHOST_BYPASS, "localhost_bypass", &username, &client)
                .agent(headers)
                .why("direct request from this computer"),
        );
    }
    request.extensions_mut().insert(RequestAuth { client, bypass, session });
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

fn percent_encode(text: &str) -> String {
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

pub(super) async fn require_api_token(
    State(state): State<AppState>,
    Extension(auth): Extension<Arc<WebAuth>>,
    request: Request,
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
    let provided = token_from_request(request.headers(), request.uri());
    match provided {
        Some(token) if tokens_match(&token, state.api_token()) => Ok(next.run(request).await),
        // Plain <video>/<img>/download links cannot carry the token header: a signed-in browser's cookie is enough
        // for these read-only media routes. Everything else still needs the token.
        _ if is_media_get(request.method(), &path) && ra.as_ref().is_some_and(RequestAuth::signed_in) => {
            Ok(next.run(request).await)
        }
        _ => Err(StatusCode::UNAUTHORIZED.into_response()),
    }
}

#[derive(serde::Serialize)]
pub(super) struct BootstrapBody {
    token: String,
}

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

pub(super) fn rate_keys(ra: &RequestAuth, username: &str) -> [String; 2] {
    [format!("ip:{}", ra.client.ip_text()), format!("user:{}", username.trim().to_lowercase())]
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
    Session(SessionView),
    /// Direct visit from this computer.
    Local,
}

impl Actor {
    /// Key that ties a passkey ceremony to the browser that started it.
    pub fn owner(&self) -> String {
        match self {
            Actor::Session(view) => view.key.clone(),
            Actor::Local => "local".into(),
        }
    }

    pub fn csrf(&self) -> String {
        match self {
            Actor::Session(view) => view.csrf.clone(),
            Actor::Local => "local".into(),
        }
    }
}

/// Signed in (cookie, or direct local visit); for changes also a same-origin request carrying the CSRF header.
pub(super) fn require_actor(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap, change: bool) -> Result<Actor, Response> {
    let actor = match (&ra.session, ra.bypass) {
        (Some(view), _) => Actor::Session(view.clone()),
        (None, true) => Actor::Local,
        (None, false) => return Err(auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.")),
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

pub(super) async fn bootstrap(
    State(state): State<AppState>,
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if !origin_allowed_for_bootstrap(&headers) {
        return auth_error(
            StatusCode::FORBIDDEN,
            "This page's origin may not use ADBoard.",
        );
    }
    if auth.password_required() {
        if !ra.signed_in() {
            return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
        }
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
    Json(BootstrapBody {
        token: state.api_token().to_string(),
    })
    .into_response()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionBody {
    auth_required: bool,
    authenticated: bool,
    proxy_blocked: bool,
    /// Signed-in username (only when authenticated).
    username: Option<String>,
    /// No account yet and this is a direct LAN request: the UI may offer "Set password".
    can_set_password: bool,
    /// Signed in only because this is a direct visit from this computer.
    via_bypass: bool,
    /// `password` or `passkey` for a cookie session, `localhost_bypass` for a direct visit.
    method: Option<&'static str>,
    /// Send back in `x-adboard-csrf` on account changes (only when authenticated).
    csrf: Option<String>,
    /// A passkey is registered, so the login page can offer it.
    passkey_available: bool,
}

pub(super) async fn session_status(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Json<SessionBody> {
    let auth_required = auth.password_required();
    let authenticated = auth_required && ra.signed_in();
    let (method, csrf) = match (&ra.session, authenticated) {
        (Some(view), true) => (Some(view.method), Some(view.csrf.clone())),
        (None, true) => (Some("localhost_bypass"), Some("local".to_string())),
        _ => (None, None),
    };
    Json(SessionBody {
        auth_required,
        authenticated,
        proxy_blocked: auth.proxy_blocked(&headers),
        username: if authenticated { auth.username() } else { None },
        can_set_password: !auth_required && !web_auth::is_proxied(&headers),
        via_bypass: authenticated && ra.session.is_none(),
        method,
        csrf,
        passkey_available: auth_required && auth.passkeys.count() > 0,
    })
}

#[derive(serde::Deserialize)]
pub(super) struct LoginBody {
    #[serde(default)]
    username: Option<String>,
    password: String,
}

pub(super) async fn login(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(
            StatusCode::FORBIDDEN,
            "This page's origin may not use ADBoard.",
        );
    }
    if !auth.password_required() {
        return auth_error(
            StatusCode::BAD_REQUEST,
            "No password is configured on this ADBoard host.",
        );
    }
    let username = body
        .username
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or(web_auth::DEFAULT_USERNAME)
        .to_string();
    let keys = rate_keys(&ra, &username);
    // Before any hashing: a blocked guesser costs nothing.
    if let Some(wait) = blocked(&auth, &keys) {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "password", &username, &ra.client)
                .agent(&headers)
                .why(&format!("blocked for another {wait} s")),
        );
        return too_many(wait);
    }
    if !auth.verify_login(&username, &body.password).await {
        for key in &keys {
            auth.limiter.failure(key);
        }
        auth.log.record(
            Entry::new(auth_log::LOGIN_FAILED, "password", &username, &ra.client)
                .agent(&headers)
                .why("wrong username or password"),
        );
        warn!(proxied = ra.client.forwarded_present, "failed sign-in");
        return auth_error(StatusCode::UNAUTHORIZED, "Wrong username or password.");
    }
    auth.limiter.success(&keys[1]);
    auth.log.record(Entry::new(auth_log::LOGIN_SUCCESS, "password", &username, &ra.client).agent(&headers));
    let (id, csrf) = auth.create_session_for("password");
    with_session_cookie(&auth, &ra, &id, Json(serde_json::json!({ "ok": true, "csrf": csrf })).into_response())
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

/// Re-ask for the password before a sensitive change: rate-limited, logged, and the same for every kind of visitor.
pub(super) async fn verify_current_password(
    auth: &Arc<WebAuth>,
    ra: &RequestAuth,
    headers: &HeaderMap,
    user: &str,
    password: &str,
    what: &str,
) -> Result<(), Response> {
    let keys = rate_keys(ra, user);
    if let Some(wait) = blocked(auth, &keys) {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "password", user, &ra.client)
                .agent(headers)
                .why(what),
        );
        return Err(too_many(wait));
    }
    if !auth.verify_login(user, password).await {
        for key in &keys {
            auth.limiter.failure(key);
        }
        auth.log.record(
            Entry::new(auth_log::LOGIN_FAILED, "password", user, &ra.client)
                .agent(headers)
                .why(&format!("wrong current password ({what})")),
        );
        return Err(auth_error(StatusCode::UNAUTHORIZED, "Current password is wrong."));
    }
    auth.limiter.success(&keys[1]);
    Ok(())
}

/// Change the account password (signed in, with the current password), or set
/// the first one from a direct LAN request. Ends every other session.
pub(super) async fn change_password(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(
            StatusCode::FORBIDDEN,
            "This page's origin may not use ADBoard.",
        );
    }
    let current_user = auth.username();
    match &current_user {
        Some(user) => {
            if let Err(denied) = require_actor(&auth, &ra, &headers, true) {
                return denied;
            }
            if let Err(denied) = verify_current_password(&auth, &ra, &headers, user, &body.current_password, "password change").await {
                return denied;
            }
        }
        None => {
            if web_auth::is_proxied(&headers) {
                return auth_error(
                    StatusCode::FORBIDDEN,
                    "Set the first password on the ADBoard host's network, or with ADBOARD_PASSWORD.",
                );
            }
        }
    }
    let username = body
        .username
        .as_deref()
        .filter(|u| !u.trim().is_empty())
        .map(str::to_string)
        .or(current_user)
        .unwrap_or_else(|| web_auth::DEFAULT_USERNAME.to_string());
    if let Err(message) = auth.set_credentials(&username, &body.new_password) {
        return auth_error(StatusCode::BAD_REQUEST, &message);
    }
    info!(%username, "ADBoard account password changed");
    auth.log.record(
        Entry::new(auth_log::PASSWORD_CHANGED, "password", &username, &ra.client)
            .agent(&headers)
            .why("every other session was signed out"),
    );
    let (id, csrf) = auth.create_session_for("password");
    with_session_cookie(
        &auth,
        &ra,
        &id,
        Json(serde_json::json!({ "ok": true, "username": username, "csrf": csrf })).into_response(),
    )
}

pub(super) async fn logout(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if ra.session.is_some() {
        auth.log.record(
            Entry::new(auth_log::LOGOUT, ra.session.as_ref().map_or("password", |s| s.method), &auth.username().unwrap_or_default(), &ra.client)
                .agent(&headers),
        );
    }
    auth.end_session(&headers);
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        web_auth::session_clear_cookie(secure_cookies(&auth, &ra), &ra.client.base_path),
    );
    response
}
