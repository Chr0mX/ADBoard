//! HTTP + WebSocket API for the ADBoard UI + agent mesh.

mod follow;
mod ios;
mod virtual_display;
mod wireless;
mod macros;
mod device_info;
mod flows;
mod account;
mod mcp_settings;
mod node;
mod admin;
mod auth;
mod guard;
mod live;
mod input;
mod instance;
mod monitoring;
mod ws;
mod ws_close;
mod video_diag;
use account::*;
use mcp_settings::*;
use node::*;
use device_info::*;
pub(crate) use device_info::info_for as device_info_for;
use auth::*;
use guard::{authorize, op_is_read_only};
pub(crate) use guard::{device_json, scrub_target_ids, stops_an_app, visible_devices, visible_ids, Ctx};
pub(crate) use auth::{host_is_direct, host_name, percent_encode, tokens_match};
use follow::{follow_command, follow_get, follow_start, follow_step, follow_stop};
pub(crate) use follow::begin as begin_follow;
use ios::{ios_devices, ios_home, ios_restart, ios_tool_download, ios_tools};
use input::*;
use instance::*;
pub(crate) use input::validate_apk_upload;
pub(crate) use ws::{browser_count, http_to_ws_device_url};
use monitoring::*;
use ws::*;
use wireless::*;
use macros::*;
use flows::*;
use ws_close::*;
use virtual_display::{
    close_virtual_display, create_virtual_display, keep_virtual_display, launch_on_virtual_display, list_virtual_displays,
    set_virtual_display_limit, virtual_display_overview,
};
use crate::device_manager::AppState;
use crate::web_auth::{self, WebAuth};
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use axum::extract::Request;
use futures_util::{SinkExt, StreamExt};
use adboard_protocol::{
    AgentToController, ClientCommand, ClipboardPullRequest, ClipboardResponse, ClipboardSetRequest,
    ControlMode, ControllerToAgent, DeviceCommandRequest, HealthResponse,
    InstallBroadcast, KeyInjectRequest, NavRequest, PointerRequest, Role, ScrcpyOptionsRequest,
    ScrcpyOptionsResponse, ServerEvent, SessionStatus, TapRequest, TextInjectRequest,
    VideoRefreshRequest, VideoStatusFrame,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing::{debug, info, warn};

const TOKEN_HEADER: &str = "x-adboard-token";
/// Legacy compatibility: request headers from before the rename
/// (`x-phonecontrol-*`). Accepted by [`legacy_headers`] and allowed by CORS so
/// older UIs and agents keep working; never sent by this UI.
pub const LEGACY_HEADER_PREFIX: &str = "x-phonecontrol-";
pub const LEGACY_TOKEN_HEADER: &str = "x-phonecontrol-token";
const HEADER_SUFFIXES: [&str; 11] = ["token", "mode", "targets", "filename", "host-file", "dest", "dir", "upload", "offset", "conflict", "csrf"];
/// Ping browser sockets this often. Cloudflare drops a WebSocket after 100 s
/// without traffic and nginx (Nginx Proxy Manager) after 60 s by default; a
/// still phone screen sends no video frames at all.
const WS_KEEPALIVE_SECS: u64 = 25;

fn ws_keepalive() -> tokio::time::Interval {
    // Tests shorten the silence limit (see ws_close), so a reading client must answer pings just as often.
    #[cfg(test)]
    let period = std::time::Duration::from_millis(500);
    #[cfg(not(test))]
    let period = std::time::Duration::from_secs(WS_KEEPALIVE_SECS);
    let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval
}

/// Seconds between status frames repeated on a video socket as a heartbeat.
const VIDEO_HEARTBEAT_SECS: u64 = 5;
/// A lagging viewer triggers at most one keyframe request in this time.
const LAG_KEYFRAME_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

fn video_heartbeat() -> tokio::time::Interval {
    let period = std::time::Duration::from_secs(VIDEO_HEARTBEAT_SECS);
    let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval
}

/// The status frame plus `"heartbeat": <seconds>`. The extra field tells the
/// page this agent repeats the frame on that beat, so silence for a few beats
/// means a dead connection. Older pages ignore the field.
fn status_with_heartbeat(frame: &VideoStatusFrame) -> String {
    status_with_link(frame, None)
}

/// A status frame before the pictures since the last keyframe: the next `pictures` are not new, they bring this viewer
/// to where the phone is. The page decodes all of them, however many wait.
fn status_with_catch_up(frame: &VideoStatusFrame, pictures: usize) -> String {
    let mut value = serde_json::from_str::<serde_json::Value>(&status_with_link(frame, None)).unwrap_or_default();
    if let Some(map) = value.as_object_mut() {
        map.insert("catchUp".into(), serde_json::json!(pictures));
    }
    value.to_string()
}

/// What one video socket has done, sent with its heartbeat so the page can tell where pictures stop: at the
/// phone (`sourceFrames` still), in the agent (`sourceFrames` moves, `sentFrames` does not), or in the page
/// (`sentFrames` moves, nothing arrives).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct LinkReport {
    pub source: crate::video::SourceStats,
    pub sent_frames: u64,
    pub held_back: u32,
    pub waiting_for_keyframe: bool,
    /// This phone's keyframe resets: sent, merged, deadlines missed, restarts, the one outstanding, the last latency.
    pub resets: crate::session::ResetStats,
}

