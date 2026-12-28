//! What the engine needs from the world: screenshots, text reading, a way to
//! touch the phone, and somewhere to report. Each is a trait, so the engine
//! runs headless in tests; `adapters` has the real ones.

use super::matching::Found;
use super::nodes::UiNode;
use super::schema::{Point, TemplateSpec};
use super::template;
use crate::macro_runner::RunControl;
use crate::ocr::{self, Area, RgbImage, TextEngine, TextLine};
use adboard_protocol::{FlowEvent, FlowScreenshot};
use futures_util::future::BoxFuture;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::time::Instant;

/// One screenshot.
#[derive(Clone)]
pub struct Frame {
    /// `None` when the phone's own host reads it (a phone on another host).
    pub pixels: Option<Arc<RgbImage>>,
    /// Size in the current rotation.
    pub width: u32,
    pub height: u32,
    /// When the capture started, so the picture is no older than this.
    pub captured_at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameError {
    Offline,
    Failed(String),
}

pub trait FrameProvider: Send + Sync {
    fn connected(&self) -> BoxFuture<'_, bool>;
    fn grab(&self) -> BoxFuture<'_, Result<Frame, FrameError>>;

    /// A PNG of the screen, to keep. Here also for a phone whose pictures another host reads.
    fn picture(&self) -> BoxFuture<'_, Result<Shown, FrameError>> {
        Box::pin(async move {
            let frame = self.grab().await?;
            let pixels = frame.pixels.ok_or_else(|| FrameError::Failed("there is no picture".into()))?;
            Ok(Shown { png: encode(pixels).await.map_err(FrameError::Failed)?, captured_at: frame.captured_at })
        })
    }
}

/// A screenshot as a file holds it.
pub struct Shown {
    pub png: Vec<u8>,
    /// When the capture started.
    pub captured_at: Instant,
}

/// A frame as a PNG.
pub async fn encode(pixels: Arc<RgbImage>) -> Result<Vec<u8>, String> {
    tokio::task::spawn_blocking(move || crate::imaging::encode_png(&pixels)).await.map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, PartialEq)]
pub enum OcrError {
    /// No engine (models not installed); retrying cannot help.
    Unavailable(String),
    Failed(String),
}

/// Everything a flow can tell about a screen.
pub trait OcrEngine: Send + Sync {
    /// The lines in `roi` of the frame, as 0–1 of the whole screen.
    fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<TextLine>, OcrError>>;

    /// Where in `roi` of the frame the picture is.
    fn find_picture<'a>(&'a self, frame: &'a Frame, roi: Area, spec: &'a TemplateSpec) -> BoxFuture<'a, Result<Option<Found>, OcrError>> {
        Box::pin(search_picture(frame.pixels.clone(), roi, spec.clone()))
    }

    /// The elements the app lists now. `frame` was taken just before.
    fn elements<'a>(&'a self, _frame: &'a Frame) -> BoxFuture<'a, Result<Vec<UiNode>, OcrError>> {
        Box::pin(async { Err(OcrError::Unavailable("UI elements can only be read on an Android phone".into())) })
    }
}

/// Look for a picture on the blocking pool, two at a time: each uses a core for as long as it takes.
pub async fn search_picture(pixels: Option<Arc<RgbImage>>, roi: Area, spec: TemplateSpec) -> Result<Option<Found>, OcrError> {
    static GATE: Semaphore = Semaphore::const_new(2);
    let pixels = pixels.ok_or_else(|| OcrError::Failed("there is no picture to search".into()))?;
    let _permit = GATE.acquire().await.map_err(|e| OcrError::Failed(e.to_string()))?;
    tokio::task::spawn_blocking(move || template::find(&pixels, roi, &spec)).await.map_err(|e| OcrError::Failed(e.to_string()))?.map_err(OcrError::Failed)
}

/// Crop to the area, recognize, map back. One recognition at a time, on the
/// blocking pool, like every other read.
pub struct LocalOcr {
    pub engine: Arc<dyn TextEngine>,
    /// Who may recognize now; every reader of one engine shares its gate.
    pub gate: &'static Semaphore,
}

