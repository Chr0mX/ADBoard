//! Chunked uploads so large files pass proxies with a per-request body cap
//! (Cloudflare Free/Pro: 100 MB). The browser sends `PUT /api/uploads/{id}`
//! chunks with `x-adboard-offset`, then calls the real endpoint (install,
//! push, host upload) with `x-adboard-upload: {id}` and an empty body.

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tokio::io::AsyncWriteExt;

pub const UPLOAD_HEADER: &str = "x-adboard-upload";
const OFFSET_HEADER: &str = "x-adboard-offset";
/// Same cap as a single-request upload.
pub const MAX_UPLOAD_BYTES: u64 = 256 * 1024 * 1024;
/// Per-chunk body limit (the browser sends 32 MB chunks).
pub const MAX_CHUNK_BYTES: usize = 64 * 1024 * 1024;
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);
/// What one signed-in person may have staged at once.
const MAX_STAGED_FILES: usize = 8;
const MAX_STAGED_BYTES: u64 = 1024 * 1024 * 1024;

fn valid_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Who may touch a staged file, as letters and digits only (`server`, `local`, or an account id). The owner is part of the
/// file name, so one signed-in person can neither append to nor consume another's upload even with its id.
fn owner_part(owner: &str) -> String {
    let clean: String = owner.chars().filter(char::is_ascii_alphanumeric).take(40).collect();
    if clean.is_empty() { "anon".into() } else { clean }
}

fn staged_prefix(owner: &str) -> String {
    format!("adboard-upload-{}-", owner_part(owner))
}

fn staged_path(owner: &str, id: &str) -> PathBuf {
    crate::paths::app_temp_dir().join(format!("{}{id}.part", staged_prefix(owner)))
}

/// How many staged files and bytes this owner has waiting.
fn staged_usage(owner: &str) -> (usize, u64) {
    let prefix = staged_prefix(owner);
    let Ok(entries) = std::fs::read_dir(crate::paths::app_temp_dir()) else {
        return (0, 0);
    };
    let mut usage = (0usize, 0u64);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(&prefix) && name.ends_with(".part") {
            usage.0 += 1;
            usage.1 += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    usage
}

fn remove_stale() {
    let Ok(entries) = std::fs::read_dir(crate::paths::app_temp_dir()) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !(name.starts_with("adboard-upload-") && name.ends_with(".part")) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > STALE_AFTER);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[derive(serde::Serialize)]
pub struct ChunkAck {
    received: u64,
}

pub async fn put_chunk(
    ctx: crate::api::Ctx,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ChunkAck>, (StatusCode, String)> {
    let offset: u64 = headers
        .get(OFFSET_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok())
        .ok_or((StatusCode::BAD_REQUEST, "missing x-adboard-offset".into()))?;
    stage_chunk(&ctx.owner_key(), &id, offset, &body).await.map(Json)
}

/// Append one chunk to `owner`'s staged upload `id`.
pub async fn stage_chunk(owner: &str, id: &str, offset: u64, body: &[u8]) -> Result<ChunkAck, (StatusCode, String)> {
    if !valid_id(id) {
        return Err((StatusCode::BAD_REQUEST, "invalid upload id".into()));
    }
    let path = staged_path(owner, id);
    if offset == 0 {
        remove_stale();
    }
    let current = tokio::fs::metadata(&path).await.map(|m| m.len()).unwrap_or(0);
    if offset != current {
        return Err((
            StatusCode::CONFLICT,
            format!("upload is at byte {current}, chunk starts at {offset}"),
        ));
    }
    if current + body.len() as u64 > MAX_UPLOAD_BYTES {
        let _ = tokio::fs::remove_file(&path).await;
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "upload is larger than 256 MB".into()));
    }
    // A signed-in person may keep a few uploads waiting, not the whole disk.
    let (files, bytes) = staged_usage(owner);
    let new_file = current == 0;
    if (new_file && files >= MAX_STAGED_FILES) || bytes + body.len() as u64 > MAX_STAGED_BYTES {
        if new_file {
            let _ = tokio::fs::remove_file(&path).await;
        }
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "too many uploads are waiting; finish or wait for them to expire".into()));
    }
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    file.write_all(body)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    file.flush()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(ChunkAck { received: current + body.len() as u64 })
}

