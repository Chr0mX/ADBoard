//! iPhone helper tools: what is missing, and a download that fetches it.

use super::*;

/// GET /api/ios/tools — the doctor rows and the current (or last) download.
pub(super) async fn ios_tools() -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let checks = tokio::task::spawn_blocking(crate::ios::tools::checks)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let ready = checks.iter().all(|c| c.ok);
    Ok(Json(serde_json::json!({
        "ready": ready,
        "folder": crate::paths::ios_tools_dir().display().to_string(),
        "checks": checks,
        "download": crate::ios::tools::status(),
    })))
}

/// POST /api/ios/tools/{tool}/download — start fetching one tool. One download at a time.
pub(super) async fn ios_tool_download(Path(tool): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    crate::ios::tools::start_download(&tool).map_err(|e| {
        let code = if e.contains("already running") { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST };
        (code, e)
    })?;
    Ok(Json(serde_json::json!({ "download": crate::ios::tools::status() })))
}

/// One iPhone as the page shows it: the device plus where its WebDriverAgent bring-up is.
fn phone_json(info: &crate::ios::manager::PhoneInfo) -> serde_json::Value {
    serde_json::to_value(info).unwrap_or(serde_json::Value::Null)
}

/// GET /api/ios/devices — every iPhone on this computer and the step its bring-up is at.
/// `idleReason` says why nothing is searched for (a tool is missing).
pub(super) async fn ios_devices(State(state): State<AppState>, ctx: Ctx) -> Json<serde_json::Value> {
    let mut phones: Vec<serde_json::Value> = state.inner.ios.infos().iter().map(phone_json).collect();
    // The mock iPhone (ADBOARD_MOCK_IOS=1) is a device without a runner: show it as ready.
    for device in state.list_local_devices().await {
        if device.platform == adboard_protocol::Platform::Ios && !phones.iter().any(|p| p["serial"] == device.serial.as_str()) {
            phones.push(serde_json::json!({
                "id": device.id, "serial": device.serial, "name": device.name,
                "iosVersion": device.android_version, "trusted": true,
                "step": "ready", "message": "Mock iPhone (no real phone is connected)",
                "wdaPort": null, "mjpegPort": null, "blocked": false, "attempts": 0,
            }));
        }
    }
    if !ctx.is_admin() {
        // Only the iPhones this user may see.
        let devices = state.list_devices().await;
        let visible = super::guard::visible_ids(&ctx.snapshot(), &ctx.principal, &devices);
        let keys: std::collections::HashSet<String> = devices
            .iter()
            .filter(|d| visible.contains(&d.id))
            .flat_map(|d| [d.id.clone(), d.serial.clone()])
            .collect();
        phones.retain(|p| p["id"].as_str().is_some_and(|id| keys.contains(id)) || p["serial"].as_str().is_some_and(|s| keys.contains(s)));
    }
    Json(serde_json::json!({ "phones": phones, "idleReason": state.inner.ios.idle_reason() }))
}

async fn find_ios(state: &AppState, id: &str) -> Result<adboard_protocol::Device, (StatusCode, String)> {
    state
        .list_local_devices()
        .await
        .into_iter()
        .find(|d| d.platform == adboard_protocol::Platform::Ios && (d.id == id || d.serial == id))
        .ok_or((StatusCode::NOT_FOUND, "no such iPhone".into()))
}

/// POST /api/ios/devices/{id}/restart — start WebDriverAgent again on this iPhone.
pub(super) async fn ios_restart(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let device = find_ios(&state, &id).await?;
    if state.inner.ios.handle(&device.serial).is_none() {
        return Ok(Json(serde_json::json!({ "ok": true, "note": "mock iPhone: nothing to restart" })));
    }
    crate::ios::manager::restart(&state, &device.serial);
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// POST /api/ios/devices/{id}/home — press Home through WebDriverAgent: a one-call check that control works.
pub(super) async fn ios_home(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let device = find_ios(&state, &id).await?;
    if state.inner.ios.handle(&device.serial).is_none() {
        return Ok(Json(serde_json::json!({ "ok": true, "note": "mock iPhone: Home not sent" })));
    }
    state.inner.ios.home(&device.serial).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
