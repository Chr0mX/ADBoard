//! Macro runs, schedules (cron preview), the offline OCR used by text steps, and the named JSON store.
use super::*;
use crate::auth_log;
use crate::macro_runner::StartOptions;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StorePutBody {
    value: serde_json::Value,
    #[serde(default)]
    base_rev: u64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MacroRunBody {
    tab: serde_json::Value,
    #[serde(default)]
    device_ids: Vec<String>,
    #[serde(default)]
    only_step_id: Option<String>,
    /// Flows: start at this step.
    #[serde(default)]
    from_step_id: Option<String>,
    /// Flows: read and match the screen, send nothing to the phone.
    #[serde(default)]
    dry_run: bool,
}

/// GET /api/macro/runs — live runs, last results and the queue, for every browser.
pub(super) async fn macro_runs_list(State(state): State<AppState>, ctx: Ctx) -> Response {
    let mut view = crate::macro_runner::runs().view();
    if ctx.is_admin() {
        return Json(serde_json::json!({
            "version": view.version,
            "runs": view.runs,
            "paused": view.paused,
            "queue": crate::macro_automation::queue_progress(),
        }))
        .into_response();
    }
    // Only the runs on phones this user may see; the unattended queue is for admins.
    let devices = state.list_devices().await;
    let visible = super::guard::visible_ids(&ctx.snapshot(), &ctx.principal, &devices);
    view.runs.retain(|run| visible.contains(&run.device_id));
    view.paused.retain(|id| visible.contains(id));
    Json(serde_json::json!({ "version": view.version, "runs": view.runs, "paused": view.paused, "queue": serde_json::Value::Null })).into_response()
}

/// POST /api/macro/runs — play a tab on the agent (it keeps going when the browser closes).
pub(super) async fn macro_run_start(
    State(state): State<AppState>,
    ctx: Ctx,
    Json(body): Json<MacroRunBody>,
) -> Response {
    let phones = body.device_ids.join(",");
    let tab: crate::macro_runner::MacroTab = match serde_json::from_value(body.tab) {
        Ok(tab) => tab,
        Err(error) => {
            return auth_error(
                StatusCode::BAD_REQUEST,
                &format!("macro tab is not valid: {error}"),
            )
        }
    };
    let tab_name = tab.name.clone();
    let how = StartOptions { only_step_id: body.only_step_id, from_step_id: body.from_step_id, dry_run: body.dry_run };
    if let Err(error) = crate::macro_automation::check_start(&tab, &how) {
        return auth_error(StatusCode::BAD_REQUEST, &error);
    }
    let action = if how.dry_run { "macro dry run" } else { "macro run" };
    match crate::macro_automation::start_tab(&state, tab, body.device_ids, how).await
    {
        Ok(report) => {
            ctx.audit(auth_log::DEVICE_ACTION, &phones, action, &tab_name);
            Json(
            serde_json::json!({ "ok": true, "started": report.started, "skipped": report.skipped }),
        )
        .into_response()
        }
        Err(error) => auth_error(StatusCode::CONFLICT, &error),
    }
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MacroDeviceBody {
    /// A full tab to play; else `tabId` from the shared macros; else the phone's assignment.
    #[serde(default)]
    tab: Option<serde_json::Value>,
    #[serde(default)]
    tab_id: Option<String>,
    #[serde(default)]
    only_step_id: Option<String>,
    #[serde(default)]
    from_step_id: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

/// POST /api/macro/devices/{deviceId}/start|stop|pause|resume — one phone's run,
/// independent of every other phone.
pub(super) async fn macro_device_action(
    State(state): State<AppState>,
    ctx: Ctx,
    Path((device_id, action)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    use crate::macro_automation::DeviceStartError;
    if matches!(action.as_str(), "start" | "stop") {
        ctx.audit(auth_log::DEVICE_ACTION, &device_id, &format!("macro {action}"), "");
    }
    let runs = crate::macro_runner::runs();
    let ok = match action.as_str() {
        "start" => {
            // The body is optional: no body plays the phone's assigned macro.
            let body: MacroDeviceBody = if body.iter().all(u8::is_ascii_whitespace) {
                MacroDeviceBody::default()
            } else {
                match serde_json::from_slice(&body) {
                    Ok(b) => b,
                    Err(error) => {
                        return auth_error(
                            StatusCode::BAD_REQUEST,
                            &format!("body is not valid: {error}"),
                        )
                    }
                }
            };
            let tab = match (body.tab, body.tab_id) {
                (Some(value), _) => {
                    match serde_json::from_value::<crate::macro_runner::MacroTab>(value) {
                        Ok(tab) => Some(tab),
                        Err(error) => {
                            return auth_error(
                                StatusCode::BAD_REQUEST,
                                &format!("macro tab is not valid: {error}"),
                            )
                        }
                    }
                }
                (None, Some(id)) => match crate::macro_automation::shared_tab(&id) {
                    Some(tab) => Some(tab),
                    None => {
                        return auth_error(
                            StatusCode::NOT_FOUND,
                            "That macro is not in the shared macros",
                        )
                    }
                },
                (None, None) => None,
            };
            let how = StartOptions { only_step_id: body.only_step_id, from_step_id: body.from_step_id, dry_run: body.dry_run };
            if how.dry_run {
                ctx.audit(auth_log::DEVICE_ACTION, &device_id, "macro dry run", "");
            }
            return match crate::macro_automation::start_device(&state, &device_id, tab, how).await
            {
                Ok(run) => Json(serde_json::json!({ "ok": true, "run": run })).into_response(),
                Err(DeviceStartError::UnknownDevice) => {
                    auth_error(StatusCode::NOT_FOUND, "unknown phone")
                }
                Err(DeviceStartError::Offline(m)) => auth_error(StatusCode::BAD_REQUEST, &m),
                Err(DeviceStartError::NoMacro(m)) => auth_error(StatusCode::NOT_FOUND, &m),
                Err(DeviceStartError::Invalid(m)) => auth_error(StatusCode::BAD_REQUEST, &m),
                Err(DeviceStartError::Busy(m)) => auth_error(StatusCode::CONFLICT, &m),
            };
        }
        "stop" => runs.stop_device(&device_id),
        "pause" => runs.pause_device(&device_id),
        "resume" => runs.resume_device(&device_id),
        _ => return auth_error(StatusCode::NOT_FOUND, "unknown action"),
    };
    Json(serde_json::json!({ "ok": ok })).into_response()
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct CronQuery {
    expr: String,
    #[serde(default)]
    count: Option<usize>,
}

/// GET /api/macro/cron?expr=…&count=3 — check a cron expression and list its
/// next runs on this computer's clock (the clock schedules run on).
pub(super) async fn macro_cron_preview(Query(query): Query<CronQuery>) -> Response {
    match crate::cron::parse(&query.expr) {
        Ok(cron) => {
            let mut next = Vec::new();
            let mut after = crate::macro_runner::now_ms();
            for _ in 0..query.count.unwrap_or(3).clamp(1, 10) {
                match crate::cron::next_local(&cron, after) {
                    Some(t) => {
                        next.push(t);
                        after = t;
                    }
                    None => break,
                }
            }
            Json(serde_json::json!({ "next": next, "utcOffsetMinutes": crate::cron::local_offset_minutes() })).into_response()
        }
        Err(error) => auth_error(StatusCode::BAD_REQUEST, &error),
    }
}

/// GET /api/macro/hooks — the schedules that have a webhook address (never the address itself).
pub(super) async fn macro_hooks() -> Response {
    Json(serde_json::json!({ "ids": crate::macro_triggers::hook_ids() })).into_response()
}

/// POST /api/macro/hooks/{schedule} — a new webhook address for a schedule. Its key is shown this once.
pub(super) async fn macro_hook_new(ctx: Ctx, Path(id): Path<String>) -> Response {
    match crate::macro_triggers::new_hook(&id) {
        Ok(key) => {
            ctx.audit(crate::auth_log::SETTINGS_CHANGED, &id, "macro webhook", "new address");
            Json(serde_json::json!({ "path": format!("/hooks/macro/{id}"), "key": key })).into_response()
        }
        Err(error) => auth_error(StatusCode::BAD_REQUEST, &error),
    }
}

/// DELETE /api/macro/hooks/{schedule} — the address stops working.
pub(super) async fn macro_hook_remove(ctx: Ctx, Path(id): Path<String>) -> Response {
    match crate::macro_triggers::remove_hook(&id) {
        Ok(()) => {
            ctx.audit(crate::auth_log::SETTINGS_CHANGED, &id, "macro webhook", "removed");
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct HookQuery {
    key: Option<String>,
}

/// POST /hooks/macro/{schedule} — start what the schedule plays. Not under `/api`: the caller is a program with this
/// one address, not somebody signed in. The key comes as `Authorization: Bearer …` or as `?key=`; the body is ignored.
pub(super) async fn macro_hook_called(
    State((state, auth)): State<(AppState, Arc<WebAuth>)>,
    peer: Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>,
    Path(id): Path<String>,
    Query(query): Query<HookQuery>,
    headers: HeaderMap,
) -> Response {
    use crate::auth_log::{self, Entry};
    let answer = |status: StatusCode, ok: bool, message: &str| (status, [(header::CACHE_CONTROL, "no-store")], Json(serde_json::json!({ "ok": ok, "message": message }))).into_response();
    if auth.proxy_blocked(&headers) {
        return answer(StatusCode::FORBIDDEN, false, "Set a password before reaching ADBoard through a proxy.");
    }
    let client = auth.proxy().resolve(peer.map(|Extension(c)| c.0), &headers);
    // Wrong keys count against the address, as wrong passwords do.
    let failures = format!("macro-hook:{}", client.ip_text());
    if auth.limiter.check(&failures).retry_after_secs().is_some() || auth.limiter.burst(&format!("{failures}:calls"), 60, std::time::Duration::from_secs(60)).retry_after_secs().is_some() {
        return answer(StatusCode::TOO_MANY_REQUESTS, false, "Too many requests. Wait a moment.");
    }
    let bearer = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(|k| k.trim().to_string());
    match crate::macro_triggers::call(&state, &id, &bearer.or(query.key).unwrap_or_default()).await {
        crate::macro_triggers::Called::Started(done) => answer(StatusCode::OK, true, &done),
        crate::macro_triggers::Called::Skipped(why) => answer(StatusCode::CONFLICT, false, &why),
        crate::macro_triggers::Called::Refused => {
            auth.limiter.failure(&failures);
            auth.log.record_denied(Entry::new(auth_log::ACCESS_DENIED, "webhook", "macro webhook", &client).agent(&headers).doing("macro webhook").why("unknown address or wrong key"));
            answer(StatusCode::NOT_FOUND, false, "There is no such webhook.")
        }
    }
}

/// GET /api/ocr/status — can this ADBoard read text (models installed)?
pub(super) async fn ocr_status(State(state): State<AppState>) -> Response {
    Json(crate::ocr::status(&state).await).into_response()
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct OcrSettingsBody {
    engine: crate::ocr::EngineId,
}

/// PUT /api/ocr/settings — which text engine reads screens on this ADBoard.
pub(super) async fn ocr_settings(State(state): State<AppState>, Json(body): Json<OcrSettingsBody>) -> Response {
    match crate::ocr::choose(body.engine) {
        Ok(()) => Json(crate::ocr::status(&state).await).into_response(),
        Err(error) => auth_error(StatusCode::BAD_REQUEST, &error),
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OcrReadBody {
    device_id: String,
    /// 0–1 of the screen; whole screen when missing.
    #[serde(default)]
    area: Option<crate::ocr::Area>,
    /// Also report where these texts are (the step editor's highlight).
    #[serde(default)]
    query: Option<crate::ocr::TextQuery>,
    /// Keep per-character boxes (a controller reading a phone on this host).
    #[serde(default)]
    with_chars: bool,
}

/// POST /api/ocr/read — the text on a phone's screen now, with boxes as 0–1
/// of the screen (and the query's matches when one is given).
pub(super) async fn ocr_read(
    State(state): State<AppState>,
    ctx: Ctx,
    Json(body): Json<OcrReadBody>,
) -> Response {
    use crate::ocr::ReadErrorKind;
    // Each read takes a screenshot of the phone and a turn of the one OCR engine; a page asking in a loop must not
    // starve macros or the stream. The macro runner reads in process and is not limited here.
    let limit = ctx.auth.limiter.burst(&format!("ocr:{}:{}", ctx.owner_key(), body.device_id), 12, std::time::Duration::from_secs(10));
    if let Some(wait) = limit.retry_after_secs() {
        return super::auth::too_many(wait);
    }
    let mut screen = match crate::ocr::read_screen(&state, &body.device_id, body.area).await {
        Ok(screen) => screen,
        Err(error) => {
            let status = match error.kind {
                ReadErrorKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                ReadErrorKind::UnknownDevice => StatusCode::NOT_FOUND,
                ReadErrorKind::Failed => StatusCode::BAD_GATEWAY,
            };
            return auth_error(status, &error.message);
        }
    };
    let matches = match &body.query {
        Some(query) => match crate::ocr::find_matches(&screen.lines, query) {
            Ok(found) => found,
            Err(error) => return auth_error(StatusCode::BAD_REQUEST, &error),
        },
        None => Vec::new(),
    };
    if !body.with_chars {
        screen.lines.iter_mut().for_each(|line| line.chars.clear());
    }
    let mut value = serde_json::to_value(&screen).unwrap_or_default();
    if body.query.is_some() {
        value["matches"] = serde_json::to_value(matches).unwrap_or_default();
    }
    Json(value).into_response()
}

/// POST /api/macro/runs/{tabId}/stop|pause|resume|forget
pub(super) async fn macro_run_action(Path((tab_id, action)): Path<(String, String)>) -> Response {
    let runs = crate::macro_runner::runs();
    let ok = match action.as_str() {
        "stop" => runs.stop(&tab_id),
        "pause" => runs.pause(&tab_id),
        "resume" => runs.resume(&tab_id),
        "forget" => {
            runs.forget(&tab_id);
            true
        }
        "stop-all" => {
            runs.stop_all();
            true
        }
        _ => return auth_error(StatusCode::NOT_FOUND, "unknown action"),
    };
    Json(serde_json::json!({ "ok": ok })).into_response()
}

/// POST /api/macro/queue/run|stop
pub(super) async fn macro_queue_action(
    State(state): State<AppState>,
    Path(action): Path<String>,
) -> Response {
    match action.as_str() {
        "run" => match crate::macro_automation::run_queue(state) {
            Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
            Err(error) => auth_error(StatusCode::CONFLICT, &error),
        },
        "stop" => {
            Json(serde_json::json!({ "ok": crate::macro_automation::stop_queue() })).into_response()
        }
        _ => auth_error(StatusCode::NOT_FOUND, "unknown action"),
    }
}

/// GET /api/store/{name}/history — earlier revisions, newest first.
pub(super) async fn store_history(Path(name): Path<String>) -> Response {
    match crate::shared_store::store().history(&name) {
        Some(list) => Json(list).into_response(),
        None => auth_error(StatusCode::NOT_FOUND, "unknown store"),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct StoreRestoreBody {
    rev: u64,
}

/// POST /api/store/{name}/restore — put an earlier revision back (as a new revision).
pub(super) async fn store_restore(
    Path(name): Path<String>,
    Json(body): Json<StoreRestoreBody>,
) -> Response {
    use crate::shared_store::PutError;
    match crate::shared_store::store().restore(&name, body.rev) {
        Ok(rev) => Json(serde_json::json!({ "rev": rev })).into_response(),
        Err(PutError::UnknownName) => auth_error(StatusCode::NOT_FOUND, "unknown store"),
        Err(PutError::Io(error)) => auth_error(StatusCode::NOT_FOUND, &error),
        Err(_) => auth_error(StatusCode::CONFLICT, "could not restore"),
    }
}

/// GET /api/store/{name} — the shared copy every browser reads.
pub(super) async fn store_get(State(state): State<AppState>, ctx: Ctx, Path(name): Path<String>) -> Response {
    match crate::shared_store::store().get(&name) {
        Some(stored) if ctx.is_admin() => Json(stored).into_response(),
        Some(stored) => {
            // The macro library names the phones each macro runs on: show a user only the ones they may see.
            let mut value = serde_json::to_value(&stored).unwrap_or(serde_json::Value::Null);
            let devices = state.list_devices().await;
            let visible = super::guard::visible_ids(&ctx.snapshot(), &ctx.principal, &devices);
            if let Some(inner) = value.get_mut("value") {
                super::guard::scrub_target_ids(inner, &visible);
            }
            Json(value).into_response()
        }
        None => auth_error(StatusCode::NOT_FOUND, "unknown store"),
    }
}

/// PUT /api/store/{name} — save if `baseRev` is current, else 409 with the current copy.
pub(super) async fn store_put(
    Path(name): Path<String>,
    Json(body): Json<StorePutBody>,
) -> Response {
    use crate::shared_store::PutError;
    match crate::shared_store::store().put(&name, body.value, body.base_rev) {
        Ok(rev) => Json(serde_json::json!({ "rev": rev })).into_response(),
        Err(PutError::UnknownName) => auth_error(StatusCode::NOT_FOUND, "unknown store"),
        Err(PutError::TooLarge) => auth_error(StatusCode::PAYLOAD_TOO_LARGE, "too large"),
        Err(PutError::Conflict(current)) => (StatusCode::CONFLICT, Json(current)).into_response(),
        Err(PutError::Io(error)) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}
