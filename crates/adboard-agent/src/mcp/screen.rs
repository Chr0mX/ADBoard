//! Finding things on a screen by their text, their element or their picture, and waiting for them. These only look:
//! all need View on the phone. The reading, matching and element listing are the ones flow macros use.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{caller, reply, Roi};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::flow::matching::{self, Found};
use crate::flow::nodes::{self, Keep, UiNode};
use crate::flow::ports::{search_picture, FrameError, OcrError};
use crate::flow::schema::{FindBy, MatchMode, MatchSpec, NodeSpec, Target, TemplateSpec};
use crate::flow::snapshots::{self, Listed};
use crate::flow::{template, validate};
use crate::macro_runner::{RunDevice, Size};
use crate::ocr::{self, Area, ReadErrorKind, RgbImage};
use adboard_protocol::{Device, DeviceStatus, Platform};
use base64::Engine as _;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

const MAX_TEXTS: usize = 20;
const MAX_TEXT_BYTES: usize = 500;
/// Matches one answer carries.
const MAX_MATCHES: usize = 100;
const DEFAULT_NODES: usize = 500;
const MAX_NODES: usize = 2_000;
/// Elements past this many bytes of JSON are left out, and the answer says so.
const MAX_NODE_BYTES: usize = 200 * 1024;
const DEFAULT_WAIT_SECS: u64 = 10;
pub(super) const MAX_WAIT_SECS: u64 = 60;
const MIN_TEXT_POLL_MS: u64 = 250;
/// `uiautomator` takes longer than a screenshot.
const MIN_ELEMENT_POLL_MS: u64 = 350;
const MAX_POLL_MS: u64 = 5_000;
const DEFAULT_POLL_MS: u64 = 500;
/// Waits running at once, over all clients of this server.
pub(super) const MAX_WAITS: usize = 8;
/// Reads in a row that may fail before a wait gives up.
const MAX_READ_ERRORS: u32 = 3;
/// Places one picture search answers with.
const MAX_PICTURE_MATCHES: usize = 5;
/// An inline picture is at most this much base64 (the decoder allows 48 KB of PNG).
const MAX_INLINE_CHARS: usize = template::MAX_PNG_BYTES / 3 * 4 + 8;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocateTextArgs {
    pub device_id: String,
    /// Any of these texts.
    pub texts: Vec<String>,
    /// contains (default), exact (whole words), regex or fuzzy (allows OCR mistakes).
    pub mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    /// fuzzy only: the lowest similarity accepted, 0 to 1. 0.85 when left out.
    pub min_similarity: Option<f64>,
    /// Lowest OCR confidence accepted, 0 to 1. Ignored by a text engine that reports none.
    pub min_confidence: Option<f64>,
    /// The part of the screen to read; all of it when left out.
    pub roi: Option<Roi>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitTextArgs {
    pub device_id: String,
    /// Any of these texts.
    pub texts: Vec<String>,
    /// contains (default), exact, regex or fuzzy.
    pub mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    pub min_similarity: Option<f64>,
    pub min_confidence: Option<f64>,
    pub roi: Option<Roi>,
    /// 1 to 60; 10 when left out.
    pub timeout_secs: Option<u64>,
    /// Time between looks, 250 to 5000; 500 when left out.
    pub poll_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DumpArgs {
    pub device_id: String,
    /// Only elements with a text, a description or an id, and those that react to touch.
    #[serde(default)]
    pub compact: bool,
    /// 1 to 2000; 500 when left out.
    pub max_nodes: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindElementsArgs {
    pub device_id: String,
    /// The element's text. All of text, contentDesc and resourceId that are given must fit.
    pub text: Option<String>,
    /// What a screen reader says for it.
    pub content_desc: Option<String>,
    /// `package:id/name`, or only `name`.
    pub resource_id: Option<String>,
    /// For text and contentDesc: contains (default), exact or regex.
    pub match_mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    /// Only elements whose own `clickable` flag is set. A text inside a row that reacts to touch has none.
    #[serde(default)]
    pub clickable_only: bool,
    /// Only elements whose middle is in this part of the screen.
    pub roi: Option<Roi>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitElementArgs {
    pub device_id: String,
    pub text: Option<String>,
    pub content_desc: Option<String>,
    pub resource_id: Option<String>,
    pub match_mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub clickable_only: bool,
    pub roi: Option<Roi>,
    /// 1 to 60; 10 when left out.
    pub timeout_secs: Option<u64>,
    /// Time between looks, 350 to 5000; 500 when left out.
    pub poll_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct PictureScreen {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateArgs {
    pub device_id: String,
    /// A PNG inside ADBoard's Files folder (Global Admin only). Give this or templateBase64.
    pub template_path: Option<String>,
    /// The PNG itself: at most 48 KB, each side 12 to 400 pixels, not one flat colour.
    pub template_base64: Option<String>,
    /// The size of the screen the picture was cut from (screenshot's screenWidth and screenHeight). The size of this
    /// phone's screen now when left out.
    pub template_screen: Option<PictureScreen>,
    /// Lowest likeness accepted, 0.5 to 1; 0.85 when left out.
    pub threshold: Option<f64>,
    /// How much larger or smaller it is also looked for, 0 to 0.5; 0.1 when left out.
    pub scale_tolerance: Option<f64>,
    pub roi: Option<Roi>,
    /// 1 to 5; 1 when left out. A phone on another computer answers with the best one only.
    pub max_matches: Option<usize>,
}

/* ------------------------------ shared ------------------------------ */

pub(super) fn area_of(roi: Option<Roi>) -> Result<Option<Area>, ToolError> {
    let Some(roi) = roi else { return Ok(None) };
    let finite = [roi.x, roi.y, roi.width, roi.height].iter().all(|v| v.is_finite());
    finite
        .then(|| Area { x: roi.x, y: roi.y, width: roi.width, height: roi.height }.clamped())
        .flatten()
        .map(Some)
        .ok_or_else(|| ToolError::invalid("roi must cover part of the screen, as numbers from 0 to 1"))
}

fn first_error(issues: &[validate::Issue]) -> Result<(), ToolError> {
    match issues.iter().find(|i| i.level == validate::Level::Error) {
        Some(issue) => Err(ToolError::invalid(format!("{}: {}", issue.field, issue.message))),
        None => Ok(()),
    }
}

pub(super) fn text_spec(
    texts: Vec<String>,
    mode: Option<&str>,
    case_sensitive: bool,
    min_similarity: Option<f64>,
    min_confidence: Option<f64>,
) -> Result<MatchSpec, ToolError> {
    let mode = match mode.unwrap_or("contains") {
        "contains" => MatchMode::Contains,
        "exact" => MatchMode::Exact,
        "regex" => MatchMode::Regex,
        "fuzzy" => MatchMode::Fuzzy,
        _ => return Err(ToolError::invalid("mode is contains, exact, regex or fuzzy")),
    };
    if texts.len() > MAX_TEXTS || texts.iter().any(|t| t.len() > MAX_TEXT_BYTES) {
        return Err(ToolError::invalid("at most 20 texts of at most 500 bytes"));
    }
    let mut spec = MatchSpec::new(&[], mode);
    spec.texts = texts;
    spec.case_sensitive = case_sensitive;
    spec.min_confidence = min_confidence.unwrap_or(0.0);
    if let Some(similarity) = min_similarity {
        spec.min_similarity = similarity;
    }
    first_error(&validate::check_preview(None, Target { find: FindBy::Ocr, matching: Some(&spec), template: None, node: None }))?;
    if !spec.has_text() {
        return Err(ToolError::invalid("texts: enter the text to look for"));
    }
    Ok(spec)
}

/// The phone, when ADBoard can take a picture of its screen (what `read_screen` needs).
pub(super) async fn readable(cx: &Context, caller: &Caller, device_id: &str, need: Level, tool: &str) -> Result<Device, ToolError> {
    let device = cx.online_phone(caller, device_id, need, &format!("mcp {tool}")).await?;
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(ToolError::new(Code::Unavailable, crate::virtual_display::NO_SCREEN_TEXT));
    }
    // The mock fleet's iPhones have the same sample screen as its other phones.
    if device.platform == Platform::Ios && cx.state.inner.adb_path.is_some() {
        return Err(ToolError::new(Code::Unavailable, "ADBoard cannot read an iPhone's screen yet."));
    }
    Ok(device)
}

/// The phone, when it can list the elements on its screen.
pub(super) async fn android(cx: &Context, caller: &Caller, device_id: &str, need: Level, tool: &str) -> Result<Device, ToolError> {
    let device = cx.online_phone(caller, device_id, need, &format!("mcp {tool}")).await?;
    if device.platform == Platform::Ios {
        return Err(ToolError::new(Code::Unavailable, "UI elements can only be read on an Android phone."));
    }
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(ToolError::new(Code::Unavailable, "A virtual display has no list of elements: use text or a picture."));
    }
    Ok(device)
}

async fn still_online(cx: &Context, device: &Device) -> Result<(), ToolError> {
    let online = cx.state.list_devices().await.iter().any(|d| d.id == device.id && d.status == DeviceStatus::Online);
    online.then_some(()).ok_or_else(|| ToolError::new(Code::DeviceOffline, format!("{} is offline", device.name)))
}

/* ------------------------------ text ------------------------------ */

struct TextRead {
    matches: Vec<Found>,
    width: u32,
    height: u32,
    /// When the capture started: the picture is no older than this.
    captured_at_ms: u64,
}

/// A failed look, and whether looking again could help.
struct Missed {
    error: ToolError,
    again: bool,
}

async fn read_text(cx: &Context, device: &Device, area: Option<Area>, spec: &MatchSpec) -> Result<TextRead, Missed> {
    let captured_at_ms = crate::events::now_ms();
    let screen = ocr::read_screen(&cx.state, &device.id, area).await.map_err(|error| match error.kind {
        ReadErrorKind::Unavailable => Missed { error: ToolError::new(Code::Unavailable, short(&error.message)), again: false },
        ReadErrorKind::UnknownDevice => Missed { error: ToolError::not_found("No such phone."), again: false },
        ReadErrorKind::Failed => Missed {
            error: ToolError::new(Code::StaleFrame, format!("Could not read the screen: {}", short(&error.message))),
            again: true,
        },
    })?;
    let matches = matching::find(&screen.lines, spec).map_err(|message| Missed { error: ToolError::invalid(short(&message)), again: false })?;
    Ok(TextRead { matches, width: screen.width, height: screen.height, captured_at_ms })
}

fn point_json(area: Area) -> Value {
    let (x, y) = area.center();
    json!({ "x": x, "y": y })
}

fn match_json(found: &Found) -> Value {
    json!({
        "text": found.text,
        "value": found.value,
        "similarity": found.similarity,
        "confidence": found.confidence,
        "box": found.area,
        "center": point_json(found.area),
        "line": found.line,
    })
}

fn matches_json(device: &Device, read: &TextRead) -> Value {
    json!({
        "deviceId": device.id,
        "width": read.width,
        "height": read.height,
        "capturedAtMs": read.captured_at_ms,
        "total": read.matches.len(),
        "matches": read.matches.iter().take(MAX_MATCHES).map(match_json).collect::<Vec<_>>(),
    })
}

async fn locate_text_of(cx: &Context, caller: &Caller, args: LocateTextArgs) -> ToolResult {
    let device = readable(cx, caller, &args.device_id, Level::View, "locate_text").await?;
    let area = area_of(args.roi)?;
    let spec = text_spec(args.texts, args.mode.as_deref(), args.case_sensitive, args.min_similarity, args.min_confidence)?;
    cx.throttle(caller, &format!("mcp-ocr:{}", device.id), 12)?;
    let read = read_text(cx, &device, area, &spec).await.map_err(|missed| missed.error)?;
    Ok(CallToolResult::structured(matches_json(&device, &read)))
}

/* ------------------------------ waiting ------------------------------ */

/// One bounded wait: when it ends, and what has been seen of it.
struct Wait {
    started: Instant,
    deadline: Instant,
    every: Duration,
    reads: u32,
    errors: u32,
    last_error: Option<ToolError>,
}

impl Wait {
    fn new(timeout_secs: Option<u64>, poll_ms: Option<u64>, min_poll_ms: u64) -> Self {
        let started = Instant::now();
        let timeout = timeout_secs.unwrap_or(DEFAULT_WAIT_SECS).clamp(1, MAX_WAIT_SECS);
        Self {
            started,
            deadline: started + Duration::from_secs(timeout),
            every: Duration::from_millis(poll_ms.unwrap_or(DEFAULT_POLL_MS).clamp(min_poll_ms, MAX_POLL_MS)),
            reads: 0,
            errors: 0,
            last_error: None,
        }
    }

    fn read(&mut self) {
        self.reads += 1;
        self.errors = 0;
    }

    fn missed(&mut self, missed: Missed) -> Result<(), ToolError> {
        self.errors += 1;
        if !missed.again || self.errors >= MAX_READ_ERRORS {
            return Err(missed.error);
        }
        self.last_error = Some(missed.error);
        Ok(())
    }

    /// Sleep until the next look. `false`: the time is up.
    async fn next(&mut self) -> bool {
        let now = Instant::now();
        if now >= self.deadline {
            return false;
        }
        tokio::time::sleep(self.every.min(self.deadline - now)).await;
        true
    }

    fn waited_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// The time is up. A screen never read is not "not there".
    fn over(self, what: &str) -> ToolError {
        match self.last_error {
            Some(error) if self.reads == 0 => error,
            _ => ToolError::new(Code::Timeout, format!("{what} after {} s", self.waited_ms() / 1000)),
        }
    }
}

fn a_turn(cx: &Context) -> Result<tokio::sync::OwnedSemaphorePermit, ToolError> {
    Arc::clone(&cx.waits)
        .try_acquire_owned()
        .map_err(|_| ToolError::new(Code::RateLimited, "Too many waits are running. Try again when one has ended."))
}

fn quoted(texts: &[String]) -> String {
    let named: Vec<String> = texts.iter().take(3).map(|t| format!("“{}”", t.chars().take(60).collect::<String>())).collect();
    named.join(" or ")
}

async fn wait_text(cx: &Context, caller: &Caller, args: WaitTextArgs, gone: bool) -> ToolResult {
    let tool = if gone { "wait_until_gone" } else { "wait_for_text" };
    let device = readable(cx, caller, &args.device_id, Level::View, tool).await?;
    let area = area_of(args.roi)?;
    let spec = text_spec(args.texts, args.mode.as_deref(), args.case_sensitive, args.min_similarity, args.min_confidence)?;
    cx.throttle(caller, &format!("mcp-wait:{}", device.id), 6)?;
    let _turn = a_turn(cx)?;
    let mut wait = Wait::new(args.timeout_secs, args.poll_ms, MIN_TEXT_POLL_MS);
    loop {
        still_online(cx, &device).await?;
        match read_text(cx, &device, area, &spec).await {
            Ok(read) => {
                wait.read();
                if gone && read.matches.is_empty() {
                    return Ok(CallToolResult::structured(json!({
                        "deviceId": device.id, "gone": true, "capturedAtMs": read.captured_at_ms,
                        "waitedMs": wait.waited_ms(), "reads": wait.reads,
                    })));
                }
                if !gone && !read.matches.is_empty() {
                    let mut value = matches_json(&device, &read);
                    value["waitedMs"] = json!(wait.waited_ms());
                    value["reads"] = json!(wait.reads);
                    return Ok(CallToolResult::structured(value));
                }
            }
            Err(missed) => wait.missed(missed)?,
        }
        if !wait.next().await {
            let what = if gone { "was still shown" } else { "did not appear" };
            return Err(wait.over(&format!("{} {what}", quoted(&spec.texts))));
        }
    }
}

/* ------------------------------ elements ------------------------------ */

/// `uiautomator` cannot run twice at once on a phone.
fn dump_lock(serial: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(locks.entry(serial.to_string()).or_default())
}

pub(super) async fn elements(cx: &Context, device: &Device, keep: Keep) -> Result<Listed, ToolError> {
    let lock = dump_lock(&device.serial);
    let _held = lock.lock().await;
    snapshots::tree(&cx.state, &device.id, keep).await.map_err(|failed| match failed {
        snapshots::Failed::NoPhone => ToolError::not_found("No such phone."),
        snapshots::Failed::NoSnapshot => ToolError::new(Code::Unavailable, "The computer with this phone runs an older ADBoard: update it first."),
        snapshots::Failed::Unavailable(message) | snapshots::Failed::Other(message) => ToolError::new(Code::Unavailable, short(&message)),
    })
}

/// Which elements a call means.
pub(super) struct Selector {
    spec: NodeSpec,
    roi: Area,
    clickable_only: bool,
}

impl Selector {
    pub(super) fn new(
        text: Option<String>,
        content_desc: Option<String>,
        resource_id: Option<String>,
        match_mode: Option<&str>,
        case_sensitive: bool,
        clickable_only: bool,
        roi: Option<Roi>,
    ) -> Result<Self, ToolError> {
        let mode = match match_mode.unwrap_or("contains") {
            "contains" => MatchMode::Contains,
            "exact" => MatchMode::Exact,
            "regex" => MatchMode::Regex,
            _ => return Err(ToolError::invalid("matchMode is contains, exact or regex")),
        };
        let spec = NodeSpec {
            text: text.unwrap_or_default(),
            content_desc: content_desc.unwrap_or_default(),
            resource_id: resource_id.unwrap_or_default(),
            mode,
            case_sensitive,
        };
        first_error(&validate::check_preview(None, Target { find: FindBy::UiNode, matching: None, template: None, node: Some(&spec) }))?;
        if !nodes::names_something(&spec) && !clickable_only && roi.is_none() {
            return Err(ToolError::invalid("give text, contentDesc, resourceId, clickableOnly or roi (dump_ui_hierarchy lists everything)"));
        }
        Ok(Self { spec, roi: area_of(roi)?.unwrap_or(Area::FULL), clickable_only })
    }

    /// Elements without a text, description or id can only be meant when none of those is asked for.
    pub(super) fn keep(&self) -> Keep {
        if nodes::names_something(&self.spec) {
            Keep::Named
        } else {
            Keep::Every
        }
    }

    /// The elements it means, usable ones first.
    pub(super) fn pick<'a>(&self, all: &'a [UiNode]) -> Result<Vec<&'a UiNode>, ToolError> {
        let mut picked: Vec<&UiNode> = if nodes::names_something(&self.spec) {
            let found = nodes::find(all, self.roi, &self.spec).map_err(|message| ToolError::invalid(short(&message)))?;
            found.into_iter().filter_map(|f| all.get(f.line)).collect()
        } else {
            all.iter().filter(|n| self.roi.contains(n.area.center())).collect()
        };
        picked.retain(|n| !self.clickable_only || n.clickable);
        picked.sort_by_key(|n| !n.enabled);
        Ok(picked)
    }
}

fn node_json(node: &UiNode) -> Value {
    json!({
        "text": node.text,
        "contentDesc": node.content_desc,
        "resourceId": node.resource_id,
        "class": node.class,
        "clickable": node.clickable,
        "enabled": node.enabled,
        "bounds": node.area,
        "depth": node.depth,
    })
}

pub(super) fn element_json(index: usize, node: &UiNode) -> Value {
    let mut value = node_json(node);
    value["index"] = json!(index);
    value["center"] = point_json(node.area);
    value
}

fn elements_json(device: &Device, found: &[&UiNode], captured_at_ms: u64) -> Value {
    let matches: Vec<Value> = found.iter().take(MAX_MATCHES).enumerate().map(|(i, n)| element_json(i, n)).collect();
    json!({ "deviceId": device.id, "capturedAtMs": captured_at_ms, "total": found.len(), "matches": matches })
}

async fn dump_of(cx: &Context, caller: &Caller, args: DumpArgs) -> ToolResult {
    let device = android(cx, caller, &args.device_id, Level::View, "dump_ui_hierarchy").await?;
    let most = args.max_nodes.unwrap_or(DEFAULT_NODES);
    if most == 0 || most > MAX_NODES {
        return Err(ToolError::invalid("maxNodes is 1 to 2000"));
    }
    cx.throttle(caller, &format!("mcp-ui:{}", device.id), 12)?;
    let captured_at_ms = crate::events::now_ms();
    let listed = elements(cx, &device, Keep::Every).await?;
    let wanted: Vec<&UiNode> = listed
        .nodes
        .iter()
        .filter(|n| !args.compact || n.clickable || !(n.text.is_empty() && n.content_desc.is_empty() && n.resource_id.is_empty()))
        .collect();
    let mut bytes = 0;
    let mut nodes = Vec::new();
    for node in wanted.iter().take(most) {
        let value = node_json(node);
        bytes += value.to_string().len();
        if bytes > MAX_NODE_BYTES {
            break;
        }
        nodes.push(value);
    }
    Ok(CallToolResult::structured(json!({
        "deviceId": device.id,
        "screenWidth": listed.size.0,
        "screenHeight": listed.size.1,
        "capturedAtMs": captured_at_ms,
        "total": wanted.len(),
        "returned": nodes.len(),
        "truncated": nodes.len() < wanted.len(),
        "nodes": nodes,
    })))
}

async fn find_elements_of(cx: &Context, caller: &Caller, args: FindElementsArgs) -> ToolResult {
    let device = android(cx, caller, &args.device_id, Level::View, "find_elements").await?;
    let selector = Selector::new(args.text, args.content_desc, args.resource_id, args.match_mode.as_deref(), args.case_sensitive, args.clickable_only, args.roi)?;
    cx.throttle(caller, &format!("mcp-ui:{}", device.id), 12)?;
    let captured_at_ms = crate::events::now_ms();
    let listed = elements(cx, &device, selector.keep()).await?;
    let found = selector.pick(&listed.nodes)?;
    Ok(CallToolResult::structured(elements_json(&device, &found, captured_at_ms)))
}

async fn wait_element(cx: &Context, caller: &Caller, args: WaitElementArgs) -> ToolResult {
    let device = android(cx, caller, &args.device_id, Level::View, "wait_for_element").await?;
    let selector = Selector::new(args.text, args.content_desc, args.resource_id, args.match_mode.as_deref(), args.case_sensitive, args.clickable_only, args.roi)?;
    cx.throttle(caller, &format!("mcp-wait:{}", device.id), 6)?;
    let _turn = a_turn(cx)?;
    let mut wait = Wait::new(args.timeout_secs, args.poll_ms, MIN_ELEMENT_POLL_MS);
    loop {
        still_online(cx, &device).await?;
        let captured_at_ms = crate::events::now_ms();
        match elements(cx, &device, selector.keep()).await {
            Ok(listed) => {
                wait.read();
                let found = selector.pick(&listed.nodes)?;
                if !found.is_empty() {
                    let mut value = elements_json(&device, &found, captured_at_ms);
                    value["waitedMs"] = json!(wait.waited_ms());
                    value["reads"] = json!(wait.reads);
                    return Ok(CallToolResult::structured(value));
                }
            }
            // A screen that is still moving lists nothing for a moment.
            Err(error) => wait.missed(Missed { error, again: true })?,
        }
        if !wait.next().await {
            return Err(wait.over("No element that fits appeared"));
        }
    }
}

/* ------------------------------ pictures ------------------------------ */

/// The width and height a PNG says it has, before anything is decoded.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let header = png.get(..24).filter(|h| h.starts_with(b"\x89PNG\r\n\x1a\n") && &h[12..16] == b"IHDR")?;
    let side = |at: usize| u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    Some((side(16), side(20)))
}

async fn template_png(cx: &Context, caller: &Caller, path: Option<String>, inline: Option<String>) -> Result<Vec<u8>, ToolError> {
    let png = match (path, inline) {
        (Some(path), None) => {
            // The Files folder is a Global Admin's, as for push_file.
            cx.admin(caller, "mcp match_template")?;
            let root = cx.files_root();
            super::files::blocking(move || super::files::read_for_push(&root, &path, template::MAX_PNG_BYTES as u64)).await?.1
        }
        (None, Some(inline)) => {
            let inline = inline.trim();
            let data = inline.strip_prefix("data:image/png;base64,").unwrap_or(inline);
            if data.len() > MAX_INLINE_CHARS {
                return Err(ToolError::invalid("the picture is over 48 KB: choose a smaller part of the screen"));
            }
            base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| ToolError::invalid("templateBase64 is not valid base64"))?
        }
        _ => return Err(ToolError::invalid("give templatePath or templateBase64, one of the two")),
    };
    let fits = |side: u32| (template::MIN_SIDE..=template::MAX_SIDE).contains(&side);
    match png_size(&png) {
        Some((width, height)) if fits(width) && fits(height) => Ok(png),
        Some(_) => Err(ToolError::invalid("each side of the picture is 12 to 400 pixels")),
        None => Err(ToolError::invalid("the picture is not a PNG")),
    }
}

