//! The flow state machine, for one phone. It only talks to the `ports`, so the
//! same code runs a live run, a dry run and the tests.
//!
//! Safety rules it keeps:
//! * before every screen read and every action the phone must be connected;
//! * an action only rests on a screenshot younger than `maxFrameAgeMs` (an
//!   older one is taken again, and matched again if the picture changed);
//! * every run ends at `maxSteps` or `maxRuntimeMs` at the latest;
//! * Stop interrupts waits, backoff and reads at once.

use super::coords;
use super::matching::{self, Found};
use super::nodes::{self, UiNode};
use super::ports::*;
use super::schema::*;
use super::shots;
use crate::macro_runner::RunControl;
use crate::ocr::{self, Area, RgbImage, TextLine};
use adboard_protocol::{FlowEvent, FlowReason, FlowScreenshot, NormalizedBox, NormalizedPoint};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// Screen captures or reads in a row that may fail before the step gives up.
const MAX_READ_ERRORS: u32 = 3;
/// Times an action goes back for a new picture because the screen kept moving.
const MAX_REFRESHES: u32 = 3;
/// Longest value a step saves, in characters.
const MAX_VALUE_CHARS: usize = 200;
/// Picture searches remembered, for screens that do not change.
const MAX_SEARCHES: usize = 16;

/// What a run talks to.
pub struct Io {
    frames: Arc<dyn FrameProvider>,
    ocr: Arc<dyn OcrEngine>,
    events: Arc<dyn EventEmitter>,
    sink: Arc<dyn ActionSink>,
    /// Missing where nothing keeps pictures (the MCP server's own one-step flows).
    facts: Option<Arc<dyn ShotFactsSource>>,
    /// Missing in a dry run too.
    shots: Option<Arc<dyn ShotStore>>,
    dry_run: bool,
}

impl Io {
    pub fn live(frames: Arc<dyn FrameProvider>, ocr: Arc<dyn OcrEngine>, sink: Arc<dyn ActionSink>, events: Arc<dyn EventEmitter>) -> Self {
        Self { frames, ocr, events, sink, facts: None, shots: None, dry_run: false }
    }

    /// A dry run takes no sink: it cannot be given one that touches a phone.
    pub fn dry_run(frames: Arc<dyn FrameProvider>, ocr: Arc<dyn OcrEngine>, events: Arc<dyn EventEmitter>) -> Self {
        Self { frames, ocr, events, sink: Arc::new(DryRunSink), facts: None, shots: None, dry_run: true }
    }

    /// Where screenshot steps keep their pictures. A dry run gets only the part that looks.
    pub fn with_shots(mut self, facts: Arc<dyn ShotFactsSource>, store: Arc<dyn ShotStore>) -> Self {
        self.facts = Some(facts);
        self.shots = (!self.dry_run).then_some(store);
        self
    }
}

/// The macro's Repeat setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Cycles(u64),
    For(Duration),
    Forever,
}

pub struct RunSpec {
    pub flow: Flow,
    pub run_id: String,
    pub device_id: String,
    pub macro_id: String,
    pub macro_name: String,
    pub repeat: Repeat,
    /// Start here instead of at the first step.
    pub from_step: Option<String>,
    /// Play just this step once; transitions are not followed.
    pub only_step: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub reason: FlowReason,
    pub message: String,
    pub executed: u64,
}

/// Why the run is over.
struct Halt(FlowReason, String);

/// How a step ended.
enum Ran {
    Success,
    Timeout(String),
    Error(FlowReason, String),
    Branch(Transition, String),
}

/// What a look found.
enum Look {
    Met(Frame, Hit),
    TimedOut(String),
    Failed(FlowReason, String),
}

#[derive(Clone)]
struct Hit {
    /// The branch rule that matched.
    rule: Option<usize>,
    found: Option<Found>,
    roi: Area,
}

enum Acted {
    Done,
    Error(String),
    /// The screen changed and the text is gone: look again.
    Lost,
}

struct Engine {
    io: Io,
    control: Arc<RunControl>,
    spec: RunSpec,
    started: Instant,
    runtime_end: Instant,
    repeat_end: Option<Instant>,
    executed: u64,
    cycle: u64,
    step_number: usize,
    retry: u32,
    /// Per area: the picture's hash and what was read from it.
    reads: Vec<(Area, u64, Vec<TextLine>)>,
    /// Per area and picture looked for: the screen's hash and where it was.
    searches: Vec<(Area, u64, u64, Option<Found>)>,
    /// The screen's hash and the app's elements on it.
    elements: Option<(u64, Vec<UiNode>)>,
    /// Values saved by name.
    vars: BTreeMap<String, String>,
    /// Did the last evaluation reuse an earlier read?
    reused: bool,
}

