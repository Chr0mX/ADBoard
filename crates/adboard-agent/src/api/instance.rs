//! The settings half of a full backup (`crate::instance`): export it, say what a restore would change, restore it.
//! Global Admins only. The web UI adds the library to the same file and restores that part itself.
use super::guard::Ctx;
use super::*;
use crate::auth_log;
use crate::instance::{self, Mode, Settings, Sources};

/// What has to be typed before everything is replaced.
const CONFIRM: &str = "REPLACE";

#[derive(serde::Deserialize)]
pub(super) struct Body {
    settings: Settings,
    mode: Mode,
    #[serde(default)]
    confirm: String,
}

/// GET /api/system/instance
pub(super) async fn instance_settings(ctx: Ctx) -> Response {
    ctx.audit(auth_log::SETTINGS_CHANGED, "", "full backup", "exported");
    Json(instance::collect(&Sources::here(&ctx.auth.access))).into_response()
}

/// POST /api/system/instance/check — what a restore would do. Nothing is changed.
pub(super) async fn instance_check(ctx: Ctx, Json(mut body): Json<Body>) -> Response {
    if let Err(why) = instance::check(&mut body.settings) {
        return auth_error(StatusCode::BAD_REQUEST, &why);
    }
    let now = instance::collect(&Sources::here(&ctx.auth.access));
    let (_, parts) = instance::plan(&now, &body.settings, body.mode, &ctx.auth.access.shared_groups());
    Json(serde_json::json!({ "parts": parts })).into_response()
}

/// POST /api/system/instance/restore — back up the data folder, then restore.
pub(super) async fn instance_restore(ctx: Ctx, Json(mut body): Json<Body>) -> Response {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    if body.mode == Mode::Replace && !body.confirm.trim().eq_ignore_ascii_case(CONFIRM) {
        return auth_error(StatusCode::BAD_REQUEST, "Type REPLACE to replace everything.");
    }
    if let Err(why) = instance::check(&mut body.settings) {
        return auth_error(StatusCode::BAD_REQUEST, &why);
    }
    let backup = match tokio::task::spawn_blocking(|| crate::shared_store::store().backup_now()).await {
        Ok(Ok((path, _))) => path.display().to_string(),
        Ok(Err(why)) => return auth_error(StatusCode::INTERNAL_SERVER_ERROR, &format!("Nothing was changed: the backup before it failed: {why}")),
        Err(_) => return auth_error(StatusCode::INTERNAL_SERVER_ERROR, "Nothing was changed: the backup before it failed."),
    };
    let now = instance::collect(&Sources::here(&ctx.auth.access));
    let (next, parts) = instance::plan(&now, &body.settings, body.mode, &ctx.auth.access.shared_groups());
    let failed = instance::write(&now, next, &ctx.auth.access);
    // Names and groups are on every open page.
    ctx.auth.bump_access();
    let mode = if body.mode == Mode::Replace { "replaced" } else { "added to" };
    ctx.audit(auth_log::SETTINGS_CHANGED, "", "full backup", &format!("{mode}{}", if failed.is_empty() { "" } else { ", with errors" }));
    Json(serde_json::json!({ "backup": backup, "parts": parts, "failed": failed })).into_response()
}