fn status_with_link(frame: &VideoStatusFrame, link: Option<LinkReport>) -> String {
    let mut value = serde_json::to_value(frame).unwrap_or_else(|_| serde_json::json!({}));
    if let Some(map) = value.as_object_mut() {
        map.insert("heartbeat".into(), serde_json::json!(VIDEO_HEARTBEAT_SECS));
        map.insert("instance".into(), serde_json::json!(PROCESS.0));
        if let Some(link) = link {
            map.insert("sourceFrames".into(), serde_json::json!(link.source.frames));
            map.insert(
                "sourceIdleMs".into(),
                link.source.idle.map_or(serde_json::Value::Null, |d| serde_json::json!(d.as_millis() as u64)),
            );
            map.insert("sentFrames".into(), serde_json::json!(link.sent_frames));
            map.insert("heldBack".into(), serde_json::json!(link.held_back));
            map.insert("waitingForKeyframe".into(), serde_json::json!(link.waiting_for_keyframe));
            map.insert(
                "resets".into(),
                serde_json::json!({
                    "sent": link.resets.sent,
                    "merged": link.resets.merged,
                    "expired": link.resets.expired,
                    "escalated": link.resets.escalated,
                    "outstandingAttempt": link.resets.outstanding_attempt,
                    "lastLatencyMs": link.resets.last_latency_ms,
                }),
            );
        }
    }
    value.to_string()
}

fn ws_ping() -> Message {
    Message::Ping(Bytes::new())
}

pub fn router(state: AppState) -> Router {
    let auth = WebAuth::from_env();
    // Not a restriction, only a heads-up: with no password, anyone who can reach
    // the port can read the API token from /api/bootstrap and use every route.
    let loopback_only = matches!(
        crate::env::var("BIND").ok().as_deref().map(str::trim),
        Some("127.0.0.1" | "localhost")
    );
    if !loopback_only && !auth.password_required() {
        warn!(
            "ADBoard is listening on every network interface with no password set. Only this computer may use it until a password is set (Settings, Account, or ADBOARD_PASSWORD); ADBOARD_ALLOW_OPEN_LAN=1 opens it to the network"
        );
    }
    let auth = Arc::new(auth);
    web_auth::start(&auth);
    router_with_shared_auth(state, auth)
}

#[cfg(test)]
pub fn router_with_auth(state: AppState, auth: WebAuth) -> Router {
    router_with_shared_auth(state, Arc::new(auth))
}

