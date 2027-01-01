//! Input and device routes: video refresh, scrcpy options, clipboard, text and key input, APK install, and the device command, push and pull endpoints.
use super::*;
use crate::auth_log;

pub(super) async fn input_refresh(
    State(state): State<AppState>,
    Json(body): Json<VideoRefreshRequest>,
) -> Result<Json<ClipboardResponse>, (StatusCode, String)> {
    state
        .handle_video_refresh(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn input_nav(
    State(state): State<AppState>,
    Json(body): Json<NavRequest>,
) -> Result<Json<adboard_protocol::NavBroadcast>, (StatusCode, String)> {
    state
        .handle_nav(body.mode, &body.target_ids, body.action.action_type)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn scrcpy_options_get(
    State(state): State<AppState>,
) -> Json<ScrcpyOptionsResponse> {
    let prefs = state.inner.sessions.prefs().await;
    Json(ScrcpyOptionsResponse {
        quality: prefs.quality,
        codec: Some(prefs.codec),
        audio: prefs.audio,
        screen_off: prefs.screen_off,
        max_size: prefs.max_size,
        video_bit_rate: prefs.video_bit_rate,
        max_fps: prefs.max_fps,
        restarted: Vec::new(),
        results: Vec::new(),
    })
}

pub(super) async fn scrcpy_options_set(
    State(state): State<AppState>,
    Json(body): Json<ScrcpyOptionsRequest>,
) -> Result<Json<ScrcpyOptionsResponse>, (StatusCode, String)> {
    state
        .handle_scrcpy_options(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn clipboard_set(
    State(state): State<AppState>,
    Json(body): Json<ClipboardSetRequest>,
) -> Result<Json<ClipboardResponse>, (StatusCode, String)> {
    state
        .handle_clipboard_set(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn input_text(
    State(state): State<AppState>,
    Json(body): Json<TextInjectRequest>,
) -> Result<Json<ClipboardResponse>, (StatusCode, String)> {
    state
        .handle_text(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn input_key(
    State(state): State<AppState>,
    Json(body): Json<KeyInjectRequest>,
) -> Result<Json<ClipboardResponse>, (StatusCode, String)> {
    state
        .handle_key(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn clipboard_pull(
    State(state): State<AppState>,
    Json(body): Json<ClipboardPullRequest>,
) -> Result<Json<ClipboardResponse>, (StatusCode, String)> {
    state
        .handle_clipboard_pull(body)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

/// Names an APK that is already in the Files folder (percent-encoded path); the request then has no body.
const HOST_FILE_HEADER: &str = "x-adboard-host-file";

/// The APK named by `x-adboard-host-file`: its file name and bytes. Files is a Global Admin's, so this is too.
async fn host_apk(ctx: &Ctx, path: &str) -> Result<(String, Bytes), (StatusCode, String)> {
    if ctx.require_admin("install from Files").is_err() {
        return Err((StatusCode::FORBIDDEN, "Installing from Files needs a Global Admin.".into()));
    }
    let bad = |why: String| (StatusCode::BAD_REQUEST, why);
    let path = crate::device_ops::host_path(&crate::device_ops::files_root(), &percent_decode(path)).map_err(bad)?;
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
    let meta = tokio::fs::metadata(&path).await.map_err(|_| bad(format!("{name} is not in Files any more")))?;
    if !meta.is_file() {
        return Err(bad("only .apk files can be installed".into()));
    }
    if meta.len() > crate::uploads::MAX_UPLOAD_BYTES {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "the APK is larger than 256 MB".into()));
    }
    let bytes = tokio::fs::read(&path).await.map_err(|e| bad(e.to_string()))?;
    Ok((name, Bytes::from(bytes)))
}

/// Raw APK body, a staged upload, or a file in Files. Headers name the file, the control mode, and the same target ids nav uses.
pub(super) async fn input_install(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<InstallBroadcast>, (StatusCode, String)> {
    let (filename, body) = match header_str(&headers, HOST_FILE_HEADER) {
        Some(path) => host_apk(&ctx, path).await?,
        None => (
            header_str(&headers, "x-adboard-filename").unwrap_or("").to_string(),
            crate::uploads::request_body(&ctx.owner_key(), &headers, body).await?,
        ),
    };
    let filename = filename.as_str();
    let mode = header_str(&headers, "x-adboard-mode").unwrap_or("selected");
    let targets = header_str(&headers, "x-adboard-targets").unwrap_or("");
    validate_apk_upload(filename, &body).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let mode = parse_control_mode(mode).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let target_ids: Vec<String> = targets
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    if target_ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "no install targets".into()));
    }
    let result = state
        .handle_install(mode, &target_ids, filename.trim(), &body)
        .await;
    ctx.audit(
        auth_log::FILE_ACTION,
        &target_ids.join(","),
        "install",
        &format!("{} ({} bytes): {}", filename.trim(), body.len(), if result.is_ok() { "ok" } else { "failed" }),
    );
    if let Ok(broadcast) = &result {
        crate::events::record_install(filename.trim(), &broadcast.targets);
    }
    result.map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

pub(super) fn parse_control_mode(value: &str) -> Result<ControlMode, String> {
    match value.trim() {
        "selected" => Ok(ControlMode::Selected),
        "multi" => Ok(ControlMode::Multi),
        "all" => Ok(ControlMode::All),
        other => Err(format!("unknown control mode: {other}")),
    }
}

pub(crate) fn validate_apk_upload(filename: &str, bytes: &[u8]) -> Result<(), String> {
    let name = filename.trim();
    let bad_name = name.is_empty()
        || name.len() > 180
        || name.contains(['/', '\\', '\0', '\r', '\n', ':'])
        || !name.to_ascii_lowercase().ends_with(".apk");
    let bad_bytes =
        bytes.len() < 4 || bytes[0] != b'P' || bytes[1] != b'K' || bytes[2] != 3 || bytes[3] != 4;
    if bad_name || bad_bytes {
        return Err("only .apk files can be installed".into());
    }
    Ok(())
}

/// Download the latest Shizuku-Next APK (or confirm the cached one) before installing it on phones.
pub(super) async fn shizuku_release_fetch(ctx: Ctx) -> Result<Json<crate::shizuku_release::Release>, (StatusCode, String)> {
    let fetched = crate::shizuku_release::ensure().await;
    if let Ok((release, _)) = &fetched {
        if !release.cached {
            ctx.audit(auth_log::FILE_ACTION, "", "download", &format!("Shizuku-Next {}", release.apk.tag));
        }
    }
    fetched.map(|(release, _)| Json(release)).map_err(|e| (StatusCode::BAD_GATEWAY, e))
}

pub(super) async fn device_command(
    State(state): State<AppState>,
    ctx: Ctx,
    Json(body): Json<DeviceCommandRequest>,
) -> Result<Json<adboard_protocol::DeviceCommandResponse>, (StatusCode, String)> {
    let (op, arg, arg2) = (body.op.clone(), body.arg.clone(), body.arg2.clone());
    let targets = body.target_ids.join(",");
    // Status reads of Shizuku and the phone tweaks change nothing, and neither do diagnostics.
    let read_only = match op.as_str() {
        "shizuku" => !matches!(body.arg.as_deref(), Some("start" | "install" | "reinstall")),
        "diag" | "deviceInfo" => true,
        "forcePortrait" => crate::force_portrait::only_reads(body.arg.as_deref()),
        "tweak" => matches!(body.arg2.as_deref(), None | Some("status")),
        _ => false,
    };
    let result = state.handle_command(body).await;
    if let (Ok(response), false) = (&result, read_only) {
        crate::events::record_command(&op, arg.as_deref(), &response.results);
    }
    if !read_only && !op_is_read_only(op.trim()) {
        // Paths and package names are worth keeping; typed text, shell commands and clipboard are not.
        let detail = match op.trim() {
            "delete" | "rename" | "mkdir" | "copy" | "uninstall" | "launch" | "forceStop" | "clearData" => arg.unwrap_or_default(),
            // on strict, on, off
            "forcePortrait" => [arg, arg2].into_iter().flatten().collect::<Vec<_>>().join(" "),
            // The second argument says what was done to the app: suspend, disable, uninstallUser, ...
            "appState" => format!("{} {}", arg2.unwrap_or_default(), arg.unwrap_or_default()),
            _ => String::new(),
        };
        let outcome = match &result {
            Ok(response) if response.results.iter().all(|r| r.ok) => "ok",
            Ok(_) => "failed on some phones",
            Err(_) => "failed",
        };
        let note = if detail.trim().is_empty() { outcome.to_string() } else { format!("{}: {outcome}", detail.trim()) };
        ctx.audit(auth_log::DEVICE_ACTION, &targets, op.trim(), &note);
    }
    result.map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn device_push(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<adboard_protocol::DeviceCommandResponse>, (StatusCode, String)> {
    let body = crate::uploads::request_body(&ctx.owner_key(), &headers, body).await?;
    let targets = header_list(&headers, "x-adboard-targets")?;
    let filename =
        header_value(&headers, "x-adboard-filename").unwrap_or_else(|| "upload.bin".into());
    let dest =
        header_value(&headers, "x-adboard-dest").unwrap_or_else(|| "/sdcard/Download/".into());
    if filename.contains('/') || filename.contains('\\') {
        return Err((StatusCode::BAD_REQUEST, "invalid filename".into()));
    }
    let pushed = state
        .push_file(
            &targets,
            &filename,
            &dest,
            &body,
            crate::device_ops::Conflict::parse(
                &header_value(&headers, "x-adboard-conflict").unwrap_or_default(),
            ),
        )
        .await;
    ctx.audit(
        auth_log::FILE_ACTION,
        &targets.join(","),
        "push",
        &format!("{filename} ({} bytes) to {dest}: {}", body.len(), if pushed.is_ok() { "ok" } else { "failed" }),
    );
    pushed.map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

pub(super) async fn device_pull(
    State(state): State<AppState>,
    ctx: Ctx,
    Query(query): Query<PullQuery>,
) -> Result<Response, (StatusCode, String)> {
    let pulled = state.pull_file(&query.device_id, &query.path).await;
    ctx.audit(auth_log::FILE_ACTION, &query.device_id, "pull", &format!("{}: {}", query.path, if pulled.is_ok() { "ok" } else { "failed" }));
    let (name, staged) = pulled.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    // Streamed from the temporary file, so a multi-gigabyte video does not sit in the agent's memory. The file goes away
    // when the body is finished or the browser disconnects.
    let file = tokio::fs::File::open(staged.path())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let length = file.metadata().await.map(|m| m.len()).ok();
    let stream = futures_util::stream::unfold((file, staged), |(mut file, staged)| async move {
        use tokio::io::AsyncReadExt;
        let mut chunk = vec![0u8; 64 * 1024];
        match file.read(&mut chunk).await {
            Ok(0) => None,
            Ok(n) => {
                chunk.truncate(n);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(chunk)), (file, staged)))
            }
            Err(error) => Some((Err(error), (file, staged))),
        }
    });
    // A quote, backslash or line break in the phone's file name must not end the quoted filename early.
    let name = name.replace(['"', '\\', '\r', '\n'], "_");
    let mut response = Response::builder()
        .header("content-type", "application/octet-stream")
        .header(
            "content-disposition",
            format!("attachment; filename=\"{name}\""),
        );
    if let Some(length) = length {
        response = response.header("content-length", length);
    }
    response
        .body(axum::body::Body::from_stream(stream))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(serde::Deserialize)]
pub(super) struct PullQuery {
    #[serde(rename = "deviceId")]
    device_id: String,
    path: String,
}
