//! The engine's ports on the agent: screenshots over ADB, the agent's OCR, and
//! the same input paths browsers use. No new ADB, scrcpy or OCR code.

use super::matching::Found;
use super::nodes::{self, UiNode};
use super::ports::*;
use super::runner::FlowPhone;
use super::schema::TemplateSpec;
use super::snapshots;
use crate::device_manager::{AppState, GestureOptions};
use crate::events::{self, Event, Severity};
use crate::macro_runner::{RunControl, RunDevice};
use crate::notify::shots;
use crate::ocr::{self, Area, ReadErrorKind, TextLine};
use adboard_protocol::{
    ControlMode, Device, DeviceCommandRequest, DeviceStatus, FlowScreenshot, GestureRequest, GestureStroke, InjectStatus, KeyInjectRequest, NormalizedPoint, Platform, ServerEvent, TextInjectRequest,
};
use futures_util::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long typing waits for the scrcpy session it needs.
const CONTROL_WAIT: Duration = Duration::from_secs(3);

/// The ports for one phone of this agent (or of a host it controls).
pub fn phone_ports(state: AppState) -> Arc<dyn Fn(RunDevice) -> FlowPhone + Send + Sync> {
    Arc::new(move |device: RunDevice| {
        let publish_to = state.clone();
        FlowPhone {
            frames: Arc::new(AgentFrames { state: state.clone(), device_id: device.id.clone() }),
            ocr: Arc::new(AgentOcr { state: state.clone(), device_id: device.id.clone() }),
            sink: Arc::new(AgentSink { state: state.clone(), device_id: device.id.clone() }),
            facts: Arc::new(AgentShots { state: state.clone(), device_id: device.id.clone() }),
            shots: Arc::new(AgentShots { state: state.clone(), device_id: device.id.clone() }),
            publish: Arc::new(move |event| publish_to.publish(ServerEvent::MacroFlow { event })),
        }
    })
}

async fn find(state: &AppState, device_id: &str) -> Option<Device> {
    state.list_devices().await.into_iter().find(|d| d.id == device_id)
}

struct AgentFrames {
    state: AppState,
    device_id: String,
}

impl FrameProvider for AgentFrames {
    fn connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { find(&self.state, &self.device_id).await.is_some_and(|d| d.status == DeviceStatus::Online) })
    }

    fn grab(&self) -> BoxFuture<'_, Result<Frame, FrameError>> {
        Box::pin(async move {
            let device = find(&self.state, &self.device_id).await.filter(|d| d.status == DeviceStatus::Online).ok_or(FrameError::Offline)?;
            if crate::virtual_display::parse_display_key(&device.serial).is_some() {
                return Err(FrameError::Failed(crate::virtual_display::NO_SCREEN_TEXT.into()));
            }
            let captured_at = Instant::now();
            // Without pixels, the reader asks the phone's own host (or the mock fleet).
            let unpictured = Frame { pixels: None, width: device.resolution.width, height: device.resolution.height, captured_at };
            if !self.state.local_serial_set().await.contains(&device.serial) {
                return Ok(unpictured);
            }
            let Some(adb) = self.state.inner.adb_path.clone() else { return Ok(unpictured) };
            if device.platform == Platform::Ios {
                return Err(FrameError::Failed("flows cannot read an iPhone's screen yet".into()));
            }
            let png = ocr::capture(&adb, &device.serial).await.map_err(FrameError::Failed)?;
            let image = tokio::task::spawn_blocking(move || ocr::decode_png(&png)).await.map_err(|e| FrameError::Failed(e.to_string()))?.map_err(FrameError::Failed)?;
            Ok(Frame { width: image.width, height: image.height, pixels: Some(Arc::new(image)), captured_at })
        })
    }

    fn picture(&self) -> BoxFuture<'_, Result<Shown, FrameError>> {
        Box::pin(async move {
            let captured_at = Instant::now();
            match snapshots::picture(&self.state, &self.device_id).await {
                Ok(png) => Ok(Shown { png, captured_at }),
                Err(snapshots::Failed::NoPhone) => Err(FrameError::Offline),
                Err(snapshots::Failed::NoSnapshot) => Err(FrameError::Failed("the computer with this phone sent no picture".into())),
                Err(snapshots::Failed::Unavailable(message) | snapshots::Failed::Other(message)) => Err(FrameError::Failed(message)),
            }
        })
    }
}