/// The staged file named by `x-adboard-upload`, if the request names one: `Some(Err)` for a bad or missing id.
/// The file stays where it is; the caller moves or deletes it.
pub fn staged_upload(owner: &str, headers: &HeaderMap) -> Option<Result<PathBuf, (StatusCode, String)>> {
    let id = headers.get(UPLOAD_HEADER).and_then(|v| v.to_str().ok())?.trim();
    if !valid_id(id) {
        return Some(Err((StatusCode::BAD_REQUEST, "invalid upload id".into())));
    }
    let path = staged_path(owner, id);
    Some(if path.is_file() { Ok(path) } else { Err((StatusCode::BAD_REQUEST, "upload not found or expired".into())) })
}

/// The request body, or the staged upload named by `x-adboard-upload` read into memory (installs and pushes need the
/// bytes). A staged file is consumed (deleted) once read.
pub async fn request_body(owner: &str, headers: &HeaderMap, body: Bytes) -> Result<Bytes, (StatusCode, String)> {
    let Some(staged) = staged_upload(owner, headers) else {
        return Ok(body);
    };
    let path = staged?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| (StatusCode::BAD_REQUEST, "upload not found or expired".into()))?;
    let _ = tokio::fs::remove_file(&path).await;
    Ok(Bytes::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn staged_header(id: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(UPLOAD_HEADER, HeaderValue::from_str(id).unwrap());
        h
    }

    #[tokio::test]
    async fn chunks_assemble_in_order() {
        let id = format!("test-{}", uuid::Uuid::new_v4().simple());
        let _ = stage_chunk("ann", &id, 0, b"hello ").await.unwrap();
        // Out-of-order chunk is refused with the current position.
        let err = stage_chunk("ann", &id, 2, b"x").await.err().unwrap();
        assert_eq!(err.0, StatusCode::CONFLICT);
        let _ = stage_chunk("ann", &id, 6, b"world").await.unwrap();

        let body = request_body("ann", &staged_header(&id), Bytes::new()).await.unwrap();
        assert_eq!(&body[..], b"hello world");
        // Consumed: a second read fails.
        assert!(request_body("ann", &staged_header(&id), Bytes::new()).await.is_err());
    }

    #[tokio::test]
    async fn rejects_bad_ids_and_passes_plain_bodies() {
        assert!(stage_chunk("ann", "../etc", 0, b"").await.is_err());
        let body = request_body("ann", &HeaderMap::new(), Bytes::from_static(b"direct")).await.unwrap();
        assert_eq!(&body[..], b"direct");
    }

    #[tokio::test]
    async fn one_person_cannot_touch_anothers_staged_upload() {
        let id = format!("test-{}", uuid::Uuid::new_v4().simple());
        stage_chunk("ann", &id, 0, b"ann's bytes").await.unwrap();
        // Bob knows the id: his chunk starts a file of his own, and his read finds nothing of Ann's.
        stage_chunk("bob", &id, 0, b"bob's bytes").await.unwrap();
        assert!(staged_upload("carol", &staged_header(&id)).unwrap().is_err(), "carol has nothing staged under that id");
        let ann = request_body("ann", &staged_header(&id), Bytes::new()).await.unwrap();
        assert_eq!(&ann[..], b"ann's bytes");
        let bob = request_body("bob", &staged_header(&id), Bytes::new()).await.unwrap();
        assert_eq!(&bob[..], b"bob's bytes");
    }

    #[tokio::test]
    async fn a_person_can_stage_only_a_few_uploads_at_once() {
        let owner = format!("quota{}", uuid::Uuid::new_v4().simple());
        let ids: Vec<String> = (0..MAX_STAGED_FILES + 1).map(|i| format!("quota-{i}-{}", uuid::Uuid::new_v4().simple())).collect();
        for id in &ids[..MAX_STAGED_FILES] {
            stage_chunk(&owner, id, 0, b"x").await.unwrap();
        }
        let refused = stage_chunk(&owner, &ids[MAX_STAGED_FILES], 0, b"x").await.err().unwrap();
        assert_eq!(refused.0, StatusCode::PAYLOAD_TOO_LARGE);
        for id in &ids[..MAX_STAGED_FILES] {
            let _ = std::fs::remove_file(staged_path(&owner, id));
        }
    }
}
