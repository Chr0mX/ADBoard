//! Settings → Node mode and Controllers. Reading the node is for anyone signed in; changes and everything about
//! saved controllers are a Global Admin's (`guard::classify`).

use super::*;
use crate::auth_log;
use crate::controller_sync as sync;
use crate::controllers::{Input, View};
use serde_json::{json, Value};

type Reply<T> = Result<T, (StatusCode, Json<Value>)>;

fn error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message.into() })))
}

async fn info(state: &AppState, ctx: &Ctx) -> Value {
    let node = state.node();
    let agent = state.role() == Role::Agent;
    let admin = ctx.is_admin();
    let saved = node.saved();
    let env_base = crate::env::var("HTTP_BASE").ok().filter(|v| !v.trim().is_empty());
    let env_uplink = crate::mesh::controller_ws_url().is_some();
    json!({
        "mode": state.role(),
        "source": node.source(),
        "locked": node.source().locked(),
        "hostName": state.host_name(),
        "hostId": state.host_id(),
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": adboard_protocol::PROTOCOL_VERSION,
        "uptimeSecs": PROCESS.1.elapsed().as_secs(),
        "browsers": super::ws::browser_count(),
        "agents": if agent { 0 } else { state.mesh().registered_count().await },
        "mcpEnabled": ctx.auth.mcp.effective().enabled,
        "link": agent.then(crate::mesh_client::link_status),
        "uplink": if admin && agent { node.uplink() } else { None },
        "uplinkFromEnv": env_uplink,
        "httpBase": if admin { env_base.clone().unwrap_or(saved.http_base) } else { String::new() },
        "httpBaseLocked": env_base.is_some(),
    })
}

pub(super) async fn node_get(State(state): State<AppState>, ctx: Ctx) -> Json<Value> {
    Json(info(&state, &ctx).await)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NodeBody {
    mode: Option<Role>,
    http_base: Option<String>,
}

/// Applies at once: no restart.
pub(super) async fn node_put(State(state): State<AppState>, ctx: Ctx, Json(body): Json<NodeBody>) -> Reply<Json<Value>> {
    let node = state.node();
    let switching = body.mode.filter(|mode| *mode != state.role());
    if switching.is_some() && node.source().locked() {
        return Err(error(StatusCode::CONFLICT, "The mode is set by --role or ADBOARD_ROLE on the ADBoard computer. Change it there."));
    }
    let http_base = match body.http_base.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(String::new()),
        Some(raw) => Some(crate::controllers::clean_url(raw).map_err(|e| error(StatusCode::BAD_REQUEST, e))?),
    };
    node.save(|saved| {
        if let Some(mode) = body.mode {
            if !node.source().locked() {
                saved.mode = Some(mode);
            }
        }
        if let Some(base) = http_base {
            saved.http_base = base;
        }
    })
    .map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    match switching {
        Some(mode) => {
            node.set_source(crate::node::Source::Saved);
            state.switch_role(mode).await;
            ctx.audit(auth_log::SETTINGS_CHANGED, "", "node mode", mode.as_str());
        }
        None => node.notify(),
    }
    Ok(Json(info(&state, &ctx).await))
}

pub(super) async fn controllers_list(State(state): State<AppState>) -> Json<Vec<View>> {
    Json(state.node().controllers.list().iter().map(|e| e.view()).collect())
}

pub(super) async fn controller_add(State(state): State<AppState>, ctx: Ctx, Json(input): Json<Input>) -> Reply<Json<View>> {
    let view = state.node().controllers.add(input).map_err(|e| error(StatusCode::BAD_REQUEST, e))?;
    ctx.audit(auth_log::SETTINGS_CHANGED, &view.url, "controller added", &view.name);
    state.node().notify();
    Ok(Json(view))
}

fn missing() -> (StatusCode, Json<Value>) {
    error(StatusCode::NOT_FOUND, "No such controller.")
}

pub(super) async fn controller_update(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>, Json(input): Json<Input>) -> Reply<Json<View>> {
    let view = state.node().controllers.update(&id, input).map_err(|e| error(StatusCode::BAD_REQUEST, e))?.ok_or_else(missing)?;
    ctx.audit(auth_log::SETTINGS_CHANGED, &view.url, "controller changed", &view.name);
    state.node().notify();
    Ok(Json(view))
}