/// The hardware's model as people write it: `SM-G935F`. A ROM that names another phone does not count: when it is
/// known to lie and the real model is not, there is none.
fn hardware_name(device: &Device) -> Option<String> {
    let model = crate::hardware_model::of(&device.serial).or_else(|| {
        let renamed = crate::hardware_model::spoofed(&device.serial);
        // Another host asked the phone: it only says that the name is wrong. What it says of the model is its real one
        // where that is known, but there is no telling.
        let marked = device.model_name.as_deref().is_some_and(|name| name.ends_with("(spoofed)"));
        (!renamed && !marked).then(|| device.model.clone())
    })?;
    let model = model.trim();
    let model = model.strip_prefix("SM ").map_or_else(|| model.to_string(), |rest| format!("SM-{rest}"));
    (!model.is_empty()).then_some(model)
}

struct AgentShots {
    state: AppState,
    device_id: String,
}

impl AgentShots {
    fn on_agent(&self) -> bool {
        self.state.role() == adboard_protocol::Role::Agent
    }
}

impl ShotFactsSource for AgentShots {
    fn facts(&self) -> BoxFuture<'_, Result<ShotFacts, String>> {
        Box::pin(async move {
            let device = find(&self.state, &self.device_id).await.ok_or("Phone disconnected")?;
            // Said here too, so that a dry run and the mock fleet refuse what a real phone would.
            if crate::virtual_display::parse_display_key(&device.serial).is_some() {
                return Err(crate::virtual_display::NO_PICTURE.into());
            }
            if device.platform == Platform::Ios {
                return Err("flows cannot read an iPhone's screen yet".into());
            }
            let name = [&device.name, &device.serial].into_iter().find(|n| !n.trim().is_empty()).cloned().unwrap_or_default();
            Ok(ShotFacts { model: hardware_name(&device).unwrap_or_else(|| name.clone()), device: name, serial: device.serial })
        })
    }

    fn would_send(&self, ask: &DiscordAsk) -> Fate {
        shots::would_send(ask, self.on_agent())
    }
}

impl ShotStore for AgentShots {
    fn keep<'a>(&'a self, shot: ShotRequest, control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<FlowScreenshot, String>> {
        Box::pin(async move {
            let ShotRequest { png, named, facts, device_id, run_id, macro_id, macro_name, step_id, step, discord } = shot;
            let (root, bytes, tag) = (crate::device_ops::files_root(), png.len() as u64, named.stem.clone());
            let file_root = root.clone();
            let saved = tokio::task::spawn_blocking(move || super::shots::save(&file_root, &named, &png, super::shots::limit())).await.map_err(|e| e.to_string())?;
            let id = format!("shot-{}", uuid::Uuid::new_v4().simple());
            let event = |severity, summary: String| {
                Event::new("macro", "macro.screenshot", severity, summary)
                    .source("macros")
                    .device(&device_id, &facts.device)
                    .run(&run_id)
                    .meta("macro", macro_name.as_str())
                    .meta("macroId", macro_id.as_str())
                    .meta("stepId", step_id.as_str())
                    .meta("step", step.as_str())
                    .meta("model", facts.model.as_str())
                    .meta("tag", tag.as_str())
            };
            let path = match saved {
                Ok(path) => path,
                Err(why) => {
                    events::record(event(Severity::Warning, format!("{macro_name} could not save a screenshot of {}", facts.device)).detail(why.as_str()));
                    return Err(why);
                }
            };
            let mut kept = FlowScreenshot { id: id.clone(), step_id: step_id.clone(), path: path.clone(), tag: tag.clone(), at: events::now_ms(), bytes: Some(bytes), ..Default::default() };
            let mut place = None;
            if let Some(ask) = &discord {
                let fate = if control.stopped() {
                    Fate::new("skipped", "the run was stopped".to_string())
                } else {
                    let (fate, granted) = shots::ask(ask, &format!("{macro_id}|{step_id}|{device_id}"), &device_id, self.on_agent());
                    place = granted;
                    fate
                };
                (kept.discord_status, kept.discord_reason) = (Some(fate.status), fate.reason);
            }
            let caption = discord.map(|ask| shots::caption(&ask.caption)).unwrap_or_default();
            let mut event = event(Severity::Info, format!("{macro_name} saved a screenshot of {}", facts.device)).detail(caption).meta("shotId", id.as_str()).meta("path", path.as_str()).meta("bytes", bytes);
            if let Some(status) = &kept.discord_status {
                event = event.meta("discordStatus", status.as_str());
            }
            if let Some(reason) = &kept.discord_reason {
                event = event.meta("discordReason", reason.as_str());
            }
            // First in the history, then on its way: the answer is written into the event.
            events::record(event.clone());
            if let Some(place) = place {
                shots::send(place, shots::Shot { id, file: root.join(&path), event });
            }
            Ok(kept)
        })
    }
}

