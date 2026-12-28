//! Device Management → Information. Any signed-in user; each handler answers only for phones they may see,
//! including ones that are unplugged and only known from their saved snapshot.

use super::*;
use crate::access::Level;
use adboard_protocol::DeviceInfoSnapshot;

#[derive(serde::Deserialize)]
pub(super) struct InfoQuery {
    #[serde(default)]
    refresh: Option<u8>,
}

fn may_see(ctx: &Ctx, id: &str) -> bool {
    ctx.is_admin() || ctx.snapshot().level(&ctx.principal, id) != Level::None
}

/// A virtual display's page shows its phone, so its phone must be visible too.
async fn may_see_all_of(state: &AppState, ctx: &Ctx, id: &str) -> bool {
    may_see(ctx, id)
        && match crate::virtual_display::parse_display_key(id) {
            Some((phone, _)) => may_see(ctx, &state.phone_id(phone).await.unwrap_or_default()),
            None => true,
        }
}

fn named(ctx: &Ctx, mut snapshot: DeviceInfoSnapshot) -> DeviceInfoSnapshot {
    if let Some(meta) = ctx.snapshot().meta(&snapshot.device_id).filter(|m| !m.name.is_empty()) {
        snapshot.name.clone_from(&meta.name);
    }
    snapshot
}

fn missing() -> Response {
    (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "No such phone." }))).into_response()
}

/// What `ctx` may know about the phone `key` (an id or serial): the snapshot, read again when `refresh`, or the saved
/// one of a phone that is unplugged. `None`: no such phone for this person.
pub(crate) async fn info_for(state: &AppState, ctx: &Ctx, key: &str, refresh: bool) -> Option<DeviceInfoSnapshot> {
    let devices = state.list_devices().await;
    if let Some(device) = devices.iter().find(|d| d.id == key || d.serial == key) {
        if !may_see_all_of(state, ctx, &device.id).await {
            return None;
        }
        let snapshot = crate::device_info::snapshot(state, device, refresh).await;
        return Some(named(ctx, snapshot));
    }
    let saved = state.info_store().get(key).filter(|s| may_see(ctx, &s.device_id))?;
    Some(named(ctx, DeviceInfoSnapshot { online: false, ..saved }))
}

pub(super) async fn device_info_get(State(state): State<AppState>, ctx: Ctx, Path(key): Path<String>, Query(query): Query<InfoQuery>) -> Response {
    match info_for(&state, &ctx, &key, query.refresh == Some(1)).await {
        Some(snapshot) => Json(snapshot).into_response(),
        None => missing(),
    }
}

/// Phones that are no longer in the fleet but have a saved snapshot.
pub(super) async fn device_info_absent(State(state): State<AppState>, ctx: Ctx) -> Json<Vec<DeviceInfoSnapshot>> {
    let present: std::collections::HashSet<String> = state.list_devices().await.into_iter().map(|d| d.id).collect();
    Json(
        state
            .info_store()
            .list()
            .into_iter()
            .filter(|s| !present.contains(&s.device_id) && may_see(&ctx, &s.device_id))
            .map(|s| named(&ctx, DeviceInfoSnapshot { online: false, ..s }))
            .collect(),
    )
}