/// Same, with the auth object shared (tests change access while the router runs).
pub fn router_with_shared_auth(state: AppState, auth: Arc<WebAuth>) -> Router {
    let cors = build_cors_layer();

    let mut router = Router::new()
        .route("/health", get(health))
        .route("/api/health", get(health))
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/session", get(session_status))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/account/password", post(change_password))
        .route("/api/login/passkey/options", post(passkey_login_options))
        .route("/api/login/passkey/verify", post(passkey_login_verify))
        .route("/api/account/passkeys", get(passkeys_list).post(passkey_register_finish))
        .route("/api/account/passkeys/options", post(passkey_register_options))
        .route(
            "/api/account/passkeys/{id}",
            axum::routing::patch(passkey_rename).delete(passkey_remove),
        )
        .route("/api/account/sessions/revoke-others", post(revoke_other_sessions))
        .route("/api/login/setup", post(login_setup))
        .route("/api/login/code", post(login_code))
        .route("/api/account/two-step", get(two_step_status))
        .route("/api/account/two-step/setup", post(two_step_setup))
        .route("/api/account/two-step/enable", post(two_step_enable))
        .route("/api/account/two-step/disable", post(two_step_disable))
        .route("/api/account/two-step/recovery-codes", post(two_step_recovery_codes))
        .route("/api/auth/log", get(auth_log_list))
        .route("/api/users", get(admin::users_list).post(admin::user_create))
        .route("/api/users/directory", get(admin::users_directory))
        .route(
            "/api/users/{id}",
            axum::routing::patch(admin::user_update).delete(admin::user_delete),
        )
        .route("/api/users/{id}/password", post(admin::user_reset_password))
        .route("/api/users/{id}/setup-link", post(admin::user_setup_link))
        .route("/api/users/{id}/passkeys", get(admin::user_passkeys))
        .route(
            "/api/users/{id}/passkeys/{passkey}",
            axum::routing::delete(admin::user_passkey_revoke),
        )
        .route("/api/users/{id}/two-step", axum::routing::delete(admin::user_two_step_reset))
        .route("/api/users/{id}/access", get(admin::user_access))
        .route("/api/groups", get(admin::groups_list).post(admin::group_create))
        .route(
            "/api/groups/{id}",
            axum::routing::patch(admin::group_update).delete(admin::group_delete),
        )
        .route("/api/groups/{id}/members", axum::routing::put(admin::group_members))
        .route(
            "/api/groups/{id}/access",
            get(admin::group_access).put(admin::group_grant),
        )
        .route(
            "/api/phones/{id}/access",
            get(admin::phone_access).put(admin::phone_grant),
        )
        .route("/api/phones/{id}/meta", axum::routing::put(admin::phone_meta))
        .route("/api/phones/{id}/groups", axum::routing::put(admin::phone_groups))
        .route("/api/auth/settings", get(access_settings_get).put(access_settings_put))
        .route("/api/auth/mcp", get(mcp_settings_get).put(mcp_settings_put))
        .route("/api/auth/mcp/token", post(mcp_token_create))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/{serial}/info", get(device_info_get))
        .route("/api/device-info", get(device_info_absent))
        .route(
            "/api/devices/wireless",
            get(list_wireless).post(add_wireless).delete(remove_wireless),
        )
        .route("/api/devices/wireless/qr", post(start_qr_pair))
        .route(
            "/api/devices/wireless/qr/{id}",
            get(qr_pair_status).delete(cancel_qr_pair),
        )
        .route("/api/hosts", get(list_hosts))
        .route(
            "/api/virtual-display",
            get(virtual_display_overview).put(set_virtual_display_limit),
        )
        .route(
            "/api/devices/{serial}/virtual-display",
            get(list_virtual_displays).post(create_virtual_display),
        )
        .route(
            "/api/virtual-display/{key}",
            axum::routing::delete(close_virtual_display).patch(keep_virtual_display),
        )
        .route(
            "/api/virtual-display/{key}/launch",
            post(launch_on_virtual_display),
        )
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{serial}", get(get_session))
        .route("/api/sessions/{serial}/start", post(start_session))
        .route("/api/sessions/{serial}/stop", post(stop_session))
        .route("/api/sessions/{serial}/restart", post(restart_session))
        .route("/api/follow", get(follow_get).post(follow_start))
        .route("/api/follow/{id}", axum::routing::delete(follow_stop))
        .route("/api/follow/{id}/steps", post(follow_step))
        .route("/api/follow/{id}/followers/{device_id}", post(follow_command))
        .route("/api/input/tap", post(input_tap))
        .route("/api/input/pointer", post(input_pointer))
        .route("/api/input/gesture", post(input_gesture))
        .route("/api/input/refresh", post(input_refresh))
        .route("/api/input/nav", post(input_nav))
        .route(
            "/api/input/install",
            post(input_install).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/device/command", post(device_command))
        .route(
            "/api/uploads/{id}",
            axum::routing::put(crate::uploads::put_chunk)
                .layer(DefaultBodyLimit::max(crate::uploads::MAX_CHUNK_BYTES)),
        )
        .route(
            "/api/device/push",
            post(device_push).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/device/pull", get(device_pull))
        .route("/api/shizuku/release", post(shizuku_release_fetch))
        .route("/api/node", get(node_get).put(node_put))
        .route("/api/controllers", get(controllers_list).post(controller_add))
        .route("/api/controllers/{id}", axum::routing::patch(controller_update).delete(controller_remove))
        .route("/api/controllers/{id}/test", post(controller_test))
        .route("/api/controllers/{id}/compare", post(controller_compare))
        .route("/api/controllers/{id}/sync", post(controller_sync))
        .route(
            "/api/host/files",
            get(crate::host_files::list_files)
                .delete(crate::host_files::delete_file)
                .post(crate::host_files::upload_file)
                .layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/host/files/raw", get(crate::host_files::raw_file))
        .route("/api/host/files/op", post(crate::host_files::apply_op))
        .route(
            "/api/scrcpy/options",
            get(scrcpy_options_get).post(scrcpy_options_set),
        )
        .route("/api/input/clipboard", post(clipboard_set))
        .route("/api/input/clipboard/pull", post(clipboard_pull))
        .route("/api/input/text", post(input_text))
        .route("/api/input/key", post(input_key))
        .route("/api/macro/runs", get(macro_runs_list).post(macro_run_start))
        .route("/api/macro/runs/{tab_id}/{action}", post(macro_run_action))
        .route("/api/macro/devices/{device_id}/{action}", post(macro_device_action))
        .route("/api/macro/queue/{action}", post(macro_queue_action))
        .route("/api/macro/cron", get(macro_cron_preview))
        .route("/api/macro/validate", post(flow_validate))
        .route("/api/macro/convert", post(flow_convert))
        .route("/api/macro/snapshot", post(flow_snapshot))
        .route("/api/macro/preview", post(flow_preview))
        .route("/api/macro/template", post(flow_template))
        .route("/api/macro/locate", post(flow_locate))
        .route("/api/macro/hooks", get(macro_hooks))
        .route("/api/macro/hooks/{id}", post(macro_hook_new).delete(macro_hook_remove))
        .route(
            "/api/diagnostics/video",
            post(video_problem_report).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/api/diagnostics/video-snapshot",
            post(video_diag::video_snapshot).layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/api/events", get(events_list))
        .route("/api/events/summary", get(events_summary))
        .route("/api/events/macros", get(events_macros))
        .route("/api/events/clear", post(events_clear))
        .route("/api/notifications", get(notifications_get).put(notifications_put))
        .route("/api/notifications/test", post(notifications_test))
        .route("/api/notifications/push", get(push_list).post(push_add))
        .route("/api/rules", get(rules_get).put(rules_put))
        .route("/api/notifications/push/{id}", axum::routing::delete(push_remove))
        .route("/api/quiet-cycle", get(quiet_cycle_get).put(quiet_cycle_put))
        .route("/api/quiet-cycle/stop", post(quiet_cycle_stop))
        .route("/api/ios/devices", get(ios_devices))
        .route("/api/ios/devices/{id}/restart", post(ios_restart))
        .route("/api/ios/devices/{id}/home", post(ios_home))
        .route("/api/ios/tools", get(ios_tools))
        .route("/api/ios/tools/{tool}/download", post(ios_tool_download))
        .route("/api/ocr/status", get(ocr_status))
        .route("/api/ocr/read", post(ocr_read))
        .route("/api/ocr/settings", axum::routing::put(ocr_settings))
        .route("/api/system/storage", get(crate::system_api::storage))
        .route("/api/system/open-folder", post(crate::system_api::open_folder))
        .route("/api/system/backup", post(crate::system_api::backup))
        .route("/api/system/instance", get(instance_settings))
        .route("/api/system/instance/check", post(instance_check).layer(DefaultBodyLimit::max(4 * 1024 * 1024)))
        .route("/api/system/instance/restore", post(instance_restore).layer(DefaultBodyLimit::max(4 * 1024 * 1024)))
        .route("/api/system/location", post(crate::system_api::set_location))
        .route("/api/apps/icon", get(crate::app_icon::app_icon))
        .route("/api/apps/meta", get(crate::app_icon::app_meta))
        .route("/api/store/{name}/history", get(store_history))
        .route("/api/store/{name}/restore", post(store_restore))
        .route(
            "/api/store/{name}",
            get(store_get)
                .put(store_put)
                .layer(DefaultBodyLimit::max(crate::shared_store::MAX_STORE_BYTES + 64 * 1024)),
        )
        .route("/ws", get(ws_upgrade))
        .route("/ws/events", get(ws_upgrade))
        .route("/ws/agent", get(ws_agent_upgrade))
        .route("/ws/devices/{serial}/video", get(ws_video_upgrade))
        .route("/ws/devices/{serial}/audio", get(ws_audio_upgrade))
        .route("/ws/devices/{serial}/logcat", get(ws_logcat_upgrade));

    if let Some(dir) = ui_dir() {
        info!(path = %dir.display(), "serving control UI at /");
        router = router.fallback_service(ServeDir::new(dir).append_index_html_on_directories(true));
    } else {
        warn!("no ui/index.html next to the executable — GET / has no page");
        router = router.route("/", get(ui_not_bundled));
    }

    let router = router
        .layer(middleware::from_fn_with_state(state.clone(), mode_gate))
        .layer(middleware::from_fn_with_state(state.clone(), authorize))
        .layer(middleware::from_fn_with_state(state.clone(), require_api_token))
        .layer(middleware::from_fn(auth_context))
        .layer(middleware::from_fn(legacy_headers))
        .layer(Extension(Arc::clone(&auth)))
        .layer(middleware::from_fn(cache_headers))
        .layer(middleware::from_fn(security_headers))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());
    // A macro's webhook has its own key and MCP its own sign-in, so they are added after the layers above, not under them.
    let router = router.route("/hooks/macro/{id}", post(macro_hook_called).layer(DefaultBodyLimit::max(64 * 1024)).with_state((state.clone(), Arc::clone(&auth))));
    crate::mcp::mount(router, &state, &auth)
}

fn build_cors_layer() -> CorsLayer {
    let origins = allowed_dev_origins();
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        // The dev UI on :3847 signs in against the agent on :3848 with a cookie.
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
            Method::PUT,
        ])
        .allow_headers(
            std::iter::once(header::CONTENT_TYPE)
                .chain(HEADER_SUFFIXES.iter().flat_map(|suffix| {
                    [format!("x-adboard-{suffix}"), format!("{LEGACY_HEADER_PREFIX}{suffix}")]
                }).filter_map(|name| HeaderName::from_bytes(name.as_bytes()).ok()))
                .collect::<Vec<_>>(),
        )
}

