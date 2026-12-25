//! The MCP server on the web page (Settings, "MCP server"). Guarded as "Access and proxy" is: a Global Admin, a
//! same-origin request with the CSRF header for a change, and the password again. A token made here is shown once;
//! only its hash is kept.

use super::auth::*;
use super::*;
use crate::access_settings::Source;
use crate::auth_log::{self, Entry};
use crate::mcp::{principal_for, resolve, Account, Effective, Saved, VAR_TOKEN};
use serde_json::json;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct McpBody {
    #[serde(default)]
    current_password: String,
    enabled: Option<bool>,
    control: Option<bool>,
    remote: Option<bool>,
    user_id: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct McpTokenBody {
    #[serde(default)]
    current_password: String,
}

/// Where ADBoard listens, as `main.rs` reads `ADBOARD_BIND`: everywhere, this computer only, or one address.
fn bind() -> String {
    let value = crate::env::var("BIND")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    match value.as_deref() {
        None | Some("0.0.0.0") | Some("*") => "all".into(),
        Some("127.0.0.1") | Some("localhost") => "loopback".into(),
        Some(other) => other
            .parse::<std::net::Ipv4Addr>()
            .map_or_else(|_| "all".into(), |ip| ip.to_string()),
    }
}

/// The address a client connects to. While other computers are refused it is this computer's own; else the public
/// address when one is set, or the one this page was reached by.
fn connect_url(auth: &WebAuth, ra: &RequestAuth, port: u16, remote: bool) -> String {
    if !remote {
        return format!("http://127.0.0.1:{port}/mcp");
    }
    format!(
        "{}{}/mcp",
        auth.proxy().origin_for(&ra.client),
        ra.client.base_path
    )
}

/// The account MCP acts as, by name where there is one.
fn account_name(auth: &WebAuth, account: &Account) -> (Option<String>, Option<String>) {
    match account {
        Account::Id(id) => (Some(id.clone()), auth.users().get(id).map(|u| u.username)),
        Account::Name(name) => (auth.users().find(name).map(|u| u.id), Some(name.clone())),
    }
}

fn mcp_state(
    auth: &WebAuth,
    ra: &RequestAuth,
    port: u16,
    changed: Vec<String>,
) -> serde_json::Value {
    let effective = auth.mcp.effective();
    let saved = auth.mcp.saved();
    let account = effective.account.as_ref().map(|account| {
        let (id, username) = account_name(auth, account);
        json!({ "id": id, "username": username })
    });
    let accounts: Vec<serde_json::Value> = auth
        .users()
        .list()
        .iter()
        .filter(|u| u.is_active())
        .map(|u| json!({ "id": u.id, "username": u.username, "displayName": u.display_name, "role": u.role }))
        .collect();
    // Why it is switched on but refuses everyone.
    let problem = effective
        .enabled
        .then(|| {
            effective.token_problem.clone().or_else(|| {
                principal_for(auth, effective.account.as_ref(), true)
                    .err()
                    .map(str::to_string)
            })
        })
        .flatten();
    json!({
        "enabled": effective.enabled,
        "control": effective.control,
        "remote": effective.remote,
        "account": account,
        "accounts": accounts,
        "token": {
            "set": effective.token.is_some(),
            "createdAt": matches!(effective.sources.token, Source::Saved).then_some(saved.token_created_at).flatten(),
        },
        "sources": effective.sources,
        "url": connect_url(auth, ra, port, effective.remote),
        "bind": bind(),
        "problem": problem,
        "changed": changed,
    })
}

pub(super) async fn mcp_settings_get(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = require_admin(&auth, &ra, &headers, false) {
        return denied;
    }
    Json(mcp_state(&auth, &ra, state.inner.port, Vec::new())).into_response()
}

/// The signed-in Global Admin's name, after their password; or the refusal.
async fn confirmed(
    auth: &Arc<WebAuth>,
    ra: &RequestAuth,
    headers: &HeaderMap,
    password: &str,
) -> Result<String, Response> {
    let actor = require_admin(auth, ra, headers, true)?;
    let Some(account) = acting_user(auth, &actor) else {
        return Err(auth_error(
            StatusCode::BAD_REQUEST,
            "Set a password first; MCP acts as an account.",
        ));
    };
    verify_current_password(auth, ra, headers, &account, password, "MCP settings").await?;
    Ok(account.username)
}

fn pinned(field: &str, variable: &str) -> Response {
    let body = json!({
        "error": format!("This is set by the {variable} environment variable on the ADBoard computer. Change it there."),
        "field": field,
        "variable": variable,
    });
    (StatusCode::CONFLICT, Json(body)).into_response()
}

fn field_error(field: &str, message: &str) -> Response {
    let body = json!({ "error": message, "fields": [{ "field": field, "message": message }] });
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

fn describe(auth: &WebAuth, before: &Effective, after: &Effective) -> Vec<String> {
    let mut changes = Vec::new();
    if before.enabled != after.enabled {
        changes.push(format!(
            "MCP server {}",
            if after.enabled {
                "turned on"
            } else {
                "turned off"
            }
        ));
    }
    if before.control != after.control {
        changes.push(format!(
            "control {}",
            if after.control {
                "allowed"
            } else {
                "not allowed"
            }
        ));
    }
    if before.remote != after.remote {
        changes.push(format!(
            "other computers {}",
            if after.remote { "allowed" } else { "refused" }
        ));
    }
    if before.account != after.account {
        let name = after.account.as_ref().and_then(|a| account_name(auth, a).1);
        changes.push(format!("acts as {}", name.as_deref().unwrap_or("nobody")));
    }
    changes
}

fn record(auth: &WebAuth, ra: &RequestAuth, headers: &HeaderMap, user: &str, what: &str) {
    auth.log.record(
        Entry::new(auth_log::SETTINGS_CHANGED, "password", user, &ra.client)
            .agent(headers)
            .why(&format!("MCP: {what}")),
    );
}

/// Save the switches and the account. Applies to the next MCP request; no restart.
pub(super) async fn mcp_settings_put(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<McpBody>,
) -> Response {
    let user = match confirmed(&auth, &ra, &headers, &body.current_password).await {
        Ok(user) => user,
        Err(denied) => return denied,
    };
    let before = auth.mcp.effective();
    let sent = [
        ("enabled", body.enabled.is_some(), before.sources.enabled),
        ("control", body.control.is_some(), before.sources.control),
        ("remote", body.remote.is_some(), before.sources.remote),
        ("userId", body.user_id.is_some(), before.sources.account),
    ];
    if let Some((field, variable)) = sent.iter().find_map(|(field, sent, source)| match source {
        Source::Env(variable) if *sent => Some((*field, *variable)),
        _ => None,
    }) {
        return pinned(field, variable);
    }
    if body
        .user_id
        .as_deref()
        .is_some_and(|id| !id.is_empty() && auth.user_ref(id).is_none())
    {
        return field_error("userId", "That account does not exist or is disabled.");
    }
    let change = |saved: &mut Saved| {
        saved.enabled = body.enabled.unwrap_or(saved.enabled);
        saved.control = body.control.unwrap_or(saved.control);
        saved.remote = body.remote.unwrap_or(saved.remote);
        if let Some(id) = &body.user_id {
            saved.user_id.clone_from(id);
        }
    };
    let mut next = auth.mcp.saved();
    change(&mut next);
    let after = resolve(auth.mcp.env(), &next);
    // Switching on, or choosing who it acts as while on, must leave something a client can use.
    if after.enabled && (body.enabled.is_some() || body.user_id.is_some()) {
        if after.token.is_none() {
            return field_error("enabled", "Create a token first.");
        }
        if let Err(message) = principal_for(&auth, after.account.as_ref(), true) {
            return field_error("userId", message);
        }
    }
    if let Err(message) = auth.mcp.update(change) {
        return auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message);
    }
    let changes = describe(&auth, &before, &after);
    if !changes.is_empty() {
        record(&auth, &ra, &headers, &user, &changes.join("; "));
    }
    Json(mcp_state(&auth, &ra, state.inner.port, changes)).into_response()
}

/// Make a new token, replacing any earlier one. This response is the only place it ever appears.
pub(super) async fn mcp_token_create(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<McpTokenBody>,
) -> Response {
    let user = match confirmed(&auth, &ra, &headers, &body.current_password).await {
        Ok(user) => user,
        Err(denied) => return denied,
    };
    if auth.mcp.env().token.is_some() {
        return pinned("token", VAR_TOKEN);
    }
    let token = crate::users::random_hex(32);
    let hash = crate::users::sha256_hex(&token);
    if let Err(message) = auth.mcp.update(|saved| {
        saved.token_sha256 = hash;
        saved.token_created_at = Some(crate::events::now_ms());
    }) {
        return auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message);
    }
    record(&auth, &ra, &headers, &user, "new token");
    let mut response = mcp_state(&auth, &ra, state.inner.port, vec!["New MCP token".into()]);
    response["newToken"] = json!(token);
    ([(header::CACHE_CONTROL, "no-store")], Json(response)).into_response()
}
