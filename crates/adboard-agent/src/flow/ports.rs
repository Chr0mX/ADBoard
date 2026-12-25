//! What the engine needs from the world: screenshots, text reading, a way to
//! touch the phone, and somewhere to report. Each is a trait, so the engine
//! runs headless in tests; `adapters` has the real ones.

use super::schema::Point;
use crate::macro_runner::RunControl;
use crate::ocr::{self, Area, RgbImage, TextEngine, TextLine};
use adboard_protocol::FlowEvent;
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
}

#[derive(Debug, Clone, PartialEq)]
pub enum OcrError {
    /// No engine (models not installed); retrying cannot help.
    Unavailable(String),
    Failed(String),
}

pub trait OcrEngine: Send + Sync {
    /// The lines in `roi` of the frame, as 0–1 of the whole screen.
    fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<TextLine>, OcrError>>;
}

/// Crop to the area, recognize, map back. One recognition at a time, on the
/// blocking pool, like every other read.
pub struct LocalOcr {
    pub engine: Arc<dyn TextEngine>,
    /// Who may recognize now; the agent's readers share `ocr::recognize_gate`.
    pub gate: &'static Semaphore,
}

impl LocalOcr {
    pub fn shared(engine: Arc<dyn TextEngine>) -> Self {
        Self { engine, gate: ocr::recognize_gate() }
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