/// Legacy compatibility: copy `x-phonecontrol-<x>` request headers to
/// `x-adboard-<x>` (when the new one is absent), so handlers read one name.
async fn legacy_headers(mut request: Request, next: Next) -> Response {
    let headers = request.headers_mut();
    for suffix in HEADER_SUFFIXES {
        let new_name = format!("x-adboard-{suffix}");
        if headers.contains_key(new_name.as_str()) {
            continue;
        }
        let old = headers.get(format!("{LEGACY_HEADER_PREFIX}{suffix}").as_str()).cloned();
        if let (Some(value), Ok(name)) = (old, HeaderName::from_bytes(new_name.as_bytes())) {
            headers.insert(name, value);
        }
    }
    next.run(request).await
}

fn allowed_dev_origins() -> Vec<HeaderValue> {
    static ORIGINS: OnceLock<Vec<HeaderValue>> = OnceLock::new();
    ORIGINS
        .get_or_init(|| {
            let raw = crate::env::var("DEV_ORIGINS").unwrap_or_else(|_| {
                "http://127.0.0.1:3847,http://localhost:3847".into()
            });
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter_map(|s| HeaderValue::from_str(s).ok())
                .collect()
        })
        .clone()
}

/// Routes that decide for themselves (they check the session, the direct-local visit and the CSRF header, or
/// are what a signed-out browser needs).
fn path_is_open(path: &str) -> bool {
    matches!(
        path,
        "/health"
            | "/api/health"
            | "/api/bootstrap"
            | "/api/session"
            | "/api/login"
            | "/api/logout"
            | "/api/account/password"
    ) || path.starts_with("/api/login/")
        || path.starts_with("/api/account/")
        || path.starts_with("/api/auth/")
}