pub async fn run(spec: RunSpec, io: Io, control: Arc<RunControl>) -> Finished {
    let started = Instant::now();
    let runtime_end = started + Duration::from_millis(spec.flow.limits.max_runtime_ms.unwrap_or(MIN_RUNTIME_MS));
    let repeat_end = match spec.repeat {
        Repeat::For(time) => Some(started + time),
        _ => None,
    };
    let mut engine = Engine { io, control, spec, started, runtime_end, repeat_end, executed: 0, cycle: 1, step_number: 0, retry: 0, reads: Vec::new(), searches: Vec::new(), elements: None, vars: BTreeMap::new(), reused: false };
    let Halt(reason, message) = engine.play_all().await;
    let finished = Finished { reason, message: message.clone(), executed: engine.executed };
    engine.emit(FlowEvent { state: "finished".into(), reason: Some(reason), detail: Some(message), ..Default::default() });
    finished
}

fn cancelled() -> Halt {
    Halt(FlowReason::Cancelled, "Stopped".into())
}

fn offline() -> Halt {
    Halt(FlowReason::Offline, "Phone disconnected".into())
}

fn stale(limit: Duration) -> Halt {
    Halt(FlowReason::StaleFrame, format!("No screenshot newer than {:.1} s: nothing was sent", limit.as_secs_f64()))
}

fn name_of(step: &Step) -> String {
    if !step.label.trim().is_empty() {
        return format!("“{}”", step.label.trim());
    }
    match (step.kind, step.target().name()) {
        (StepKind::Branch, _) => "branch".into(),
        (StepKind::Action, _) => "action".into(),
        (_, Some(name)) => name,
        (_, None) => "any text".into(),
    }
}

fn wait_text(ms: u64) -> String {
    format!("{} s", ms as f64 / 1000.0)
}

fn to_box(area: Area) -> NormalizedBox {
    NormalizedBox { x: area.x, y: area.y, width: area.width, height: area.height }
}

fn to_point(p: Point) -> NormalizedPoint {
    NormalizedPoint { x: p.x, y: p.y }
}

/// A hash of the pixels under `roi`.
fn roi_hash(image: &RgbImage, roi: Area) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (image.width, image.height).hash(&mut hasher);
    if let Some(a) = roi.clamped() {
        let (w, h) = (f64::from(image.width), f64::from(image.height));
        let (x0, x1) = ((a.x * w).floor() as usize, ((a.x + a.width) * w).ceil().min(w) as usize);
        let (y0, y1) = ((a.y * h).floor() as usize, ((a.y + a.height) * h).ceil().min(h) as usize);
        let stride = image.width as usize * 3;
        for row in y0..y1 {
            image.pixels[row * stride + x0 * 3..row * stride + x1 * 3].hash(&mut hasher);
        }
    }
    hasher.finish()
}

async fn hash_of(frame: &Frame, roi: Area) -> Option<u64> {
    let pixels = frame.pixels.clone()?;
    tokio::task::spawn_blocking(move || roi_hash(&pixels, roi)).await.ok()
}

impl Engine {
    fn emit(&self, mut event: FlowEvent) {
        event.run_id = self.spec.run_id.clone();
        event.device_id = self.spec.device_id.clone();
        event.macro_id = self.spec.macro_id.clone();
        event.revision = self.spec.flow.revision;
        event.dry_run = self.io.dry_run;
        event.cycle = self.cycle;
        event.executed = self.executed;
        event.step_number = self.step_number;
        event.retry = self.retry;
        event.elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.io.events.emit(event);
    }

    fn max_age(&self) -> Duration {
        Duration::from_millis(self.spec.flow.limits.max_frame_age_ms)
    }

    /// The earliest the run must end, whatever it is doing.
    fn end(&self) -> Instant {
        self.repeat_end.map_or(self.runtime_end, |r| r.min(self.runtime_end))
    }

    fn check(&self) -> Result<(), Halt> {
        if self.control.stopped() {
            return Err(cancelled());
        }
        let now = Instant::now();
        if self.repeat_end.is_some_and(|end| now >= end) {
            return Err(Halt(FlowReason::Completed, "Time is up".into()));
        }
        if now >= self.runtime_end {
            let limit = self.spec.flow.limits.max_runtime_ms.unwrap_or_default();
            return Err(Halt(FlowReason::MaxRuntime, format!("Reached the {} run limit", wait_text(limit))));
        }
        Ok(())
    }

    /// Hold while paused; the pause does not count against any limit.
    async fn pause(&mut self) -> Result<Duration, Halt> {
        if !self.control.is_paused() {
            return Ok(Duration::ZERO);
        }
        let at = Instant::now();
        self.control.wait_resume().await;
        let held = at.elapsed();
        self.runtime_end += held;
        if let Some(end) = self.repeat_end.as_mut() {
            *end += held;
        }
        self.check()?;
        Ok(held)
    }