pub(super) async fn controller_remove(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>) -> Reply<StatusCode> {
    if !state.node().controllers.remove(&id).map_err(|e| error(StatusCode::INTERNAL_SERVER_ERROR, e))? {
        return Err(missing());
    }
    ctx.audit(auth_log::SETTINGS_CHANGED, &id, "controller removed", "");
    state.node().notify();
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn controller_test(State(state): State<AppState>, Path(id): Path<String>) -> Reply<Json<crate::controllers::Probe>> {
    let entry = state.node().controllers.get(&id).ok_or_else(missing)?;
    Ok(Json(crate::controllers::probe(&entry).await))
}

/// Both libraries, or why they cannot be compared.
async fn both_sides(state: &AppState, id: &str) -> Reply<(crate::controllers::Entry, sync::Side, sync::Side)> {
    let entry = state.node().controllers.get(id).ok_or_else(missing)?;
    if state.role() == Role::Agent {
        return Err(error(StatusCode::CONFLICT, "This ADBoard is in Agent mode and keeps no macros of its own."));
    }
    let there = sync::read_there(&entry).await.map_err(|e| error(StatusCode::BAD_GATEWAY, e))?;
    let phones = state.list_devices().await.into_iter().map(|d| d.id).collect();
    let here = sync::read_here(crate::shared_store::store(), phones);
    Ok((entry, here, there))
}

/// POST /api/controllers/{id}/compare — the macros, scripts, apps and groups of both controllers. Nothing is changed.
pub(super) async fn controller_compare(State(state): State<AppState>, Path(id): Path<String>) -> Reply<Json<Value>> {
    let (_, here, there) = both_sides(&state, &id).await?;
    Ok(Json(json!({ "items": sync::compare(&here, &there) })))
}

#[derive(serde::Deserialize)]
pub(super) struct SyncBody {
    direction: sync::Direction,
    items: Vec<sync::Wanted>,
}

/// POST /api/controllers/{id}/sync — move the chosen items one way, as the list from `compare` showed them.
pub(super) async fn controller_sync(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>, Json(body): Json<SyncBody>) -> Reply<Json<Value>> {
    if body.items.is_empty() || body.items.len() > 500 {
        return Err(error(StatusCode::BAD_REQUEST, "Choose what to move."));
    }
    let (entry, here, there) = both_sides(&state, &id).await?;
    let pull = body.direction == sync::Direction::Pull;
    let (from, to) = if pull { (&there, &here) } else { (&here, &there) };
    let (next, outcomes) = sync::transfer(from, to, body.direction, &body.items);
    let written = if pull { sync::write_here(crate::shared_store::store(), to, &next) } else { sync::write_there(&entry, to, &next).await };
    written.map_err(|why| error(StatusCode::CONFLICT, why))?;
    let moved = outcomes.iter().filter(|o| o.why.is_none()).count();
    ctx.audit(auth_log::SETTINGS_CHANGED, &entry.url, "controller sync", &format!("{moved} item(s) {} {}", if pull { "pulled from" } else { "pushed to" }, entry.name));
    Ok(Json(json!({ "items": outcomes })))
}

/// In Agent mode the fleet-wide tools are off, whatever a page asks.
pub(super) async fn mode_gate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    // The controller reads this computer's screens for its own macros, with the text engine chosen here (`/api/ocr/`);
    // only the tools that act for themselves are off.
    let for_the_controller = matches!(path, "/api/macro/snapshot" | "/api/macro/preview" | "/api/macro/template" | "/api/macro/locate");
    let controller_only = !for_the_controller && ["/api/macro/", "/api/quiet-cycle"].iter().any(|prefix| path.starts_with(prefix));
    if controller_only && state.role() == Role::Agent {
        return error(StatusCode::CONFLICT, "This ADBoard is in Agent mode. Switch to Controller mode in Settings to use this.").into_response();
    }
    next.run(request).await
}
