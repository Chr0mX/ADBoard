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
