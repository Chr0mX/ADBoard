//! Frozen screenshots for the studio: take one, then try areas and texts on
//! exactly that picture with the same crop, OCR and matching a run uses.
//! Kept in memory only, for a few minutes.

use super::matching;
use super::ports::{Frame, LocalOcr, OcrEngine, OcrError};
use super::schema::{MatchSpec, Roi};
use crate::device_manager::AppState;
use crate::ocr::{self, Area, RgbImage, TextLine};
use adboard_protocol::{Device, DeviceStatus, Platform};
use base64::Engine as _;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

const KEEP_FOR: Duration = Duration::from_secs(5 * 60);
const MAX_KEPT: usize = 16;
/// The mock fleet's picture is drawn this wide.
const MOCK_WIDTH: u32 = 360;

#[derive(Clone)]
enum Kind {
    Picture(Arc<RgbImage>),
    /// The mock fleet: the same sample text on every phone.
    Mock,
    /// Taken by the phone's own host, under its id there.
    Host { host: String, id: String },
}

#[derive(Clone)]
struct Kept {
    device_id: String,
    taken: Instant,
    width: u32,
    height: u32,
    kind: Kind,
}

fn kept() -> std::sync::MutexGuard<'static, HashMap<String, Kept>> {
    static KEPT: OnceLock<Mutex<HashMap<String, Kept>>> = OnceLock::new();
    KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn keep(entry: Kept) -> String {
    let id = format!("shot-{}", uuid::Uuid::new_v4().simple());
    let mut all = kept();
    all.retain(|_, k| k.taken.elapsed() < KEEP_FOR);
    while all.len() >= MAX_KEPT {
        let Some(oldest) = all.iter().min_by_key(|(_, k)| k.taken).map(|(id, _)| id.clone()) else { break };
        all.remove(&oldest);
    }
    all.insert(id.clone(), entry);
    id
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub snapshot_id: String,
    pub width: u32,
    pub height: u32,
    /// `data:image/png;base64,…`
    pub image: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLine {
    pub text: String,
    #[serde(rename = "box")]
    pub area: Area,
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewMatch {
    pub text: String,
    pub similarity: f64,
    pub confidence: Option<f32>,
    #[serde(rename = "box")]
    pub area: Area,
    /// Index into `lines`.
    pub line: usize,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub lines: Vec<PreviewLine>,
    pub matches: Vec<PreviewMatch>,
}

#[derive(Debug)]
pub enum Failed {
    NoPhone,
    /// The snapshot expired or was never taken.
    NoSnapshot,
    /// Text reading is not set up.
    Unavailable(String),
    Other(String),
}

/// Ask the host that has the phone, with the agent's own token.
async fn ask_host<T: serde::de::DeserializeOwned>(state: &AppState, host: &str, path: &str, body: serde_json::Value) -> Result<T, Failed> {
    let base = state.inner.mesh.http_base(host).await.ok_or_else(|| Failed::Other(format!("host {host} cannot be reached")))?;
    let url = format!("{}{path}", base.trim_end_matches('/'));
    let body = serde_json::to_vec(&body).map_err(|e| Failed::Other(e.to_string()))?;
    let (status, text) = crate::device_manager::http_post_bytes(&url, &[("Content-Type", "application/json"), ("x-adboard-token", state.api_token())], &body)
        .await
        .map_err(Failed::Other)?;
    if !(200..300).contains(&status) {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .unwrap_or_else(|| format!("HTTP {status}"));
        let message = format!("{host}: {message}");
        return Err(match status {
            404 => Failed::NoSnapshot,
            503 => Failed::Unavailable(message),
            _ => Failed::Other(message),
        });
    }
    serde_json::from_str(&text).map_err(|e| Failed::Other(format!("{host}: {e}")))
}

fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

/// Grey bars where the mock phone's lines are (there is no font to draw them).
fn mock_picture(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut pixels = vec![24u8; (width * height * 3) as usize];
    for line in ocr::mock_lines(Area::FULL) {
        let a = line.area;
        let (x0, x1) = ((a.x * f64::from(width)) as u32, ((a.x + a.width) * f64::from(width)).min(f64::from(width)) as u32);
        let (y0, y1) = ((a.y * f64::from(height)) as u32, ((a.y + a.height) * f64::from(height)).min(f64::from(height)) as u32);
        for row in y0..y1 {
            pixels[((row * width + x0) * 3) as usize..((row * width + x1) * 3) as usize].fill(72);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&pixels).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// The screen now, wherever the phone is: what [`take`] keeps, and a PNG of it.
struct Shot {
    device_id: String,
    kind: Kind,
    /// The screen's own size (the mock picture is drawn smaller).
    width: u32,
    height: u32,
    png: Vec<u8>,
}

async fn shoot(state: &AppState, device_id: &str) -> Result<Shot, Failed> {
    let device: Device = state.list_devices().await.into_iter().find(|d| d.id == device_id).ok_or(Failed::NoPhone)?;
    if device.status != DeviceStatus::Online {
        return Err(Failed::Other(format!("{} is offline", device.name)));
    }
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(Failed::Other(crate::virtual_display::NO_PICTURE.into()));
    }
    let shot = |kind, width, height, png| Shot { device_id: device.id.clone(), kind, width, height, png };
    if !state.local_serial_set().await.contains(&device.serial) {
        let host = device.effective_host_id().to_string();
        let theirs: Snapshot = ask_host(state, &host, "/api/macro/snapshot", serde_json::json!({ "deviceId": device.id })).await?;
        let png = theirs
            .image
            .strip_prefix("data:image/png;base64,")
            .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
            .ok_or_else(|| Failed::Other(format!("{host} did not send a picture")))?;
        return Ok(shot(Kind::Host { host, id: theirs.snapshot_id }, theirs.width, theirs.height, png));
    }
    let Some(adb) = state.inner.adb_path.clone() else {
        let (width, height) = (device.resolution.width.max(1), device.resolution.height.max(1));
        let shown = ((u64::from(MOCK_WIDTH) * u64::from(height) / u64::from(width)) as u32).clamp(1, 4 * MOCK_WIDTH);
        let png = tokio::task::spawn_blocking(move || mock_picture(MOCK_WIDTH, shown)).await.map_err(|e| Failed::Other(e.to_string()))?.map_err(Failed::Other)?;
        return Ok(shot(Kind::Mock, width, height, png));
    };
    if device.platform == Platform::Ios {
        return Err(Failed::Other("Flows cannot read an iPhone's screen yet".into()));
    }
    let png = ocr::capture(&adb, &device.serial).await.map_err(Failed::Other)?;
    let (image, png) = tokio::task::spawn_blocking(move || ocr::decode_png(&png).map(|image| (image, png)))
        .await
        .map_err(|e| Failed::Other(e.to_string()))?
        .map_err(Failed::Other)?;
    let (width, height) = (image.width, image.height);
    Ok(shot(Kind::Picture(Arc::new(image)), width, height, png))
}

/// A PNG of the screen now, for a caller that keeps nothing here (the MCP server).
pub async fn picture(state: &AppState, device_id: &str) -> Result<Vec<u8>, Failed> {
    Ok(shoot(state, device_id).await?.png)
}

pub async fn take(state: &AppState, device_id: &str) -> Result<Snapshot, Failed> {
    let taken = Instant::now();
    let Shot { device_id, kind, width, height, png } = shoot(state, device_id).await?;
    let image = data_url(&png);
    let snapshot_id = keep(Kept { device_id, taken, width, height, kind });
    Ok(Snapshot { snapshot_id, width, height, image })
}

/// The lines in `roi` of a snapshot, and where `spec` finds its texts.
pub async fn preview(state: &AppState, snapshot_id: &str, roi: Option<Roi>, spec: Option<MatchSpec>) -> Result<Preview, Failed> {
    let shot = kept().get(snapshot_id).filter(|k| k.taken.elapsed() < KEEP_FOR).cloned().ok_or(Failed::NoSnapshot)?;
    if !state.list_devices().await.iter().any(|d| d.id == shot.device_id) {
        return Err(Failed::NoPhone);
    }
    let area = roi.map(Area::from).unwrap_or(Area::FULL);
    let lines: Vec<TextLine> = match shot.kind {
        Kind::Host { host, id } => return ask_host(state, &host, "/api/macro/preview", serde_json::json!({ "snapshotId": id, "roi": roi, "match": spec })).await,
        Kind::Mock => ocr::mock_lines(area),
        Kind::Picture(pixels) => {
            let engine = tokio::task::spawn_blocking(ocr::engine).await.map_err(|e| Failed::Other(e.to_string()))?.map_err(|e| Failed::Unavailable(e.message))?;
            let frame = Frame { pixels: Some(pixels), width: shot.width, height: shot.height, captured_at: shot.taken };
            LocalOcr::shared(engine).read(&frame, area).await.map_err(|e| match e {
                OcrError::Unavailable(m) => Failed::Unavailable(m),
                OcrError::Failed(m) => Failed::Other(m),
            })?
        }
    };
    let matches = match &spec {
        Some(spec) => matching::find(&lines, spec).map_err(Failed::Other)?,
        None => Vec::new(),
    };
    Ok(Preview {
        lines: lines.into_iter().map(|l| PreviewLine { text: l.text, area: l.area, confidence: l.confidence }).collect(),
        matches: matches.into_iter().map(|m| PreviewMatch { text: m.text, similarity: m.similarity, confidence: m.confidence, area: m.area, line: m.line }).collect(),
    })
}