/// Paint over a found place, so the next search finds another one.
fn blank(image: &mut RgbImage, area: Area) {
    let (w, h) = (f64::from(image.width), f64::from(image.height));
    let (x0, x1) = ((area.x * w).floor() as usize, ((area.x + area.width) * w).ceil().min(w) as usize);
    let (y0, y1) = ((area.y * h).floor() as usize, ((area.y + area.height) * h).ceil().min(h) as usize);
    let stride = image.width as usize * 3;
    for row in y0..y1 {
        image.pixels[row * stride + x0 * 3..row * stride + x1 * 3].fill(127);
    }
}

async fn match_template_of(cx: &Context, caller: &Caller, args: TemplateArgs) -> ToolResult {
    let device = readable(cx, caller, &args.device_id, Level::View, "match_template").await?;
    let area = area_of(args.roi)?.unwrap_or(Area::FULL);
    let most = args.max_matches.unwrap_or(1);
    if most == 0 || most > MAX_PICTURE_MATCHES {
        return Err(ToolError::invalid("maxMatches is 1 to 5"));
    }
    let png = template_png(cx, caller, args.template_path, args.template_base64).await?;
    let mut spec = TemplateSpec { image: base64::engine::general_purpose::STANDARD.encode(png), ..TemplateSpec::blank() };
    if let Some(threshold) = args.threshold {
        spec.min_similarity = threshold;
    }
    if let Some(tolerance) = args.scale_tolerance {
        spec.scale_tolerance = tolerance;
    }
    cx.throttle(caller, &format!("mcp-template:{}", device.id), 12)?;
    let phone = RunDevice {
        id: device.id.clone(),
        name: device.name.clone(),
        online: true,
        resolution: Size { width: f64::from(device.resolution.width), height: f64::from(device.resolution.height) },
    };
    let ports = (crate::flow::adapters::phone_ports(cx.state.clone()))(phone);
    let captured_at_ms = crate::events::now_ms();
    let frame = ports.frames.grab().await.map_err(|error| match error {
        FrameError::Offline => ToolError::new(Code::DeviceOffline, format!("{} is offline", device.name)),
        FrameError::Failed(message) => ToolError::new(Code::StaleFrame, format!("Could not get a current picture: {}", short(&message))),
    })?;
    let screen = args.template_screen.unwrap_or(PictureScreen { width: frame.width, height: frame.height });
    (spec.screen_width, spec.screen_height) = (screen.width, screen.height);
    first_error(&validate::check_preview(None, Target { find: FindBy::TemplateMatch, matching: None, template: Some(&spec), node: None }))?;

    let failed = |error: OcrError| match error {
        OcrError::Unavailable(message) | OcrError::Failed(message) => ToolError::new(Code::Unavailable, short(&message)),
    };
    let mut found: Vec<Found> = ports.ocr.find_picture(&frame, area, &spec).await.map_err(failed)?.into_iter().collect();
    // More places need the pixels here: a phone on another computer answers with its best one.
    let mut searched_here = false;
    if let Some(pixels) = frame.pixels.as_ref() {
        searched_here = true;
        let mut rest: RgbImage = RgbImage { width: pixels.width, height: pixels.height, pixels: pixels.pixels.clone() };
        while !found.is_empty() && found.len() < most {
            blank(&mut rest, found[found.len() - 1].area);
            let next = search_picture(Some(Arc::new(RgbImage { width: rest.width, height: rest.height, pixels: rest.pixels.clone() })), area, spec.clone())
                .await
                .map_err(failed)?;
            // A place next to one already found is the same thing seen again.
            match next.filter(|next| !found.iter().any(|f| f.area.contains(next.area.center()))) {
                Some(next) => found.push(next),
                None => break,
            }
        }
    }
    let matches: Vec<Value> = found.iter().map(|f| json!({ "score": f.similarity, "box": f.area, "center": point_json(f.area) })).collect();
    let mut value = json!({
        "deviceId": device.id,
        "screenWidth": frame.width,
        "screenHeight": frame.height,
        "capturedAtMs": captured_at_ms,
        "matches": matches,
    });
    if most > 1 && !searched_here {
        value["bestOnly"] = json!(true);
    }
    Ok(CallToolResult::structured(value))
}

