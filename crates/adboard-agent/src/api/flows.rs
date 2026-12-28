//! The flow studio's routes: check a flow, convert an original macro, freeze a
//! screen and try texts on it. Global Admins only (`guard.rs`), like saving
//! macros. Runs use the macro run routes.

use super::*;
use crate::auth_log;
use crate::flow::{schema, snapshots, validate};

#[derive(serde::Deserialize)]
pub(super) struct ValidateBody {
    flow: serde_json::Value,
}

/// POST /api/macro/validate — errors stop a run, warnings do not.
pub(super) async fn flow_validate(Json(body): Json<ValidateBody>) -> Response {
    let (ok, issues) = match validate::parse(&body.flow) {
        Ok((_, warnings)) => (true, warnings),
        Err(issues) => (false, issues),
    };
    Json(serde_json::json!({ "ok": ok, "issues": issues })).into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct ConvertBody {
    tab: serde_json::Value,
}

/// POST /api/macro/convert — an original macro as a new flow. Changes nothing.
pub(super) async fn flow_convert(Json(body): Json<ConvertBody>) -> Response {
    let tab: crate::macro_runner::MacroTab = match serde_json::from_value(body.tab) {
        Ok(tab) => tab,
        Err(error) => return auth_error(StatusCode::BAD_REQUEST, &format!("macro tab is not valid: {error}")),
    };
    match crate::flow::convert::convert(&tab) {
        Ok(done) => Json(done).into_response(),
        Err(refused) => (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({ "error": "Some steps cannot be converted to a flow.", "refused": refused }))).into_response(),
    }
}

fn refused(failed: snapshots::Failed) -> Response {
    use snapshots::Failed;
    match failed {
        Failed::NoPhone => auth_error(StatusCode::NOT_FOUND, "No such phone."),
        Failed::NoSnapshot => auth_error(StatusCode::GONE, "That screenshot is no longer kept: freeze the screen again."),
        Failed::Unavailable(m) => auth_error(StatusCode::SERVICE_UNAVAILABLE, &m),
        Failed::Other(m) => auth_error(StatusCode::BAD_GATEWAY, &m),
    }
}

/// Screenshots and reads take turns on the phone and the OCR engine, so a page
/// asking in a loop must not starve runs or the stream.
fn limited(ctx: &Ctx, what: &str, times: u32) -> Option<Response> {
    let limit = ctx.auth.limiter.burst(&format!("flow-{what}:{}", ctx.owner_key()), times, std::time::Duration::from_secs(10));
    limit.retry_after_secs().map(super::auth::too_many)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SnapshotBody {
    device_id: String,
}

/// POST /api/macro/snapshot — freeze a phone's screen for the studio.
pub(super) async fn flow_snapshot(State(state): State<AppState>, ctx: Ctx, Json(body): Json<SnapshotBody>) -> Response {
    if let Some(response) = limited(&ctx, "snapshot", 20) {
        return response;
    }
    match snapshots::take(&state, &body.device_id).await {
        Ok(shot) => {
            ctx.audit(auth_log::DEVICE_ACTION, &body.device_id, "macro screenshot", "");
            Json(shot).into_response()
        }
        Err(failed) => refused(failed),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PreviewBody {
    snapshot_id: String,
    #[serde(flatten)]
    look: snapshots::Look,
}

/// POST /api/macro/preview — the text (or elements) in an area of a snapshot, and where a step's target is.
pub(super) async fn flow_preview(State(state): State<AppState>, ctx: Ctx, Json(body): Json<PreviewBody>) -> Response {
    let issues = validate::check_preview(body.look.roi.as_ref(), body.look.target());
    if validate::has_errors(&issues) {
        return auth_error(StatusCode::BAD_REQUEST, &validate::summary(&issues));
    }
    if let Some(response) = limited(&ctx, "preview", 40) {
        return response;
    }
    match snapshots::preview(&state, &body.snapshot_id, body.look).await {
        Ok(preview) => Json(preview).into_response(),
        Err(failed) => refused(failed),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TemplateBody {
    snapshot_id: String,
    roi: schema::Roi,
}

/// POST /api/macro/template — an area of a snapshot as the picture a step looks for.
pub(super) async fn flow_template(State(state): State<AppState>, ctx: Ctx, Json(body): Json<TemplateBody>) -> Response {
    let issues = validate::check_preview(Some(&body.roi), schema::Target { find: schema::FindBy::Ocr, matching: None, template: None, node: None });
    if validate::has_errors(&issues) {
        return auth_error(StatusCode::BAD_REQUEST, &validate::summary(&issues));
    }
    if let Some(response) = limited(&ctx, "preview", 40) {
        return response;
    }
    match snapshots::cut(&state, &body.snapshot_id, body.roi).await {
        Ok(template) => Json(template).into_response(),
        Err(snapshots::Failed::Other(why)) => auth_error(StatusCode::BAD_REQUEST, &why),
        Err(failed) => refused(failed),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LocateBody {
    device_id: String,
    #[serde(default)]
    roi: Option<schema::Roi>,
    #[serde(default)]
    template: Option<schema::TemplateSpec>,
    /// Without a picture: every element of the screen, not only the named ones.
    #[serde(default)]
    every: bool,
}

/// POST /api/macro/locate — where a picture is on a phone's screen now, or the app's elements. A controller asks this
/// for the flows it runs on this computer's phones.
pub(super) async fn flow_locate(State(state): State<AppState>, Json(body): Json<LocateBody>) -> Response {
    let find = if body.template.is_some() { schema::FindBy::TemplateMatch } else { schema::FindBy::UiNode };
    let issues = validate::check_preview(body.roi.as_ref(), schema::Target { find, matching: None, template: body.template.as_ref(), node: None });
    if validate::has_errors(&issues) {
        return auth_error(StatusCode::BAD_REQUEST, &validate::summary(&issues));
    }
    let roi = body.roi.map(crate::ocr::Area::from).unwrap_or(crate::ocr::Area::FULL);
    match snapshots::locate(&state, &body.device_id, roi, body.template, body.every).await {
        Ok(located) => Json(located).into_response(),
        Err(failed) => refused(failed),
    }
}
