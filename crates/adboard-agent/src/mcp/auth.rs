//! The gate in front of `/mcp`. It runs before the MCP server reads a byte of the body.
//!
//! An MCP client is a program, not a page: it sends a bearer token and no `Origin`. The token and the account it
//! acts as come from the settings in force when the request arrives (see [`super::settings`]); the account is looked
//! up again on every request, so disabling it or changing what it may do takes effect at once. While MCP is off,
//! `/mcp` answers like any address that does not exist.

use super::settings::{Account, Settings};
use crate::api::{host_is_direct, Ctx};
use crate::auth_log::{self, Entry};
use crate::principal::Principal;
use crate::proxy::ClientInfo;
use crate::web_auth::WebAuth;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

/// Requests one caller may make in [`RATE_WINDOW`].
const RATE_MAX: u32 = 120;
const RATE_WINDOW: Duration = Duration::from_secs(10);

/// Who a request acts as, and the settings it is served with. Stored with the request; the tools read both from
/// there, never from anything the client says.
#[derive(Clone)]
pub struct Caller {
    pub principal: Principal,
    pub client: ClientInfo,
    pub settings: Arc<Settings>,
    agent: Option<HeaderValue>,
}

impl Caller {
    /// The same object the REST handlers use for permission checks and the audit log.
    pub fn ctx(&self, auth: &Arc<WebAuth>) -> Ctx {
        Ctx::new(
            Arc::clone(auth),
            self.principal.clone(),
            self.client.clone(),
            self.agent.clone(),
        )
    }
}

fn refused(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

/// The host the request names must be this computer's address, `localhost`, a name in `ADBOARD_ALLOWED_HOSTS`, or
/// the public address set for a reverse proxy. A page using DNS rebinding arrives under some other name.
fn host_ok(auth: &WebAuth, headers: &HeaderMap) -> bool {
    if host_is_direct(headers) {
        return true;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    match (auth.proxy().public_origin.as_ref(), host) {
        (Some(origin), Some(host)) => host.eq_ignore_ascii_case(&origin.authority),
        _ => false,
    }
}

/// The account the token acts as, or why it may not act at all.
pub fn principal_for(
    auth: &WebAuth,
    account: Option<&Account>,
    local: bool,
) -> Result<Principal, &'static str> {
    if !auth.password_required() {
        // No accounts yet: only the computer ADBoard runs on, as for the web UI.
        return if local {
            Ok(Principal::LocalAdmin)
        } else {
            Err("Set up an account before using MCP from another computer.")
        };
    }
    let id = match account.ok_or("Choose the account MCP acts as.")? {
        Account::Id(id) => id.clone(),
        Account::Name(name) => {
            auth.users()
                .find(name)
                .ok_or("The account MCP acts as does not exist.")?
                .id
        }
    };
    auth.user_ref(&id)
        .map(Principal::User)
        .ok_or("The account MCP acts as is disabled or gone.")
}

pub async fn gate(State(auth): State<Arc<WebAuth>>, mut request: Request, next: Next) -> Response {
    let auth = &auth;
    let Some(settings) = auth.mcp.current() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    let headers = request.headers();
    let client = auth.proxy().resolve(peer, headers);
    // "Local" is a connection from this computer that no proxy passed on.
    let local =
        peer.is_some_and(|p| p.ip().to_canonical().is_loopback()) && !client.forwarded_present;

    let denied = |status: StatusCode, message: &str, why: &str| {
        auth.log.record_denied(
            Entry::new(auth_log::ACCESS_DENIED, "mcp", "mcp", &client)
                .agent(headers)
                .doing("mcp")
                .why(why),
        );
        tracing::warn!(target: "mcp", ip = %client.ip_text(), why, "MCP request refused");
        refused(status, message)
    };

    if !local && !settings.remote {
        return denied(
            StatusCode::FORBIDDEN,
            "MCP accepts only this computer. Allow other computers in ADBoard's settings to change that.",
            "not local",
        );
    }
    // Browsers always send Origin on a cross-site POST; no MCP client needs to.
    if headers.contains_key(header::ORIGIN) {
        return denied(
            StatusCode::FORBIDDEN,
            "Web pages may not use MCP.",
            "has an Origin",
        );
    }
    if !host_ok(auth, headers) {
        return denied(
            StatusCode::FORBIDDEN,
            "This host name may not be used to reach ADBoard.",
            "unknown host",
        );
    }
    if auth.proxy_blocked(headers) {
        return denied(
            StatusCode::FORBIDDEN,
            "Set a password before reaching ADBoard through a proxy.",
            "proxy without a password",
        );
    }

    // Wrong tokens count against the address, as wrong passwords do.
    let failures = format!("mcp-token:{}", client.ip_text());
    if let Some(wait) = auth.limiter.check(&failures).retry_after_secs() {
        return too_many(wait);
    }
    if !bearer(headers).is_some_and(|token| settings.token.matches(token)) {
        auth.limiter.failure(&failures);
        let mut response = denied(
            StatusCode::UNAUTHORIZED,
            "A valid MCP token is needed.",
            "bad or missing token",
        );
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    }
    let principal = match principal_for(auth, settings.account.as_ref(), local) {
        Ok(principal) => principal,
        Err(message) => return denied(StatusCode::FORBIDDEN, message, "no usable account"),
    };
    if let Some(wait) = auth
        .limiter
        .burst(&format!("mcp:{}", principal.name()), RATE_MAX, RATE_WINDOW)
        .retry_after_secs()
    {
        return too_many(wait);
    }
    let agent = headers.get(header::USER_AGENT).cloned();
    request.extensions_mut().insert(Caller {
        principal,
        client,
        settings,
        agent,
    });
    next.run(request).await
}

fn too_many(wait: u64) -> Response {
    let mut response = refused(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many requests. Wait a moment.",
    );
    if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}