/* ------------------------------ tools ------------------------------ */

#[tool_router(router = screen_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "The accessibility tree of an Android screen (UI Automator): each element's text, contentDesc, resourceId, class, clickable, enabled, depth and bounds (0-1 of the screen). Games drawn on one surface list nothing useful: use locate_text or match_template there.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn dump_ui_hierarchy(&self, Parameters(args): Parameters<DumpArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { dump_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Android elements that fit a text, description or id, with their centres. Usable ones come first.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn find_elements(&self, Parameters(args): Parameters<FindElementsArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { find_elements_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Where given texts are on the screen now (OCR), best first, with boxes and centres as 0-1.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn locate_text(&self, Parameters(args): Parameters<LocateTextArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { locate_text_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Where a small picture (PNG) is on the screen now, with its likeness (score) and centre. No match is an empty list.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn match_template(&self, Parameters(args): Parameters<TemplateArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { match_template_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Wait until one of the texts is on the screen (OCR). Fails with `timeout` after timeoutSecs.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn wait_for_text(&self, Parameters(args): Parameters<WaitTextArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { wait_text(&self.cx, &caller(&context)?, args, false).await }.await)
    }

    #[tool(
        description = "Wait until none of the texts is on the screen (OCR). Fails with `timeout` after timeoutSecs.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn wait_until_gone(&self, Parameters(args): Parameters<WaitTextArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { wait_text(&self.cx, &caller(&context)?, args, true).await }.await)
    }

    #[tool(
        description = "Wait until an Android element that fits is on the screen. Fails with `timeout` after timeoutSecs.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn wait_for_element(&self, Parameters(args): Parameters<WaitElementArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { wait_element(&self.cx, &caller(&context)?, args).await }.await)
    }
}
