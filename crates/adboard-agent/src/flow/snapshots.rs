//! Frozen screenshots for the studio: take one, then try areas and texts on
//! exactly that picture with the same crop, OCR and matching a run uses.
//! Kept in memory only, for a few minutes.

use super::matching::{self, Found};
use super::nodes::{self, Keep, UiNode};
use super::ports::{search_picture, Frame, LocalOcr, OcrEngine, OcrError};
use super::schema::{FindBy, MatchSpec, NodeSpec, Roi, Target, TemplateSpec};
use super::template;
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
    /// The app's elements, asked for when they are first needed.
    nodes: Option<Vec<UiNode>>,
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
    /// The app's elements in the area, for a step that looks for one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<UiNode>,
}

/// What to try on a snapshot.
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    #[serde(default)]
    pub roi: Option<Roi>,
    #[serde(default)]
    pub find: FindBy,
    #[serde(default, rename = "match")]
    pub matching: Option<MatchSpec>,
    #[serde(default)]
    pub template: Option<TemplateSpec>,
    #[serde(default)]
    pub node: Option<NodeSpec>,
}

impl Look {
    pub fn target(&self) -> Target<'_> {
        Target { find: self.find, matching: self.matching.as_ref(), template: self.template.as_ref(), node: self.node.as_ref() }
    }
}

/// What is on a phone's screen now, for a flow another host runs: where a picture is, or the app's elements.
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Located {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Found>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<UiNode>,
    /// The elements carry `clickable` and `depth` (an older ADBoard sends neither, and only the named ones).
    #[serde(default)]
    pub detailed: bool,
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
    let snapshot_id = keep(Kept { device_id, taken, width, height, kind, nodes: None });
    Ok(Snapshot { snapshot_id, width, height, image })
}

fn find_kept(snapshot_id: &str) -> Result<Kept, Failed> {
    kept().get(snapshot_id).filter(|k| k.taken.elapsed() < KEEP_FOR).cloned().ok_or(Failed::NoSnapshot)
}

/// The mock fleet's picture as pixels, so pictures can be cut from it and found on it.
fn mock_pixels(width: u32, height: u32) -> Result<RgbImage, Failed> {
    let shown = ((u64::from(MOCK_WIDTH) * u64::from(height.max(1)) / u64::from(width.max(1))) as u32).clamp(1, 4 * MOCK_WIDTH);
    mock_picture(MOCK_WIDTH, shown).and_then(|png| ocr::decode_png(&png)).map_err(Failed::Other)
}

/// `roi` of a snapshot as the picture of a step.
pub async fn cut(state: &AppState, snapshot_id: &str, roi: Roi) -> Result<TemplateSpec, Failed> {
    let shot = find_kept(snapshot_id)?;
    let pixels = match shot.kind {
        Kind::Host { host, id } => return ask_host(state, &host, "/api/macro/template", serde_json::json!({ "snapshotId": id, "roi": roi })).await,
        Kind::Mock => Arc::new(mock_pixels(shot.width, shot.height)?),
        Kind::Picture(pixels) => pixels,
    };
    tokio::task::spawn_blocking(move || template::cut(&pixels, roi.into()).map(|(image, _, _)| TemplateSpec { image, screen_width: pixels.width, screen_height: pixels.height, ..TemplateSpec::blank() }))
        .await
        .map_err(|e| Failed::Other(e.to_string()))?
        .map_err(Failed::Other)
}

/// Where a picture is on the screen now, or the app's named elements when none is given (every element with `every`).
pub async fn locate(state: &AppState, device_id: &str, roi: Area, picture: Option<TemplateSpec>, every: bool) -> Result<Located, Failed> {
    let device: Device = state.list_devices().await.into_iter().find(|d| d.id == device_id).ok_or(Failed::NoPhone)?;
    if device.status != DeviceStatus::Online {
        return Err(Failed::Other(format!("{} is offline", device.name)));
    }
    if !state.local_serial_set().await.contains(&device.serial) {
        let host = device.effective_host_id().to_string();
        return ask_host(state, &host, "/api/macro/locate", serde_json::json!({ "deviceId": device.id, "roi": roi, "template": picture, "every": every })).await;
    }
    let Some(spec) = picture else {
        let keep = if every { Keep::Every } else { Keep::Named };
        return Ok(Located { nodes: listed(state, &device, keep).await?.nodes, found: None, detailed: true });
    };
    let pixels = match shoot(state, device_id).await?.kind {
        Kind::Picture(pixels) => pixels,
        _ => Arc::new(mock_pixels(device.resolution.width, device.resolution.height)?),
    };
    let found = search_picture(Some(pixels), roi, spec).await.map_err(from_ocr)?;
    Ok(Located { found, nodes: Vec::new(), detailed: false })
}

/// The elements on the screen of a phone this computer has.
async fn elements(state: &AppState, device: &Device) -> Result<Vec<UiNode>, Failed> {
    Ok(listed(state, device, Keep::Named).await?.nodes)
}

/// The elements of a screen, and the screen's size when this computer took the picture.
#[derive(Debug)]
pub struct Listed {
    pub nodes: Vec<UiNode>,
    pub size: (u32, u32),
}