fn path_is_static_ui(path: &str) -> bool {
    !path.starts_with("/api/") && !path.starts_with("/ws/") && path != "/ws"
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// How long a video socket on a stream it just started waits for the first
/// frame before asking scrcpy for a fresh keyframe. A reset sent before
/// scrcpy's capture runs crashes its control thread (NullPointerException in
/// CaptureControl.reset) and the stream has to restart.
const FIRST_FRAME_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Wait until `rx` carries a video access unit, or `limit` passes.
async fn first_access_unit(rx: &mut tokio::sync::broadcast::Receiver<crate::video::VideoPacket>, limit: std::time::Duration) -> bool {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(crate::video::VideoPacket::AnnexB(_)) => return true,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return false,
            }
        }
    };
    tokio::time::timeout(limit, wait).await.unwrap_or(false)
}

/// Headers every response carries. The page is never shown inside another site's frame: a direct visit from this
/// computer is signed in by its address alone, so a hostile page could otherwise frame ADBoard and click for the person
/// (clickjacking). `nosniff` keeps a served file from being run as a page or script.
async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("content-security-policy", "frame-ancestors 'none'; base-uri 'self'; object-src 'none'"),
    ] {
        headers.entry(name).or_insert(HeaderValue::from_static(value));
    }
    response
}