struct AgentOcr {
    state: AppState,
    device_id: String,
}

impl OcrEngine for AgentOcr {
    fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<TextLine>, OcrError>> {
        Box::pin(async move {
            if frame.pixels.is_some() {
                let engine = tokio::task::spawn_blocking(ocr::engine).await.map_err(|e| OcrError::Failed(e.to_string()))?.map_err(|e| OcrError::Unavailable(e.message))?;
                return LocalOcr::shared(engine).read(frame, roi).await;
            }
            match ocr::read_screen(&self.state, &self.device_id, Some(roi)).await {
                Ok(screen) => Ok(screen.lines),
                Err(error) if error.kind == ReadErrorKind::Failed => Err(OcrError::Failed(error.message)),
                Err(error) => Err(OcrError::Unavailable(error.message)),
            }
        })
    }

    fn find_picture<'a>(&'a self, frame: &'a Frame, roi: Area, spec: &'a TemplateSpec) -> BoxFuture<'a, Result<Option<Found>, OcrError>> {
        Box::pin(async move {
            match &frame.pixels {
                Some(pixels) => search_picture(Some(pixels.clone()), roi, spec.clone()).await,
                None => Ok(self.ask_host(roi, Some(spec)).await?.found),
            }
        })
    }

    fn elements<'a>(&'a self, frame: &'a Frame) -> BoxFuture<'a, Result<Vec<UiNode>, OcrError>> {
        Box::pin(async move {
            if frame.pixels.is_none() {
                return Ok(self.ask_host(Area::FULL, None).await?.nodes);
            }
            let device = find(&self.state, &self.device_id).await.ok_or_else(|| OcrError::Failed("Phone disconnected".into()))?;
            let adb = self.state.inner.adb_path.clone().ok_or_else(|| OcrError::Unavailable("adb is not available".into()))?;
            nodes::dump(&adb, &device.serial, (frame.width, frame.height)).await.map_err(OcrError::Failed)
        })
    }
}

impl AgentOcr {
    /// Ask the host that has the phone, for a picture or its elements.
    async fn ask_host(&self, roi: Area, template: Option<&TemplateSpec>) -> Result<snapshots::Located, OcrError> {
        snapshots::locate(&self.state, &self.device_id, roi, template.cloned(), false).await.map_err(|failed| match failed {
            snapshots::Failed::Unavailable(m) => OcrError::Unavailable(m),
            snapshots::Failed::NoPhone => OcrError::Failed("Phone disconnected".into()),
            snapshots::Failed::NoSnapshot => OcrError::Unavailable("the computer with this phone runs an older ADBoard: update it first".into()),
            snapshots::Failed::Other(m) => OcrError::Failed(m),
        })
    }
}

struct AgentSink {
    state: AppState,
    device_id: String,
}

impl AgentSink {
    fn point(p: super::schema::Point) -> NormalizedPoint {
        NormalizedPoint { x: p.x, y: p.y }
    }

