//! Touching what was found: a text, an element, or a path of fingers. All need Control on the phone and control over
//! MCP, are refused while a macro holds the phone, and can be stopped with `stop_run`. `tap_text` is one step of the
//! flow engine, so a picture that is too old or has changed is read again before anything is touched.

use super::control::{busy, Screen};
use super::errors::{short, Code, ToolError, ToolResult};
use super::follow;
use super::read::{caller, reply, Roi};
use super::screen::{self, area_of, element_json, text_spec, Selector};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::flow::engine::{self, Io, Repeat, RunSpec};
use crate::flow::ports::{ActionSink, DeviceAction, EventEmitter};
use crate::flow::schema::{Action, Flow, Limits, Point, Roi as FlowRoi, Step, StepKind, MIN_LONG_PRESS_MS};
use crate::flow::validate;
use crate::gesture::{MAX_POINTS, MAX_STROKES, MIN_STROKE_MS};
use crate::device_manager::GestureOptions;
use crate::macro_runner::{RunControl, RunDevice, Size};
use adboard_protocol::{ControlMode, Device, FlowEvent, FlowReason, GestureRequest, GestureStroke, InjectStatus, NormalizedPoint};
use futures_util::future::BoxFuture;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const TAP_MS: u64 = 60;
const DEFAULT_LONG_PRESS_MS: u64 = 700;
const MAX_TOUCH_MS: u64 = 10_000;
const DEFAULT_TAP_WAIT_SECS: u64 = 5;
pub(super) const MAX_TAP_WAIT_SECS: u64 = 30;
const DEFAULT_FRAME_AGE_MS: u64 = 5_000;
const MAX_FINGER_MS: u64 = 60_000;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TapTextArgs {
    pub device_id: String,
    /// Any of these texts; the best match is touched.
    pub texts: Vec<String>,
    /// contains (default), exact (whole words), regex or fuzzy.
    pub mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    pub min_similarity: Option<f64>,
    pub min_confidence: Option<f64>,
    /// Look only in this part of the screen.
    pub roi: Option<Roi>,
    /// Press and hold instead of tapping.
    #[serde(default)]
    pub long_press: bool,
    /// How long to hold, 300 to 10000; 700 when left out. Only with longPress.
    pub duration_ms: Option<u64>,
    /// Added to the match's centre, -1 to 1 of the screen across.
    pub offset_x: Option<f64>,
    /// Added to the match's centre, -1 to 1 of the screen down.
    pub offset_y: Option<f64>,
    /// How long to wait for the text, 0 (one look) to 30; 5 when left out.
    pub timeout_secs: Option<u64>,
    /// Time between looks, 250 to 5000; 500 when left out.
    pub poll_ms: Option<u64>,
    /// The oldest picture the touch may rest on, 500 to 60000; 5000 when left out.
    pub max_frame_age_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TapElementArgs {
    pub device_id: String,
    pub text: Option<String>,
    pub content_desc: Option<String>,
    pub resource_id: Option<String>,
    /// For text and contentDesc: contains (default), exact or regex.
    pub match_mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub clickable_only: bool,
    pub roi: Option<Roi>,
    /// Which of the elements that fit, counted as find_elements lists them; 0 when left out.
    pub index: Option<usize>,
    /// Touch nothing when more than one element fits.
    #[serde(default)]
    pub require_unique: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct GesturePoint {
    /// Across the screen, 0 to 1.
    pub x: f64,
    /// Down the screen, 0 to 1.
    pub y: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Finger {
    /// The path, 1 to 256 points; one point holds still.
    pub points: Vec<GesturePoint>,
    /// How long the finger is down, 10 to 60000.
    pub duration_ms: u64,
    /// When it comes down, after the gesture starts; 0 to 60000.
    pub start_delay_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GestureArgs {
    pub device_id: String,
    /// 1 to 10 fingers. Two that move apart zoom in; two that move together zoom out.
    pub fingers: Vec<Finger>,
    pub screen: Option<Screen>,
}

fn run_device(device: &Device) -> RunDevice {
    RunDevice {
        id: device.id.clone(),
        name: device.name.clone(),
        online: true,
        resolution: Size { width: f64::from(device.resolution.width), height: f64::from(device.resolution.height) },
    }
}

fn done(mut value: Value, simulated: bool) -> ToolResult {
    if simulated {
        value["simulated"] = json!(true);
    }
    Ok(CallToolResult::structured(value))
}

/// With the number the followers got this input as, when somebody follows.
fn with_step(step: Option<u64>, mut value: Value) -> Value {
    if let Some(step) = step {
        value["mirroredStep"] = json!(step);
    }
    value
}

/// The sink of a flow step, which looks once more for a macro run just before it touches, and tells followers.
struct Unless {
    inner: Arc<dyn ActionSink>,
    cx: Context,
    caller: Caller,
    device: Device,
    held: Arc<AtomicBool>,
    mirrored: Arc<Mutex<Option<u64>>>,
}

impl ActionSink for Unless {
    fn perform<'a>(&'a self, action: DeviceAction, screen: (u32, u32), control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mirror = match follow::step_of(&action) {
                Some(step) => follow::watch(&self.cx, &self.caller, &self.device, step).await,
                None => None,
            };
            if self.cx.runs.device_busy(&self.device.id) {
                self.held.store(true, Ordering::Relaxed);
                return Err("a macro is running".into());
            }
            self.inner.perform(action, screen, control).await?;
            *self.mirrored.lock().unwrap_or_else(|e| e.into_inner()) = mirror.and_then(follow::Mirror::commit);
            Ok(())
        })
    }
}

/// What the engine said it did.
#[derive(Default)]
struct Seen(Mutex<Option<FlowEvent>>);

impl EventEmitter for Seen {
    fn emit(&self, event: FlowEvent) {
        if event.state == "action" {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(event);
        }
    }
}

fn offset(value: Option<f64>, name: &str) -> Result<f64, ToolError> {
    let value = value.unwrap_or(0.0);
    if !value.is_finite() || value.abs() > 1.0 {
        return Err(ToolError::invalid(format!("{name} is between -1 and 1")));
    }
    Ok(value)
}

async fn tap_text_of(cx: &Context, caller: &Caller, args: TapTextArgs) -> ToolResult {
    let device = screen::readable(cx, caller, &args.device_id, Level::Control, "tap_text").await?;
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    let spec = text_spec(args.texts, args.mode.as_deref(), args.case_sensitive, args.min_similarity, args.min_confidence)?;
    let area = area_of(args.roi)?;
    let offset = Point { x: offset(args.offset_x, "offsetX")?, y: offset(args.offset_y, "offsetY")? };
    let action = match (args.long_press, args.duration_ms) {
        (false, None) => Action::TapMatch { offset },
        (false, Some(_)) => return Err(ToolError::invalid("durationMs goes with longPress")),
        (true, held) => Action::LongPressMatch { offset, duration_ms: held.unwrap_or(DEFAULT_LONG_PRESS_MS).clamp(MIN_LONG_PRESS_MS, MAX_TOUCH_MS) },
    };
    let timeout = args.timeout_secs.unwrap_or(DEFAULT_TAP_WAIT_SECS).min(MAX_TAP_WAIT_SECS);
    let texts = spec.texts.clone();

    let mut step = Step::blank("tap", StepKind::Act);
    step.matching = Some(spec);
    step.roi = area.map(|a| FlowRoi { x: a.x, y: a.y, width: a.width, height: a.height });
    step.action = Some(action);
    step.timeout_ms = timeout * 1000;
    step.poll_ms = args.poll_ms.unwrap_or(500).clamp(250, 5_000);
    step.delay_ms = 0;
    let flow = Flow {
        schema: 2,
        revision: 0,
        limits: Limits {
            max_steps: Some(1),
            // The wait, and time to read and touch after it.
            max_runtime_ms: Some((timeout + 60) * 1000),
            max_frame_age_ms: args.max_frame_age_ms.unwrap_or(DEFAULT_FRAME_AGE_MS),
        },
        steps: vec![step],
    };
    if let Some(issue) = validate::validate(&flow).into_iter().find(|i| i.level == validate::Level::Error) {
        return Err(ToolError::invalid(format!("{}: {}", issue.field, issue.message)));
    }
    cx.throttle(caller, &format!("mcp-input:{}", device.id), 50)?;

    let simulated = cx.state.inner.adb_path.is_none();
    let ports = (crate::flow::adapters::phone_ports(cx.state.clone()))(run_device(&device));
    let guard = cx.input_control(&device.id);
    let held = Arc::new(AtomicBool::new(false));
    let mirrored = Arc::new(Mutex::new(None));
    let sink = Arc::new(Unless {
        inner: ports.sink,
        cx: cx.clone(),
        caller: caller.clone(),
        device: device.clone(),
        held: Arc::clone(&held),
        mirrored: Arc::clone(&mirrored),
    });
    let seen = Arc::new(Seen::default());
    let io = Io::live(ports.frames, ports.ocr, sink, seen.clone());
    let spec = RunSpec {
        flow,
        run_id: format!("mcp-{}", uuid::Uuid::new_v4().simple()),
        device_id: device.id.clone(),
        macro_id: "mcp".into(),
        repeat: Repeat::Cycles(1),
        from_step: None,
        only_step: None,
    };
    let finished = engine::run(spec, io, guard.control.clone()).await;

    let why = finished.message.strip_prefix("Step 1: ").unwrap_or(&finished.message);
    let error = match finished.reason {
        FlowReason::Completed => {
            let event = seen.0.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or_else(ToolError::internal)?;
            let step = *mirrored.lock().unwrap_or_else(|e| e.into_inner());
            return done(
                with_step(step, json!({
                    "ok": true,
                    "deviceId": device.id,
                    "action": event.action,
                    "matched": event.matched,
                    "similarity": event.similarity,
                    "confidence": event.confidence,
                    "box": event.area,
                    "point": event.target,
                    "frameAgeMs": event.frame_age_ms,
                })),
                simulated,
            );
        }
        FlowReason::OcrTimeout | FlowReason::MaxRuntime => {
            let named: Vec<String> = texts.iter().take(3).map(|t| format!("“{}”", t.chars().take(60).collect::<String>())).collect();
            ToolError::new(Code::Timeout, format!("{} was not found within {timeout} s: nothing was touched", named.join(" or ")))
        }
        FlowReason::StaleFrame => ToolError::new(Code::StaleFrame, short(why)),
        FlowReason::Offline => ToolError::new(Code::DeviceOffline, format!("{} is offline", device.name)),
        FlowReason::Cancelled => ToolError::new(Code::Cancelled, "Stopped."),
        _ if held.load(Ordering::Relaxed) => busy(&device),
        _ => ToolError::new(Code::Unavailable, short(why)),
    };
    Err(error)
}

async fn tap_element_of(cx: &Context, caller: &Caller, args: TapElementArgs) -> ToolResult {
    let device = screen::android(cx, caller, &args.device_id, Level::Control, "tap_element").await?;
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    let selector = Selector::new(args.text, args.content_desc, args.resource_id, args.match_mode.as_deref(), args.case_sensitive, args.clickable_only, args.roi)?;
    cx.throttle(caller, &format!("mcp-input:{}", device.id), 50)?;
    let simulated = cx.state.inner.adb_path.is_none();
    let guard = cx.input_control(&device.id);

    // Listed now, and touched straight after: never at a place read earlier.
    let listed = screen::elements(cx, &device, selector.keep()).await?;
    let found = selector.pick(&listed.nodes)?;
    let total = found.len();
    if total == 0 {
        return Err(ToolError::not_found("No element that fits is on the screen: nothing was touched."));
    }
    if args.require_unique && total > 1 {
        let listing: Vec<Value> = found.iter().take(10).enumerate().map(|(i, n)| element_json(i, n)).collect();
        return Err(ToolError::new(Code::ValidationFailed, format!("{total} elements fit: nothing was touched. Narrow the selector or give index.")).with("matches", Value::Array(listing)));
    }
    let index = args.index.unwrap_or(0);
    let node = *found.get(index).ok_or_else(|| ToolError::invalid(format!("index {index} is out of range: {total} elements fit")))?;
    if !node.enabled {
        return Err(ToolError::new(Code::ValidationFailed, "That element is disabled: nothing was touched."));
    }
    let (x, y) = node.area.center();
    if guard.control.stopped() {
        return Err(ToolError::new(Code::Cancelled, "Stopped."));
    }
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    let sink = (crate::flow::adapters::phone_ports(cx.state.clone()))(run_device(&device)).sink;
    let tap = DeviceAction::Press { point: Point { x, y }, duration_ms: TAP_MS };
    let mirror = match follow::step_of(&tap) {
        Some(step) => follow::watch(cx, caller, &device, step).await,
        None => None,
    };
    let sent = sink.perform(tap, listed.size, &guard.control).await;
    if guard.control.stopped() {
        return Err(ToolError::new(Code::Cancelled, "Stopped."));
    }
    sent.map_err(|message| ToolError::new(Code::Unavailable, format!("The phone did not take it: {}", short(&message))))?;
    let step = mirror.and_then(follow::Mirror::commit);
    done(with_step(step, json!({ "ok": true, "deviceId": device.id, "action": "tap", "element": element_json(index, node), "point": { "x": x, "y": y }, "total": total })), simulated)
}

/// The fingers as the gesture runner takes them: one slot each, positions kept on the screen.
fn strokes(fingers: Vec<Finger>) -> Result<Vec<GestureStroke>, ToolError> {
    if fingers.is_empty() || fingers.len() > MAX_STROKES {
        return Err(ToolError::invalid("fingers is a list of 1 to 10"));
    }
    let strokes = fingers
        .into_iter()
        .enumerate()
        .map(|(slot, finger)| {
            let n = slot + 1;
            if finger.points.is_empty() || finger.points.len() > MAX_POINTS {
                return Err(ToolError::invalid(format!("finger {n}: 1 to {MAX_POINTS} points")));
            }
            if !finger.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
                return Err(ToolError::invalid(format!("finger {n}: positions are numbers from 0 to 1")));
            }
            let start = finger.start_delay_ms.unwrap_or(0);
            if !(u64::from(MIN_STROKE_MS)..=MAX_FINGER_MS).contains(&finger.duration_ms) || start > MAX_FINGER_MS {
                return Err(ToolError::invalid(format!("finger {n}: durationMs is 10 to 60000 and startDelayMs 0 to 60000")));
            }
            Ok(GestureStroke {
                pointer: slot as u8,
                start_ms: start as u32,
                duration_ms: finger.duration_ms as u32,
                points: finger.points.iter().map(|p| NormalizedPoint { x: p.x.clamp(0.0, 1.0), y: p.y.clamp(0.0, 1.0) }).collect(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    crate::gesture::validate(&strokes).map_err(ToolError::invalid)?;
    Ok(strokes)
}

async fn gesture_of(cx: &Context, caller: &Caller, args: GestureArgs) -> ToolResult {
    let device = cx.online_phone(caller, &args.device_id, Level::Control, "mcp gesture").await?;
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    let strokes = strokes(args.fingers)?;
    cx.throttle(caller, &format!("mcp-input:{}", device.id), 50)?;
    let fingers = strokes.len();
    let mirror = follow::watch(cx, caller, &device, crate::follow::Action::Gesture { strokes: strokes.clone() }).await;
    let request = GestureRequest { mode: ControlMode::Selected, target_ids: vec![device.id.clone()], strokes };
    let guard = cx.input_control(&device.id);
    let options = GestureOptions { screen: args.screen.map(|s| (s.width, s.height)).filter(|(w, h)| *w > 0 && *h > 0), stop: Some(guard.control.clone()) };
    // The runner lifts every finger on an error and on a stop, also when this call is given up.
    let result = cx.state.handle_gesture_with(request, options).await;
    if guard.control.stopped() {
        return Err(ToolError::new(Code::Cancelled, "Stopped."));
    }
    let failed = |message: String| ToolError::new(Code::Unavailable, format!("The phone did not take it: {}", short(&message)));
    let result = result.map_err(failed)?;
    let target = result.targets.into_iter().find(|t| t.device_id == device.id).ok_or_else(|| failed("no answer".into()))?;
    if target.inject == InjectStatus::Error {
        return Err(failed(target.detail.unwrap_or_else(|| "touch failed".into())));
    }
    let step = mirror.and_then(follow::Mirror::commit);
    done(with_step(step, json!({ "ok": true, "deviceId": device.id, "action": "gesture", "fingers": fingers })), target.inject == InjectStatus::Stub)
}

#[tool_router(router = touch_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Find a text on the screen (OCR) and tap it, or press and hold it, in one step. A picture older than maxFrameAgeMs is taken and read again first; when the text is not there nothing is touched.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn tap_text(&self, Parameters(args): Parameters<TapTextArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { tap_text_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Find an Android element (as find_elements does) and tap its centre in one step. With requireUnique, several matches touch nothing.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn tap_element(&self, Parameters(args): Parameters<TapElementArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { tap_element_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Play 1 to 10 fingers along paths: pinch, zoom, drag, draw. Positions are 0 to 1 across the screen. More than one finger needs the phone's live screen; an iPhone over WebDriverAgent takes one finger.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn gesture(&self, Parameters(args): Parameters<GestureArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { gesture_of(&self.cx, &caller(&context)?, args).await }.await)
    }
}