/// Cache rules for Cloudflare and browsers. Hashed Next assets never change;
/// everything else (HTML, sw.js, manifest, RSC .txt) must revalidate so an
/// update is not hidden behind an edge cache. API responses are never cached.
async fn cache_headers(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let mut response = next.run(request).await;
    if response.headers().contains_key(header::CACHE_CONTROL) {
        return response;
    }
    let value = if path.starts_with("/api/") || path == "/health" {
        "no-store"
    } else if path == "/ws" || path.starts_with("/ws/") {
        return response;
    } else if path.starts_with("/_next/static/") && response.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    response
}

fn ui_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ui"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("ui"));
        candidates.push(cwd.join("dist/windows/ui"));
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

async fn ui_not_bundled() -> Html<&'static str> {
    Html(
        "<!doctype html><meta charset=\"utf-8\"><title>ADBoard</title>\
         <p>ADBoard is running, but the web UI was not found next to the executable.</p>\
         <p><a href=\"/health\">Health</a></p>",
    )
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let registered = if state.role() == Role::Controller {
        state.mesh().registered_count().await
    } else {
        0
    };
    Json(HealthResponse {
        status: "ok".into(),
        agent: "adboard-agent".into(),
        role: state.role(),
        host_id: state.host_id().into(),
        host_name: state.host_name().into(),
        adb: state.adb_availability(),
        scrcpy: state.scrcpy_availability(),
        inject: state.inject_mode(),
        port: state.inner.port,
        registered_hosts: registered,
        controller_link: (state.role() == Role::Agent).then(crate::mesh_client::link_status),
        instance: PROCESS.0.clone(),
        uptime_secs: PROCESS.1.elapsed().as_secs(),
        ready: crate::device_manager::fleet_ready(),
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: adboard_protocol::PROTOCOL_VERSION,
    })
}