    async fn gesture(&self, points: Vec<NormalizedPoint>, duration_ms: u64, screen: (u32, u32), control: &Arc<RunControl>) -> Result<(), String> {
        let request = GestureRequest {
            mode: ControlMode::Selected,
            target_ids: vec![self.device_id.clone()],
            strokes: vec![GestureStroke { pointer: 0, start_ms: 0, duration_ms: duration_ms.min(u64::from(u32::MAX)) as u32, points }],
        };
        let options = GestureOptions { screen: Some(screen).filter(|(w, h)| *w > 0 && *h > 0), stop: Some(control.clone()) };
        let result = self.state.handle_gesture_with(request, options).await?;
        match result.targets.iter().find(|t| t.device_id == self.device_id) {
            Some(t) if t.inject == InjectStatus::Error => Err(t.detail.clone().unwrap_or_else(|| "touch failed".into())),
            Some(_) => Ok(()),
            None => Err("no result from agent".into()),
        }
    }

    /// Text and keys go over the scrcpy control socket: start it if needed.
    /// `false`: the mock fleet, which has no phone to type on.
    async fn typing_ready(&self) -> Result<bool, String> {
        let device = find(&self.state, &self.device_id).await.ok_or("Phone disconnected")?;
        if !self.state.local_serial_set().await.contains(&device.serial) {
            return Ok(true);
        }
        let sessions = &self.state.inner.sessions;
        if device.platform == Platform::Ios {
            return Ok(true);
        }
        if !sessions.adb_available() {
            return Ok(false);
        }
        if !sessions.has_control(&device.serial).await {
            let _ = sessions.ensure_streaming(&device.serial).await;
            let until = Instant::now() + CONTROL_WAIT;
            while !sessions.has_control(&device.serial).await && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(true)
    }

    async fn key(&self, keycode: u32, metastate: u32) -> Result<(), String> {
        if !self.typing_ready().await? {
            return Ok(());
        }
        // Both halves even if Stop arrives between them: a key is never left down.
        for action in ["down", "up"] {
            let request = KeyInjectRequest { mode: ControlMode::Selected, target_ids: vec![self.device_id.clone()], action: action.into(), keycode, repeat: 0, metastate };
            let response = self.state.handle_key(request).await?;
            self.outcome(response.results)?;
        }
        Ok(())
    }

    fn outcome(&self, results: Vec<adboard_protocol::DeviceOpResult>) -> Result<(), String> {
        match results.into_iter().find(|r| r.device_id == self.device_id) {
            Some(r) if r.ok => Ok(()),
            Some(r) => Err(r.error.unwrap_or_else(|| "the phone refused it".into())),
            None => Err("no result from agent".into()),
        }
    }

    async fn command(&self, op: &str, arg: String, arg2: Option<String>) -> Result<(), String> {
        let request = DeviceCommandRequest { target_ids: vec![self.device_id.clone()], op: op.into(), arg: Some(arg), arg2 };
        let response = self.state.handle_command(request).await?;
        self.outcome(response.results)
    }
}

/// Press and release a key with its modifiers, starting the control channel it needs.
pub(crate) async fn press_key(state: AppState, device_id: String, keycode: u32, metastate: u32) -> Result<(), String> {
    AgentSink { state, device_id }.key(keycode, metastate).await
}

impl ActionSink for AgentSink {
    fn perform<'a>(&'a self, action: DeviceAction, screen: (u32, u32), control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if control.stopped() {
                return Err("Stopped".into());
            }
            match action {
                DeviceAction::Press { point, duration_ms } => self.gesture(vec![Self::point(point)], duration_ms, screen, control).await,
                DeviceAction::Swipe { from, to, duration_ms } => self.gesture(vec![Self::point(from), Self::point(to)], duration_ms, screen, control).await,
                DeviceAction::Text(text) => {
                    if !self.typing_ready().await? {
                        return Ok(());
                    }
                    let response = self.state.handle_text(TextInjectRequest { mode: ControlMode::Selected, target_ids: vec![self.device_id.clone()], text }).await?;
                    self.outcome(response.results)
                }
                DeviceAction::Key { code, .. } => self.key(code, 0).await,
                DeviceAction::OpenApp { package_name, activity, restart } => {
                    if restart {
                        // Not running is fine: opening it is what matters.
                        let _ = self.command("forceStop", package_name.clone(), None).await;
                    }
                    self.command("launch", package_name, Some(activity).filter(|a| !a.trim().is_empty())).await
                }
            }
        })
    }
}
