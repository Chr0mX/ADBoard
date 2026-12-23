//! Host file HTTP handlers (list, upload, delete, op, raw download).

use axum::body::Bytes;
use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use adboard_protocol::HostFileEntry;
use crate::api::Ctx;
use crate::auth_log;

#[derive(serde::Deserialize)]
pub struct HostPathQuery {
    #[serde(default)]
    pub path: String,
}

#[derive(serde::Deserialize)]
pub struct HostFileOpBody {
    pub op: String,
    pub path: String,
    #[serde(default)]
    pub dest: String,
}

pub async fn list_files(
    Query(query): Query<HostPathQuery>,
) -> Result<Json<Vec<HostFileEntry>>, (StatusCode, String)> {
    let root = crate::device_ops::files_root();
    let dir = crate::device_ops::host_path(&root, &query.path)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let mut entries = Vec::new();
    let read = std::fs::read_dir(&dir).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        let meta = item.metadata().ok();
        let rel = if query.path.is_empty() {
            name.clone()
        } else {
            format!("{}/{}", query.path.trim_matches('/'), name)
        };
        entries.push(HostFileEntry {
            name,
            path: rel,
            dir: meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
            size: meta.map(|m| m.len()).unwrap_or(0),
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Json(entries))
}

pub async fn delete_file(
    ctx: Ctx,
    Query(query): Query<HostPathQuery>,
) -> Result<StatusCode, (StatusCode, String)> {
    if query.path.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "path is required".into()));
    }
    if crate::device_ops::is_root_rel(&query.path) {
        return Err((
            StatusCode::BAD_REQUEST,
            "refusing to delete the file root".into(),
        ));
    }
    let root = crate::device_ops::files_root();
    let path = crate::device_ops::host_path(&root, &query.path)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if path == root {
        return Err((
            StatusCode::BAD_REQUEST,
            "refusing to delete the file root".into(),
        ));
    }
    let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    ctx.audit(auth_log::FILE_ACTION, &query.path, "host delete", if removed.is_ok() { "ok" } else { "failed" });
    removed.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn upload_file(
    ctx: Ctx,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<HostFileEntry>, (StatusCode, String)> {
    // A large upload arrives as staged chunks on disk; it is moved into place, never read into memory.
    let staged = crate::uploads::staged_upload(&ctx.owner_key(), &headers).transpose()?;
    let filename =
        header_value(&headers, "x-adboard-filename").unwrap_or_else(|| "upload.bin".into());
    let dir = header_value(&headers, "x-adboard-dir").unwrap_or_else(|| "Downloads".into());
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err((StatusCode::BAD_REQUEST, "invalid filename".into()));
    }
    let root = crate::device_ops::files_root();
    let rel = format!("{}/{}", dir.trim_matches('/'), filename);
    let path =
        crate::device_ops::host_path(&root, &rel).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    }
    let written: std::io::Result<u64> = match &staged {
        Some(from) => move_file(from, &path).await,
        None => tokio::fs::write(&path, &body).await.map(|()| body.len() as u64),
    };
    ctx.audit(
        auth_log::FILE_ACTION,
        &rel,
        "host upload",
        &format!("{} bytes: {}", written.as_ref().map_or(0, |n| *n), if written.is_ok() { "ok" } else { "failed" }),
    );
    let size = written.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(HostFileEntry {
        name: filename,
        path: rel,
        dir: false,
        size,
    }))
}

/// Move `from` to `to` (a rename, or a copy and delete across drives); returns the size.
async fn move_file(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<u64> {
    if tokio::fs::rename(from, to).await.is_err() {
        tokio::fs::copy(from, to).await?;
        let _ = tokio::fs::remove_file(from).await;
    }
    Ok(tokio::fs::metadata(to).await?.len())
}

pub async fn apply_op(
    ctx: Ctx,
    Json(body): Json<HostFileOpBody>,
) -> Result<Json<HostFileEntry>, (StatusCode, String)> {
    let root = crate::device_ops::files_root();
    let applied = crate::device_ops::apply_host_op(&root, &body.op, &body.path, &body.dest);
    let note = if body.dest.is_empty() { body.path.clone() } else { format!("{} to {}", body.path, body.dest) };
    ctx.audit(auth_log::FILE_ACTION, &body.path, &format!("host {}", body.op), &format!("{note}: {}", if applied.is_ok() { "ok" } else { "failed" }));
    let rel = applied.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let full = crate::device_ops::host_path(&root, &rel).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let meta = std::fs::metadata(&full).ok();
    let name = full
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&rel)
        .to_string();
    Ok(Json(HostFileEntry {
        name,
        path: rel,
        dir: meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
        size: meta.map(|m| m.len()).unwrap_or(0),
    }))
}

/// Download or play a file from the ADBoard files folder. Served by `ServeFile`, so `Range` requests get
/// `206 Partial Content` with `Content-Range`, `Accept-Ranges`, `ETag` and `Last-Modified`, and the file is
/// streamed from disk instead of being read into memory.
pub async fn raw_file(
    ctx: Ctx,
    Query(query): Query<HostPathQuery>,
    request: axum::extract::Request,
) -> Result<Response, (StatusCode, String)> {
    use tower::ServiceExt;
    let root = crate::device_ops::files_root();
    let path = crate::device_ops::host_path(&root, &query.path)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if !path.is_file() {
        return Err((StatusCode::NOT_FOUND, "no such file".into()));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .replace(['"', '\\', '\r', '\n'], "_");
    // One entry per download, not per Range request (a video player asks many times).
    if !request.headers().get(axum::http::header::RANGE).and_then(|v| v.to_str().ok()).is_some_and(|v| !v.starts_with("bytes=0-")) {
        ctx.audit(auth_log::FILE_ACTION, &query.path, "host download", "");
    }
    let mut response = tower_http::services::ServeFile::new(path)
        .oneshot(request)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(axum::body::Body::new);
    if let Ok(value) = axum::http::HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        response.headers_mut().insert(axum::http::header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}