    async fn sleep(&mut self, time: Duration) -> Result<(), Halt> {
        let time = time.min(self.end().saturating_duration_since(Instant::now()));
        self.control.sleep(time.as_millis() as u64).await;
        self.check()
    }

    /// Wait for `work`, giving up on Stop or at the run's end.
    async fn bounded<T>(&self, work: impl std::future::Future<Output = T>) -> Result<T, Halt> {
        let end = self.end();
        tokio::select! {
            out = work => Ok(out),
            _ = self.control.until_stopped() => Err(cancelled()),
            _ = tokio::time::sleep_until(end) => {
                self.check()?;
                Err(cancelled())
            }
        }
    }

    async fn connected(&self) -> Result<(), Halt> {
        if self.bounded(self.io.frames.connected()).await? {
            Ok(())
        } else {
            Err(offline())
        }
    }

    /// A screenshot young enough to act on. `Ok(Err)`: the capture failed.
    /// Two old ones in a row end the run: the feed is frozen or too slow.
    async fn fresh_frame(&mut self) -> Result<Result<Frame, String>, Halt> {
        for _ in 0..2 {
            self.check()?;
            self.connected().await?;
            match self.bounded(self.io.frames.grab()).await? {
                Err(FrameError::Offline) => return Err(offline()),
                Err(FrameError::Failed(message)) => return Ok(Err(message)),
                Ok(frame) if frame.captured_at.elapsed() <= self.max_age() => return Ok(Ok(frame)),
                Ok(_) => {}
            }
        }
        Err(stale(self.max_age()))
    }

    /// The lines in `roi`, reused when the pixels there have not changed.
    async fn lines(&mut self, frame: &Frame, roi: Area, force: bool) -> Result<Result<Vec<TextLine>, OcrError>, Halt> {
        let hash = self.bounded(hash_of(frame, roi)).await?;
        if !force {
            if let Some((_, _, lines)) = self.reads.iter().find(|(a, h, _)| *a == roi && Some(*h) == hash) {
                self.reused = true;
                return Ok(Ok(lines.clone()));
            }
        }
        let read = self.bounded(self.io.ocr.read(frame, roi)).await?;
        if let (Ok(lines), Some(hash)) = (&read, hash) {
            self.reads.retain(|(a, _, _)| *a != roi);
            self.reads.push((roi, hash, lines.clone()));
        }
        Ok(read)
    }

    /// The best match of one rule or step in `roi`.
    async fn find(&mut self, frame: &Frame, roi: Area, target: Target<'_>, force: bool) -> Result<Result<Option<Found>, OcrError>, Halt> {
        match target.find {
            FindBy::Ocr => self.find_text(frame, roi, target.matching, force).await,
            FindBy::TemplateMatch => match target.template {
                Some(spec) => self.find_picture(frame, roi, spec, force).await,
                None => Ok(Err(OcrError::Unavailable("the step has no picture to look for".into()))),
            },
            FindBy::UiNode => {
                let Some(spec) = target.node else { return Ok(Err(OcrError::Unavailable("the step names no element".into()))) };
                let found = self.find_element(frame, roi, spec, force).await?;
                match target.matching.filter(|m| m.has_text()) {
                    // The element is not there, or this screen has none: read the picture instead.
                    Some(texts) if !matches!(found, Ok(Some(_))) => self.find_text(frame, roi, Some(texts), force).await,
                    _ => Ok(found),
                }
            }
        }
    }

    /// `None`: whatever text there is.
    async fn find_text(&mut self, frame: &Frame, roi: Area, spec: Option<&MatchSpec>, force: bool) -> Result<Result<Option<Found>, OcrError>, Halt> {
        let lines = match self.lines(frame, roi, force).await? {
            Err(error) => return Ok(Err(error)),
            Ok(lines) => lines,
        };
        let Some(spec) = spec.filter(|s| s.has_text()) else { return Ok(Ok(matching::everything(&lines))) };
        let regex = spec.mode == MatchMode::Regex;
        let spec = MatchSpec { texts: spec.texts.iter().map(|t| ocr::substitute(t, &self.vars, regex)).collect(), ..spec.clone() };
        // A text that is only a saved value, and that value is empty: nothing to look for.
        if !spec.has_text() {
            return Ok(Ok(None));
        }
        Ok(matching::find(&lines, &spec).map(|f| f.into_iter().next()).map_err(OcrError::Unavailable))
    }