impl LocalOcr {
    pub fn shared(engine: Arc<dyn TextEngine>) -> Self {
        Self { gate: engine.gate(), engine }
    }
}

impl OcrEngine for LocalOcr {
    fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<TextLine>, OcrError>> {
        let pixels = frame.pixels.clone();
        let engine = self.engine.clone();
        let gate = self.gate;
        Box::pin(async move {
            let pixels = pixels.ok_or_else(|| OcrError::Failed("there is no picture to read".into()))?;
            let _permit = gate.acquire().await.map_err(|e| OcrError::Failed(e.to_string()))?;
            tokio::task::spawn_blocking(move || {
                let (part, offset) = ocr::crop(&pixels, roi)?;
                let found = engine.recognize(&part).map_err(|e| format!("text engine: {e}"))?;
                Ok::<_, String>(ocr::to_lines(found, offset, (pixels.width, pixels.height)))
            })
            .await
            .map_err(|e| OcrError::Failed(e.to_string()))?
            .map_err(OcrError::Failed)
        })
    }
}

/// Something to do to the phone, at 0–1 positions of its screen.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceAction {
    Press { point: Point, duration_ms: u64 },
    Swipe { from: Point, to: Point, duration_ms: u64 },
    Text(String),
    Key { name: String, code: u32 },
    OpenApp { package_name: String, activity: String, restart: bool },
}

impl DeviceAction {
    pub fn name(&self) -> &'static str {
        match self {
            DeviceAction::Press { duration_ms, .. } if *duration_ms >= super::schema::MIN_LONG_PRESS_MS => "longPress",
            DeviceAction::Press { .. } => "tap",
            DeviceAction::Swipe { .. } => "swipe",
            DeviceAction::Text(_) => "text",
            DeviceAction::Key { .. } => "key",
            DeviceAction::OpenApp { .. } => "openApp",
        }
    }
}

pub trait ActionSink: Send + Sync {
    /// Do it now. `screen` is the size of the screenshot the points came from;
    /// `control` stops a gesture part way when the run is stopped.
    fn perform<'a>(&'a self, action: DeviceAction, screen: (u32, u32), control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<(), String>>;
}

/// The dry run's sink. It holds nothing, so it can do nothing to a phone.
pub struct DryRunSink;

impl ActionSink for DryRunSink {
    fn perform<'a>(&'a self, _action: DeviceAction, _screen: (u32, u32), _control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

pub trait EventEmitter: Send + Sync {
    fn emit(&self, event: FlowEvent);
}

/// What a screenshot step can say about the phone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShotFacts {
    pub serial: String,
    /// What the hardware is, never what a ROM pretends it is.
    pub model: String,
    pub device: String,
}

/// What a screenshot step asks Discord for.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscordAsk {
    pub caption: String,
    pub cooldown_secs: u64,
    pub ignore_quiet_hours: bool,
}

/// What became of the wish to send a picture, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Fate {
    pub status: String,
    pub reason: Option<String>,
}

impl Fate {
    pub fn new(status: &str, reason: impl Into<Option<String>>) -> Self {
        Self { status: status.into(), reason: reason.into() }
    }
}

/// A picture to keep, with its name filled in.
pub struct ShotRequest {
    pub png: Vec<u8>,
    pub named: super::shots::Named,
    pub facts: ShotFacts,
    pub device_id: String,
    pub run_id: String,
    pub macro_id: String,
    pub macro_name: String,
    pub step_id: String,
    pub step: String,
    pub discord: Option<DiscordAsk>,
}

/// The part of keeping pictures a dry run may have: it only looks.
pub trait ShotFactsSource: Send + Sync {
    fn facts(&self) -> BoxFuture<'_, Result<ShotFacts, String>>;
    /// What would become of a picture for Discord now.
    fn would_send(&self, ask: &DiscordAsk) -> Fate;
}

/// Keeps pictures, and hands them to Discord without waiting for it.
pub trait ShotStore: Send + Sync {
    fn keep<'a>(&'a self, shot: ShotRequest, control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<FlowScreenshot, String>>;
}