/// This process's id (random, new at every start) and when it started.
static PROCESS: std::sync::LazyLock<(String, std::time::Instant)> =
    std::sync::LazyLock::new(|| (uuid::Uuid::new_v4().simple().to_string()[..12].to_string(), std::time::Instant::now()));

/// How long this process has been running.
pub(crate) fn uptime_secs() -> u64 {
    PROCESS.1.elapsed().as_secs()
}

/// Keep the per-phone history that video diagnostics snapshots include (see `video_diag`).
pub fn spawn_video_history(state: AppState) {
    video_diag::spawn_history(state);
}

/// Touch the process id at start, so uptime counts from the start and not from the first `/health`.
pub fn note_process_start() {
    std::sync::LazyLock::force(&PROCESS);
}

/// The phones this user may see, each with its groups, name and notes, and what they may do with it.
async fn list_devices(State(state): State<AppState>, ctx: Ctx) -> Json<Vec<serde_json::Value>> {
    let devices = state.list_devices().await;
    Json(guard::visible_devices(&ctx.snapshot(), &ctx.principal, &devices))
}

/// Hosts that have at least one phone this user may see, counting only those phones.
async fn list_hosts(State(state): State<AppState>, ctx: Ctx) -> Json<Vec<adboard_protocol::HostInfo>> {
    let devices = state.list_devices().await;
    Json(guard::visible_hosts(&state, &ctx.snapshot(), &ctx.principal, &devices).await)
}

async fn list_sessions(State(state): State<AppState>, ctx: Ctx) -> Json<Vec<SessionStatus>> {
    let devices = state.list_devices().await;
    Json(guard::visible_sessions(&state, &ctx.snapshot(), &ctx.principal, &devices).await)
}

async fn get_session(
    State(state): State<AppState>,
    Path(serial): Path<String>,
) -> Result<Json<SessionStatus>, (StatusCode, String)> {
    let serial = state
        .resolve_serial(&serial)
        .await
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(state.session_status(&serial).await))
}

async fn start_session(
    State(state): State<AppState>,
    Path(serial): Path<String>,
) -> Result<Json<SessionStatus>, (StatusCode, String)> {
    let serial = state
        .resolve_serial(&serial)
        .await
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    state
        .start_session(&serial)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn stop_session(
    State(state): State<AppState>,
    Path(serial): Path<String>,
) -> Result<Json<SessionStatus>, (StatusCode, String)> {
    let serial = state
        .resolve_serial(&serial)
        .await
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    state
        .stop_session(&serial)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn restart_session(
    State(state): State<AppState>,
    Path(serial): Path<String>,
) -> Result<Json<SessionStatus>, (StatusCode, String)> {
    let serial = state
        .resolve_serial(&serial)
        .await
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    state
        .restart_session(&serial)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn input_tap(
    State(state): State<AppState>,
    Json(body): Json<TapRequest>,
) -> Result<Json<adboard_protocol::TapBroadcast>, (StatusCode, String)> {
    state
        .handle_tap(body.mode, &body.target_ids, body.normalized)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn input_pointer(
    State(state): State<AppState>,
    Json(body): Json<PointerRequest>,
) -> Result<Json<adboard_protocol::TapBroadcast>, (StatusCode, String)> {
    state
        .handle_pointer(
            body.mode,
            &body.target_ids,
            body.phase,
            body.tool,
            body.normalized,
            body.frame_width,
            body.frame_height,
        )
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn input_gesture(
    State(state): State<AppState>,
    Json(body): Json<adboard_protocol::GestureRequest>,
) -> Result<Json<adboard_protocol::GestureResult>, (StatusCode, String)> {
    state
        .handle_gesture(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn header_list(headers: &HeaderMap, name: &str) -> Result<Vec<String>, (StatusCode, String)> {
    let raw = header_value(headers, name).unwrap_or_default();
    let ids: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        Err((StatusCode::BAD_REQUEST, format!("missing {name}")))
    } else {
        Ok(ids)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod auth_tests;

#[cfg(test)]
mod users_tests;


#[cfg(test)]
mod host_check_tests;

#[cfg(test)]
mod flow_tests;