    async fn find_picture(&mut self, frame: &Frame, roi: Area, spec: &TemplateSpec, force: bool) -> Result<Result<Option<Found>, OcrError>, Halt> {
        let hash = self.bounded(hash_of(frame, roi)).await?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&spec.image, spec.min_similarity.to_bits(), spec.scale_tolerance.to_bits()).hash(&mut hasher);
        let wanted = hasher.finish();
        if !force {
            if let Some((_, _, _, found)) = self.searches.iter().find(|(a, w, h, _)| *a == roi && *w == wanted && Some(*h) == hash) {
                self.reused = true;
                return Ok(Ok(found.clone()));
            }
        }
        let found = self.bounded(self.io.ocr.find_picture(frame, roi, spec)).await?;
        if let (Ok(found), Some(hash)) = (&found, hash) {
            self.searches.retain(|(a, w, _, _)| !(*a == roi && *w == wanted));
            if self.searches.len() >= MAX_SEARCHES {
                self.searches.remove(0);
            }
            self.searches.push((roi, wanted, hash, found.clone()));
        }
        Ok(found)
    }

    async fn find_element(&mut self, frame: &Frame, roi: Area, spec: &NodeSpec, force: bool) -> Result<Result<Option<Found>, OcrError>, Halt> {
        let hash = self.bounded(hash_of(frame, Area::FULL)).await?;
        let known = self.elements.as_ref().filter(|(seen, _)| !force && Some(*seen) == hash).map(|(_, nodes)| nodes.clone());
        let nodes = match known {
            Some(nodes) => {
                self.reused = true;
                nodes
            }
            None => match self.bounded(self.io.ocr.elements(frame)).await? {
                Err(error) => return Ok(Err(error)),
                Ok(nodes) => {
                    self.elements = hash.map(|hash| (hash, nodes.clone()));
                    nodes
                }
            },
        };
        let regex = spec.mode == MatchMode::Regex;
        let fill = |text: &str, regex: bool| ocr::substitute(text, &self.vars, regex);
        let filled = NodeSpec { text: fill(&spec.text, regex), content_desc: fill(&spec.content_desc, regex), resource_id: fill(&spec.resource_id, false), ..spec.clone() };
        if !nodes::names_something(&filled) {
            return Ok(Ok(None));
        }
        Ok(nodes::find(&nodes, roi, &filled).map(|f| f.into_iter().next()).map_err(OcrError::Unavailable))
    }

    /// Keep a value under a name, without control characters and not too long.
    fn save(&mut self, step: &Step, variable: &str, value: &str) {
        let value: String = value.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(MAX_VALUE_CHARS).collect();
        if self.vars.len() >= MAX_VARIABLES && !self.vars.contains_key(variable) {
            return;
        }
        self.vars.insert(variable.to_string(), value.clone());
        self.emit(FlowEvent {
            state: "saved".into(),
            step_id: Some(step.id.clone()),
            detail: Some(format!("{variable} = “{value}”")),
            vars: Some(self.vars.clone()),
            ..Default::default()
        });
    }

    /// One look at a frame: `Some` when the step's condition holds.
    async fn evaluate(&mut self, frame: &Frame, step: &Step, force: bool) -> Result<Result<Option<Hit>, OcrError>, Halt> {
        self.reused = false;
        if step.kind == StepKind::Branch {
            for (index, rule) in step.rules.iter().enumerate() {
                let roi = rule.roi.map(Area::from).unwrap_or(Area::FULL);
                match self.find(frame, roi, rule.target(), force).await? {
                    Err(error) => return Ok(Err(error)),
                    Ok(Some(found)) => return Ok(Ok(Some(Hit { rule: Some(index), found: Some(found), roi }))),
                    Ok(None) => {}
                }
            }
            return Ok(Ok(None));
        }
        let roi = step.roi.map(Area::from).unwrap_or(Area::FULL);
        if step.target().name().is_none() && !step.reads_all() {
            return Ok(Err(OcrError::Unavailable("the step has nothing to look for".into())));
        }
        let absent = step.expect == Some(Expect::Absent);
        Ok(match self.find(frame, roi, step.target(), force).await? {
            Err(error) => Err(error),
            Ok(None) if absent => Ok(Some(Hit { rule: None, found: None, roi })),
            Ok(Some(found)) if !absent => Ok(Some(Hit { rule: None, found: Some(found), roi })),
            Ok(_) => Ok(None),
        })
    }

    /// Poll until the condition holds, or every attempt has timed out.
    async fn look(&mut self, step: &Step) -> Result<Look, Halt> {
        let timeout = Duration::from_millis(step.timeout_ms);
        let poll = Duration::from_millis(step.poll_ms);
        let mut deadline = Instant::now() + timeout;
        let mut force = false;
        let mut errors = 0;
        // Did any look reach a verdict? A screen never seen is not "text not found".
        let mut seen = false;
        let mut failure = None;
        let what = name_of(step);
        let roi = step.roi.map(Area::from);
        loop {
            self.check()?;
            deadline += self.pause().await?;
            match self.fresh_frame().await? {
                Err(message) => {
                    errors += 1;
                    failure = Some((FlowReason::StaleFrame, format!("Cannot get a picture of the screen: {message}")));
                    if errors >= MAX_READ_ERRORS {
                        return Ok(Look::Failed(FlowReason::StaleFrame, format!("Cannot get a picture of the screen: {message}")));
                    }
                }
                Ok(frame) => {
                    let age = frame.captured_at.elapsed().as_millis() as u64;
                    match self.evaluate(&frame, step, force).await? {
                        Err(OcrError::Unavailable(message)) => return Err(Halt(FlowReason::OcrError, message)),
                        Err(OcrError::Failed(message)) => {
                            errors += 1;
                            failure = Some((FlowReason::OcrError, format!("Cannot read the screen: {message}")));
                            if errors >= MAX_READ_ERRORS {
                                return Ok(Look::Failed(FlowReason::OcrError, format!("Cannot read the screen: {message}")));
                            }
                        }
                        Ok(Some(hit)) => return Ok(Look::Met(frame, hit)),
                        Ok(None) => {
                            errors = 0;
                            seen = true;
                            self.emit(FlowEvent { state: "looking".into(), step_id: Some(step.id.clone()), roi: roi.map(to_box), frame_age_ms: Some(age), ..Default::default() });
                        }
                    }
                    force = false;
                }
            }
            let now = Instant::now();
            if now >= deadline {
                // The verdict rests on a fresh read, never only on a reused one.
                if self.reused {
                    force = true;
                    self.reused = false;
                    continue;
                }
                if self.retry < step.retries {
                    self.retry += 1;
                    let backoff = step.backoff_ms.saturating_mul(1 << (self.retry - 1).min(16)).min(MAX_BACKOFF_MS);
                    self.emit(FlowEvent { state: "retrying".into(), step_id: Some(step.id.clone()), detail: Some(format!("{what} not found; trying again in {}", wait_text(backoff))), ..Default::default() });
                    self.sleep(Duration::from_millis(backoff)).await?;
                    deadline = Instant::now() + timeout;
                    force = true;
                    continue;
                }
                if let (false, Some((reason, message))) = (seen, failure) {
                    return Ok(Look::Failed(reason, message));
                }
                let after = if step.timeout_ms > 0 { format!(" after {}", wait_text(step.timeout_ms)) } else { String::new() };
                let message = match (step.kind, step.expect) {
                    (StepKind::Assert, Some(Expect::Absent)) => format!("{what} still shown{after}"),
                    _ => format!("{what} not found{after}"),
                };
                return Ok(Look::TimedOut(message));
            }
            self.sleep(poll.min(deadline - now)).await?;
        }
    }

    /// The device action a step's action becomes, at the match's position. Saved values are filled in, for typing only:
    /// typed text goes to the phone's keyboard input, never to a shell.
    fn build(&self, action: &Action, found: Option<&Found>) -> Option<DeviceAction> {
        let anchor = |offset: Point| found.map(|f| coords::anchored(f.area, offset));
        Some(match action {
            Action::TapMatch { offset } => DeviceAction::Press { point: anchor(*offset)?, duration_ms: 50 },
            Action::LongPressMatch { offset, duration_ms } => DeviceAction::Press { point: anchor(*offset)?, duration_ms: *duration_ms },
            Action::Tap { point, duration_ms } => DeviceAction::Press { point: coords::clamp_point(*point), duration_ms: *duration_ms },
            Action::Swipe { from, to, duration_ms } => DeviceAction::Swipe { from: coords::clamp_point(*from), to: coords::clamp_point(*to), duration_ms: *duration_ms },
            Action::Text { value } => DeviceAction::Text(ocr::substitute(value, &self.vars, false)),
            Action::Key { key } => DeviceAction::Key { name: key.clone(), code: key_code(key)? },
            Action::OpenApp { package_name, activity, restart } => DeviceAction::OpenApp { package_name: package_name.clone(), activity: activity.clone(), restart: *restart },
            Action::Wait { .. } | Action::SaveText { .. } | Action::Screenshot { .. } | Action::None => return None,
        })
    }

    /// Send `action`, resting on `frame`.
    async fn act(&mut self, step: &Step, action: &Action, mut frame: Frame, mut hit: Option<Hit>) -> Result<Acted, Halt> {
        let anchored = action.anchored();
        let mut refreshes = 0;
        while frame.captured_at.elapsed() > self.max_age() {
            refreshes += 1;
            if refreshes > MAX_REFRESHES {
                return Err(stale(self.max_age()));
            }
            let next = match self.fresh_frame().await? {
                Ok(next) => next,
                Err(_) => return Err(stale(self.max_age())),
            };
            if anchored {
                let roi = hit.as_ref().map(|h| h.roi).unwrap_or(Area::FULL);
                let same = match (self.bounded(hash_of(&frame, roi)).await?, self.bounded(hash_of(&next, roi)).await?) {
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                if !same {
                    // The picture changed (or cannot be compared): match it again.
                    match self.evaluate(&next, step, true).await? {
                        Ok(Some(new)) => hit = Some(new),
                        Ok(None) => return Ok(Acted::Lost),
                        Err(OcrError::Unavailable(m) | OcrError::Failed(m)) => return Ok(Acted::Error(format!("Cannot read the screen: {m}"))),
                    }
                }
            }
            frame = next;
        }
        let found = hit.as_ref().and_then(|h| h.found.as_ref());
        let Some(device) = self.build(action, found) else { return Ok(Acted::Done) };
        if let DeviceAction::Text(text) = &device {
            if text.is_empty() {
                return Ok(Acted::Error("there is nothing to type: the saved value is empty".into()));
            }
            if text.len() > MAX_TYPED_BYTES {
                return Ok(Acted::Error(format!("the text is over {MAX_TYPED_BYTES} bytes with the saved values filled in")));
            }
        }
        self.check()?;
        self.connected().await?;
        let (target, target_to) = match &device {
            DeviceAction::Press { point, .. } => (Some(to_point(*point)), None),
            DeviceAction::Swipe { from, to, .. } => (Some(to_point(*from)), Some(to_point(*to))),
            _ => (None, None),
        };
        self.emit(FlowEvent {
            state: "action".into(),
            step_id: Some(step.id.clone()),
            matched: found.map(|f| f.text.clone()),
            similarity: found.map(|f| f.similarity),
            confidence: found.and_then(|f| f.confidence),
            roi: hit.as_ref().map(|h| to_box(h.roi)),
            area: found.map(|f| to_box(f.area)),
            target,
            target_to,
            action: Some(device.name().into()),
            frame_age_ms: Some(frame.captured_at.elapsed().as_millis() as u64),
            ..Default::default()
        });
        let result = self.io.sink.perform(device, (frame.width, frame.height), &self.control).await;
        if self.control.stopped() {
            return Err(cancelled());
        }
        Ok(match result {
            Ok(()) => Acted::Done,
            Err(message) => Acted::Error(message),
        })
    }

    /// A PNG of the screen no older than `maxFrameAgeMs`: `seen` when it will do, else a new one. `Ok(Err)`: the
    /// capture failed.
    async fn png(&mut self, seen: Option<Frame>) -> Result<Result<Vec<u8>, String>, Halt> {
        if let Some(pixels) = seen.filter(|f| f.captured_at.elapsed() <= self.max_age()).and_then(|f| f.pixels) {
            return self.bounded(encode(pixels)).await;
        }
        for _ in 0..2 {
            self.check()?;
            self.connected().await?;
            match self.bounded(self.io.frames.picture()).await? {
                Err(FrameError::Offline) => return Err(offline()),
                Err(FrameError::Failed(message)) => return Ok(Err(message)),
                Ok(shown) if shown.captured_at.elapsed() <= self.max_age() => return Ok(Ok(shown.png)),
                Ok(_) => {}
            }
        }
        Err(stale(self.max_age()))
    }

    /// Keep a picture of the screen; `seen` is the frame this step looked at. A dry run takes it too, so it fails where
    /// a run would, and then only says what it would be called.
    async fn shoot(&mut self, step: &Step, action: &Action, seen: Option<Frame>) -> Result<Ran, Halt> {
        let Action::Screenshot { tag, subfolder, reuse_frame, send_to_discord, discord_caption, discord_cooldown_secs, ignore_quiet_hours } = action else { return Ok(Ran::Success) };
        let failed = |message: String| Ok(Ran::Error(FlowReason::ActionError, message));
        let Some(source) = self.io.facts.clone() else { return failed("pictures cannot be kept here".into()) };
        self.pause().await?;
        self.check()?;
        self.connected().await?;
        let facts = match self.bounded(source.facts()).await? {
            Ok(facts) => facts,
            Err(message) => return failed(message),
        };
        let png = match self.png(seen.filter(|_| *reuse_frame)).await? {
            Ok(png) => png,
            Err(message) => return Ok(Ran::Error(FlowReason::StaleFrame, format!("Cannot get a picture of the screen: {message}"))),
        };
        let label = step.label.trim();
        let step_name = if label.is_empty() { format!("step {}", self.step_number) } else { label.to_string() };
        let now = chrono::Local::now();
        let mut words = self.vars.clone();
        words.extend(
            [
                ("model", facts.model.clone()),
                ("device", facts.device.clone()),
                ("macro", self.spec.macro_name.clone()),
                ("step", step_name.clone()),
                ("date", now.format("%Y-%m-%d").to_string()),
                ("ts", now.format("%Y%m%d-%H%M%S").to_string()),
            ]
            .map(|(name, value)| (name.to_string(), value)),
        );
        let named = shots::name(&facts.serial, tag, subfolder, &words);
        let discord = send_to_discord.then(|| DiscordAsk { caption: ocr::substitute(discord_caption, &words, false), cooldown_secs: *discord_cooldown_secs, ignore_quiet_hours: *ignore_quiet_hours });

        // Paused, stopped or unplugged while the picture was made: nothing is kept.
        self.pause().await?;
        self.check()?;
        self.connected().await?;
        let kept = match self.io.shots.clone() {
            None => {
                let fate = discord.as_ref().map(|ask| source.would_send(ask));
                let (discord_status, discord_reason) = fate.map_or((None, None), |f| (Some(f.status), f.reason));
                FlowScreenshot { step_id: step.id.clone(), path: named.path(), tag: named.stem, at: crate::events::now_ms(), discord_status, discord_reason, ..Default::default() }
            }
            Some(store) => {
                let request = ShotRequest {
                    png,
                    named,
                    facts,
                    device_id: self.spec.device_id.clone(),
                    run_id: self.spec.run_id.clone(),
                    macro_id: self.spec.macro_id.clone(),
                    macro_name: self.spec.macro_name.clone(),
                    step_id: step.id.clone(),
                    step: step_name,
                    discord,
                };
                match store.keep(request, &self.control).await {
                    Ok(kept) => kept,
                    Err(message) => return failed(message),
                }
            }
        };
        let to_discord = kept.discord_status.as_deref().map(|status| {
            let why = kept.discord_reason.as_deref().map(|r| format!(" ({r})")).unwrap_or_default();
            if status == "would_send" { "; would be sent to Discord".to_string() } else { format!("; Discord: {}{why}", status.replace('_', " ")) }
        });
        self.emit(FlowEvent {
            state: "screenshot".into(),
            step_id: Some(step.id.clone()),
            detail: Some(format!("{}{}", kept.path, to_discord.unwrap_or_default())),
            screenshot: Some(kept),
            ..Default::default()
        });
        Ok(Ran::Success)
    }

    fn report_match(&self, step: &Step, hit: &Hit, age: u64) {
        let found = hit.found.as_ref();
        self.emit(FlowEvent {
            state: "matched".into(),
            step_id: Some(step.id.clone()),
            matched: found.map(|f| f.text.clone()),
            similarity: found.map(|f| f.similarity),
            confidence: found.and_then(|f| f.confidence),
            roi: Some(to_box(hit.roi)),
            area: found.map(|f| to_box(f.area)),
            frame_age_ms: Some(age),
            detail: hit.rule.map(|i| format!("rule {}", i + 1)).or_else(|| found.is_none().then(|| "not on screen".into())),
            ..Default::default()
        });
    }

    async fn play(&mut self, step: &Step) -> Result<Ran, Halt> {
        match step.kind {
            StepKind::Action => {
                let action = step.action.clone().unwrap_or(Action::None);
                if let Action::Wait { ms } = action {
                    self.sleep(Duration::from_millis(ms)).await?;
                    return Ok(Ran::Success);
                }
                if matches!(action, Action::Screenshot { .. }) {
                    return self.shoot(step, &action, None).await;
                }
                if !action.touches_phone() {
                    return Ok(Ran::Success);
                }
                let frame = match self.fresh_frame().await? {
                    Ok(frame) => frame,
                    Err(message) => return Ok(Ran::Error(FlowReason::StaleFrame, format!("Cannot get a picture of the screen: {message}"))),
                };
                Ok(match self.act(step, &action, frame, None).await? {
                    Acted::Done | Acted::Lost => Ran::Success,
                    Acted::Error(message) => Ran::Error(FlowReason::ActionError, message),
                })
            }
            StepKind::Act | StepKind::Assert | StepKind::Branch => {
                // Looking again after the matched text moved away is bounded too.
                for _ in 0..=MAX_REFRESHES {
                    let (frame, hit) = match self.look(step).await? {
                        Look::Met(frame, hit) => (frame, hit),
                        Look::TimedOut(message) => {
                            // An older value must not pass for the one that was not found.
                            if let Some(Action::SaveText { variable }) = &step.action {
                                self.save(step, variable, "");
                            }
                            return Ok(Ran::Timeout(message));
                        }
                        Look::Failed(reason, message) => return Ok(Ran::Error(reason, message)),
                    };
                    self.report_match(step, &hit, frame.captured_at.elapsed().as_millis() as u64);
                    if let Some(rule) = hit.rule.and_then(|i| step.rules.get(i)) {
                        return Ok(Ran::Branch(rule.then.clone(), format!("saw “{}”", hit.found.as_ref().map(|f| f.text.as_str()).unwrap_or_default())));
                    }
                    let Some(action) = step.action.clone() else { return Ok(Ran::Success) };
                    if let Action::Wait { ms } = action {
                        self.sleep(Duration::from_millis(ms)).await?;
                        return Ok(Ran::Success);
                    }
                    if let Action::SaveText { variable } = &action {
                        let value = hit.found.as_ref().map(|f| f.value.clone()).unwrap_or_default();
                        self.save(step, variable, &value);
                    }
                    if matches!(action, Action::Screenshot { .. }) {
                        return self.shoot(step, &action, Some(frame)).await;
                    }
                    if !action.touches_phone() {
                        return Ok(Ran::Success);
                    }
                    match self.act(step, &action, frame, Some(hit)).await? {
                        Acted::Done => return Ok(Ran::Success),
                        Acted::Error(message) => return Ok(Ran::Error(FlowReason::ActionError, message)),
                        Acted::Lost => {}
                    }
                }
                Ok(Ran::Timeout(format!("{} kept moving off the screen", name_of(step))))
            }
        }
    }

    async fn play_all(&mut self) -> Halt {
        match self.walk().await {
            Ok(halt) | Err(halt) => halt,
        }
    }

    async fn walk(&mut self) -> Result<Halt, Halt> {
        let only = self.spec.only_step.clone();
        let steps: Vec<Step> = match &only {
            Some(id) => self.spec.flow.steps.iter().filter(|s| &s.id == id).cloned().collect(),
            None => self.spec.flow.steps.iter().filter(|s| s.enabled).cloned().collect(),
        };
        if steps.is_empty() {
            return Ok(Halt(FlowReason::ValidationError, "No step to play".into()));
        }
        let mut index = match &self.spec.from_step {
            Some(id) if only.is_none() => steps.iter().position(|s| &s.id == id).ok_or_else(|| Halt(FlowReason::ValidationError, "The step to start from is missing or turned off".into()))?,
            _ => 0,
        };
        let max_steps = self.spec.flow.limits.max_steps.unwrap_or(1);
        loop {
            if index >= steps.len() {
                match self.spec.repeat {
                    _ if only.is_some() => return Ok(Halt(FlowReason::Completed, "Step played".into())),
                    Repeat::Cycles(n) if self.cycle >= n.max(1) => {
                        return Ok(Halt(FlowReason::Completed, format!("Finished {} cycle{}", self.cycle, if self.cycle == 1 { "" } else { "s" })));
                    }
                    _ => {
                        self.cycle += 1;
                        index = 0;
                        continue;
                    }
                }
            }
            self.check()?;
            self.pause().await?;
            if self.executed >= max_steps {
                return Ok(Halt(FlowReason::MaxSteps, format!("Reached the limit of {max_steps} steps")));
            }
            let step = &steps[index];
            self.executed += 1;
            self.step_number = index + 1;
            self.retry = 0;
            self.emit(FlowEvent { state: "step".into(), step_id: Some(step.id.clone()), detail: Some(name_of(step)), ..Default::default() });
            // A flow with nothing to wait for must still let Stop in.
            tokio::task::yield_now().await;

            let ran = self.play(step).await?;
            let n = index + 1;
            // Testing one step reports how it went and follows nothing.
            if only.is_some() {
                return Ok(match ran {
                    Ran::Success => Halt(FlowReason::Completed, "Step played".into()),
                    Ran::Branch(_, why) => Halt(FlowReason::Completed, format!("Step played: {why}")),
                    Ran::Timeout(message) => Halt(FlowReason::OcrTimeout, message),
                    Ran::Error(reason, message) => Halt(reason, message),
                });
            }
            // Where to go, and what to report if that is "fail the run".
            let (transition, reason, message) = match ran {
                Ran::Success => (step.on_success.clone(), FlowReason::Aborted, format!("Step {n} {} ended the run as failed", name_of(step))),
                Ran::Timeout(message) => (step.on_timeout.clone(), FlowReason::OcrTimeout, format!("Step {n}: {message}")),
                Ran::Error(reason, message) => (step.on_error.clone(), reason, format!("Step {n}: {message}")),
                Ran::Branch(then, why) => (then, FlowReason::Aborted, format!("Step {n}: {why}, which ends the run as failed")),
            };
            let next = match transition.go {
                Go::Fail => return Ok(Halt(reason, message)),
                Go::End => return Ok(Halt(FlowReason::Completed, format!("Ended at step {n}"))),
                Go::Next => index + 1,
                Go::Step => {
                    let target = transition.step_id.as_deref().unwrap_or_default();
                    steps.iter().position(|s| s.id == target).ok_or_else(|| Halt(FlowReason::ValidationError, format!("Step {n}: the step to go to is missing or turned off")))?
                }
            };
            if step.delay_ms > 0 {
                self.sleep(Duration::from_millis(step.delay_ms)).await?;
            }
            index = next;
        }
    }
}