async fn listed(state: &AppState, device: &Device, keep: Keep) -> Result<Listed, Failed> {
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(Failed::Other("a virtual display has no list of elements: use text or a picture".into()));
    }
    let panel = (device.resolution.width, device.resolution.height);
    let Some(adb) = state.inner.adb_path.clone() else { return Ok(Listed { nodes: nodes::mock(), size: panel }) };
    if device.platform == Platform::Ios {
        return Err(Failed::Other("UI elements can only be read on an Android phone".into()));
    }
    // The size of the picture, not of the panel: a changed screen size counts in the elements too.
    let png = ocr::capture(&adb, &device.serial).await.map_err(Failed::Other)?;
    let size = tokio::task::spawn_blocking(move || ocr::decode_png(&png).map(|image| (image.width, image.height)))
        .await
        .map_err(|e| Failed::Other(e.to_string()))?
        .map_err(Failed::Other)?;
    let nodes = nodes::dump_keeping(&adb, &device.serial, size, keep).await.map_err(Failed::Other)?;
    Ok(Listed { nodes, size })
}

/// The elements on a phone's screen now, wherever the phone is.
pub async fn tree(state: &AppState, device_id: &str, keep: Keep) -> Result<Listed, Failed> {
    let device: Device = state.list_devices().await.into_iter().find(|d| d.id == device_id).ok_or(Failed::NoPhone)?;
    if device.status != DeviceStatus::Online {
        return Err(Failed::Other(format!("{} is offline", device.name)));
    }
    if state.local_serial_set().await.contains(&device.serial) {
        return listed(state, &device, keep).await;
    }
    let host = device.effective_host_id().to_string();
    let body = serde_json::json!({ "deviceId": device.id, "every": keep == Keep::Every });
    let theirs: Located = ask_host(state, &host, "/api/macro/locate", body).await?;
    if !theirs.detailed {
        return Err(Failed::Unavailable(format!("{host} runs an older ADBoard: update it first")));
    }
    // Positions are 0 to 1 of that screen; the panel size is the best this computer knows of it.
    Ok(Listed { nodes: theirs.nodes, size: (device.resolution.width, device.resolution.height) })
}

fn from_ocr(error: OcrError) -> Failed {
    match error {
        OcrError::Unavailable(m) => Failed::Unavailable(m),
        OcrError::Failed(m) => Failed::Other(m),
    }
}

fn shown(found: Vec<Found>) -> Vec<PreviewMatch> {
    found.into_iter().map(|m| PreviewMatch { text: m.text, similarity: m.similarity, confidence: m.confidence, area: m.area, line: m.line }).collect()
}

/// What is in the area of a snapshot (its lines, or the app's elements), and where `look` finds its target.
pub async fn preview(state: &AppState, snapshot_id: &str, look: Look) -> Result<Preview, Failed> {
    let shot = find_kept(snapshot_id)?;
    let device = state.list_devices().await.into_iter().find(|d| d.id == shot.device_id).ok_or(Failed::NoPhone)?;
    let area = look.roi.map(Area::from).unwrap_or(Area::FULL);
    if let Kind::Host { host, id } = &shot.kind {
        let mut body = serde_json::to_value(&look).map_err(|e| Failed::Other(e.to_string()))?;
        body["snapshotId"] = serde_json::Value::from(id.as_str());
        return ask_host(state, host, "/api/macro/preview", body).await;
    }
    match look.find {
        FindBy::Ocr => {}
        FindBy::TemplateMatch => {
            let spec = look.template.ok_or_else(|| Failed::Other("there is no picture to look for".into()))?;
            let pixels = match shot.kind {
                Kind::Picture(pixels) => pixels,
                _ => Arc::new(mock_pixels(shot.width, shot.height)?),
            };
            let found = search_picture(Some(pixels), area, spec).await.map_err(from_ocr)?;
            return Ok(Preview { lines: Vec::new(), matches: shown(found.into_iter().collect()), nodes: Vec::new() });
        }
        FindBy::UiNode => {
            let all = match shot.nodes {
                Some(nodes) => nodes,
                None => {
                    let nodes = elements(state, &device).await?;
                    if let Some(entry) = kept().get_mut(snapshot_id) {
                        entry.nodes = Some(nodes.clone());
                    }
                    nodes
                }
            };
            let matches = match look.node.filter(nodes::names_something) {
                Some(spec) => nodes::find(&all, area, &spec).map_err(Failed::Other)?,
                None => Vec::new(),
            };
            return Ok(Preview { lines: Vec::new(), matches: shown(matches), nodes: all });
        }
    }
    let lines: Vec<TextLine> = match shot.kind {
        Kind::Host { .. } => Vec::new(),
        Kind::Mock => ocr::mock_lines(area),
        Kind::Picture(pixels) => {
            let engine = tokio::task::spawn_blocking(ocr::engine).await.map_err(|e| Failed::Other(e.to_string()))?.map_err(|e| Failed::Unavailable(e.message))?;
            let frame = Frame { pixels: Some(pixels), width: shot.width, height: shot.height, captured_at: shot.taken };
            LocalOcr::shared(engine).read(&frame, area).await.map_err(from_ocr)?
        }
    };
    let matches = match look.matching.filter(MatchSpec::has_text) {
        Some(spec) => matching::find(&lines, &spec).map_err(Failed::Other)?,
        None => Vec::new(),
    };
    Ok(Preview {
        lines: lines.into_iter().map(|l| PreviewLine { text: l.text, area: l.area, confidence: l.confidence }).collect(),
        matches: shown(matches),
        nodes: Vec::new(),
    })
}
