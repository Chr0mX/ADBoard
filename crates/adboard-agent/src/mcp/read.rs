//! Tools that only look: phones, their screens, the macro library and runs. The values built here are also the MCP
//! resources.

use super::errors::{short, Code, ToolError, ToolResult};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::api::{device_json, scrub_target_ids, visible_devices, visible_ids};
use crate::flow::snapshots;
use crate::macro_runner::MacroTab;
use crate::ocr::{self, ReadErrorKind, RgbImage, TextQuery};
use adboard_protocol::Device;
use base64::Engine as _;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

/// The smallest side a screenshot is scaled to while trying to get under the byte cap.
const SMALLEST_SIDE: u32 = 160;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceArgs {
    /// A phone's id, from list_devices.
    pub device_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScreenshotArgs {
    pub device_id: String,
    /// Longest side of the picture, in pixels. ADBoard's own cap still applies.
    pub max_px: Option<u32>,
}

/// A rectangle of the screen, each number 0 to 1.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct Roi {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadScreenArgs {
    pub device_id: String,
    /// The part of the screen to read; all of it when left out.
    pub roi: Option<Roi>,
    /// Texts to look for. Matches come back with their positions.
    #[serde(default)]
    pub texts: Vec<String>,
    /// contains (default), exact (whole words) or regex.
    pub mode: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MacroArgs {
    /// A macro's id, from list_macros.
    pub macro_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunsArgs {
    /// Only this phone's run.
    pub device_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FlowArgs {
    /// A flow (schema v2), the `flow` object of a macro. See docs/macros.md.
    pub flow: serde_json::Map<String, Value>,
}

pub fn reply(result: ToolResult) -> CallToolResult {
    result.unwrap_or_else(ToolError::into_result)
}

fn done(value: Value) -> ToolResult {
    Ok(CallToolResult::structured(value))
}

pub(super) fn caller(context: &RequestContext<RoleServer>) -> Result<Caller, ToolError> {
    super::caller_of(context).map_err(|_| ToolError::forbidden("Not signed in."))
}

/* ------------------------------ values ------------------------------ */

/// The phones this caller may see, as the REST API shows them.
pub async fn devices_value(cx: &Context, caller: &Caller) -> Value {
    let devices = cx.state.list_devices().await;
    json!({ "devices": visible_devices(&cx.auth.access.snapshot(), &caller.principal, &devices) })
}

/// The stored macro tabs, with phones this caller may not see taken out.
async fn macro_tabs(cx: &Context, caller: &Caller) -> (u64, Vec<Value>) {
    let Some(stored) = cx.store().get("macros") else {
        return (0, Vec::new());
    };
    let mut value = stored.value;
    if !caller.principal.is_global_admin() {
        let devices = cx.state.list_devices().await;
        scrub_target_ids(
            &mut value,
            &visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices),
        );
    }
    let tabs = value
        .get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    (stored.rev, tabs)
}

pub async fn macros_value(cx: &Context, caller: &Caller) -> Value {
    let (revision, tabs) = macro_tabs(cx, caller).await;
    let macros: Vec<Value> = tabs
        .iter()
        .map(|tab| {
            let flow = tab.get("flow").filter(|f| !f.is_null());
            let steps = flow
                .unwrap_or(tab)
                .get("steps")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            json!({
                "id": tab.get("id"),
                "name": tab.get("name"),
                "kind": if flow.is_some() { "flow" } else { "recorded" },
                "steps": steps,
                "targetIds": tab.get("targetIds").cloned().unwrap_or_else(|| json!([])),
            })
        })
        .collect();
    json!({ "revision": revision, "macros": macros })
}

/// The macro with this id, parsed as a run would parse it.
pub async fn find_tab(
    cx: &Context,
    caller: &Caller,
    macro_id: &str,
) -> Result<(Value, MacroTab), ToolError> {
    let (_, tabs) = macro_tabs(cx, caller).await;
    let value = tabs
        .into_iter()
        .find(|t| t.get("id").and_then(Value::as_str) == Some(macro_id))
        .ok_or_else(|| ToolError::not_found("No such macro."))?;
    let tab: MacroTab = serde_json::from_value(value.clone()).map_err(|error| {
        ToolError::new(
            Code::ValidationFailed,
            format!("This macro cannot be read: {}", short(&error.to_string())),
        )
    })?;
    Ok((value, tab))
}

/// Live and last runs on the phones this caller may see, each with its recent flow events.
pub async fn runs_value(cx: &Context, caller: &Caller, only: Option<&str>) -> Value {
    let devices = cx.state.list_devices().await;
    let visible = visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices);
    let view = cx.runs.view();
    let shown = |id: &str| {
        (caller.principal.is_global_admin() || visible.contains(id))
            && only.is_none_or(|only| only == id)
    };
    let runs: Vec<Value> = view
        .runs
        .iter()
        .filter(|run| shown(&run.device_id))
        .map(|run| {
            let mut value = serde_json::to_value(run).unwrap_or(Value::Null);
            // The buffer is per phone: leave out what an earlier run on it did.
            let events: Vec<_> = cx
                .recent_events(&run.device_id)
                .into_iter()
                .filter(|event| event.run_id == run.run_id)
                .collect();
            value["events"] = serde_json::to_value(events).unwrap_or(Value::Null);
            value
        })
        .collect();
    let paused: Vec<&String> = view.paused.iter().filter(|id| shown(id)).collect();
    json!({ "runs": runs, "paused": paused })
}

pub async fn health_value(cx: &Context, caller: &Caller) -> Value {
    let devices = cx.state.list_devices().await;
    let visible = visible_devices(&cx.auth.access.snapshot(), &caller.principal, &devices);
    let online = visible.iter().filter(|d| d["status"] == "online").count();
    let running = cx
        .runs
        .view()
        .runs
        .iter()
        .filter(|r| r.finished_at.is_none())
        .filter(|r| visible.iter().any(|d| d["id"] == r.device_id))
        .count();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "phones": visible.len(),
        "online": online,
        "running": running,
        "controlEnabled": caller.settings.control,
        "mockFleet": cx.state.inner.adb_path.is_none(),
        "textReading": ocr::models_dir().is_some(),
    })
}

/* ------------------------------ screenshot ------------------------------ */

/// `image` no longer than `max` on either side, each new pixel the average of those it covers.
fn shrink(image: &RgbImage, max: u32) -> RgbImage {
    let longest = image.width.max(image.height);
    if longest <= max || longest == 0 {
        return RgbImage {
            width: image.width,
            height: image.height,
            pixels: image.pixels.clone(),
        };
    }
    let size = |v: u32| (u64::from(v) * u64::from(max) / u64::from(longest)).max(1) as u32;
    let (width, height) = (size(image.width), size(image.height));
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    let span = |i: u32, new: u32, old: u32| {
        let from = (u64::from(i) * u64::from(old) / u64::from(new)) as usize;
        let to = (u64::from(i + 1) * u64::from(old) / u64::from(new)) as usize;
        from..to.max(from + 1)
    };
    for y in 0..height {
        let rows = span(y, height, image.height);
        for x in 0..width {
            let columns = span(x, width, image.width);
            let mut sum = [0u64; 3];
            for row in rows.clone() {
                for column in columns.clone() {
                    let at = (row * image.width as usize + column) * 3;
                    for (total, value) in sum.iter_mut().zip(&image.pixels[at..at + 3]) {
                        *total += u64::from(*value);
                    }
                }
            }
            let count = (rows.len() * columns.len()) as u64;
            pixels.extend(sum.iter().map(|total| (total / count) as u8));
        }
    }
    RgbImage {
        width,
        height,
        pixels,
    }
}

fn encode_png(image: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&image.pixels)
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub original: (u32, u32),
}

/// Scale a screenshot to fit both caps. Runs on the blocking pool.
pub fn fit(png: Vec<u8>, max_px: u32, max_bytes: usize) -> Result<Picture, String> {
    let image = ocr::decode_png(&png)?;
    let original = (image.width, image.height);
    if image.width.max(image.height) <= max_px && png.len() <= max_bytes {
        return Ok(Picture {
            png,
            width: original.0,
            height: original.1,
            original,
        });
    }
    let mut side = max_px.min(image.width.max(image.height));
    loop {
        let small = shrink(&image, side);
        let png = encode_png(&small)?;
        if png.len() <= max_bytes {
            return Ok(Picture {
                width: small.width,
                height: small.height,
                png,
                original,
            });
        }
        if side <= SMALLEST_SIDE {
            return Err("the screenshot cannot be made small enough for the byte limit".into());
        }
        side = (side * 7 / 10).max(SMALLEST_SIDE);
    }
}

fn snapshot_error(error: snapshots::Failed) -> ToolError {
    match error {
        snapshots::Failed::NoPhone | snapshots::Failed::NoSnapshot => {
            ToolError::not_found("No such phone.")
        }
        snapshots::Failed::Unavailable(message) => {
            ToolError::new(Code::Unavailable, short(&message))
        }
        snapshots::Failed::Other(message) => ToolError::new(
            Code::StaleFrame,
            format!("Could not get a current picture: {}", short(&message)),
        ),
    }
}

async fn screenshot_of(cx: &Context, caller: &Caller, args: ScreenshotArgs) -> ToolResult {
    // The REST API asks Control for a screenshot; so does this.
    let device: Device = cx
        .online_phone(caller, &args.device_id, Level::Control, "mcp screenshot")
        .await?;
    cx.throttle(caller, &format!("mcp-screenshot:{}", device.id), 12)?;
    let png = snapshots::picture(&cx.state, &device.id)
        .await
        .map_err(snapshot_error)?;
    let max_px = args
        .max_px
        .unwrap_or(caller.settings.limits.snapshot_max_px)
        .clamp(
            SMALLEST_SIDE,
            caller.settings.limits.snapshot_max_px.max(SMALLEST_SIDE),
        );
    let max_bytes = caller.settings.limits.snapshot_max_bytes;
    let picture = tokio::task::spawn_blocking(move || fit(png, max_px, max_bytes))
        .await
        .map_err(|_| ToolError::internal())?
        .map_err(|message| ToolError::new(Code::StaleFrame, short(&message)))?;
    let data = base64::engine::general_purpose::STANDARD.encode(&picture.png);
    let mut result = CallToolResult::success(vec![ContentBlock::image(data, "image/png")]);
    result.structured_content = Some(json!({
        "deviceId": device.id,
        "width": picture.width,
        "height": picture.height,
        "screenWidth": picture.original.0,
        "screenHeight": picture.original.1,
        "capturedAt": crate::events::now_ms(),
    }));
    Ok(result)
}

async fn read_screen_of(cx: &Context, caller: &Caller, args: ReadScreenArgs) -> ToolResult {
    let device = cx
        .online_phone(caller, &args.device_id, Level::View, "mcp read_screen")
        .await?;
    let area = super::screen::area_of(args.roi)?;
    let query = TextQuery {
        texts: args.texts,
        mode: args.mode.unwrap_or_else(|| "contains".into()),
        case_sensitive: args.case_sensitive,
    };
    if !matches!(query.mode.as_str(), "contains" | "exact" | "regex") {
        return Err(ToolError::invalid("mode is contains, exact or regex"));
    }
    if query.texts.len() > 20 || query.texts.iter().any(|t| t.len() > 500) {
        return Err(ToolError::invalid("too many or too long texts"));
    }
    // The same limit per phone as POST /api/ocr/read.
    cx.throttle(caller, &format!("mcp-ocr:{}", device.id), 12)?;
    let screen = ocr::read_screen(&cx.state, &device.id, area)
        .await
        .map_err(|error| match error.kind {
            ReadErrorKind::Unavailable => ToolError::new(Code::Unavailable, short(&error.message)),
            ReadErrorKind::UnknownDevice => ToolError::not_found("No such phone."),
            ReadErrorKind::Failed => ToolError::new(
                Code::StaleFrame,
                format!("Could not read the screen: {}", short(&error.message)),
            ),
        })?;
    let lines: Vec<Value> = screen
        .lines
        .iter()
        .map(|line| json!({ "text": line.text, "box": line.area, "confidence": line.confidence }))
        .collect();
    let mut value = json!({ "deviceId": device.id, "width": screen.width, "height": screen.height, "lines": lines, "ms": screen.ms, "cached": screen.cached });
    if !query.texts.is_empty() {
        let found = ocr::find_matches(&screen.lines, &query).map_err(ToolError::invalid)?;
        value["matches"] = serde_json::to_value(found).unwrap_or(Value::Null);
    }
    done(value)
}

async fn device_of(cx: &Context, caller: &Caller, args: DeviceArgs) -> ToolResult {
    let device = cx
        .phone(caller, &args.device_id, Level::View, "mcp get_device")
        .await?;
    let snap = cx.auth.access.snapshot();
    let mut value = json!({ "device": device_json(&snap, &caller.principal, &device) });
    let session = cx.state.inner.sessions.get_session(&device.serial).await;
    let frame = cx
        .state
        .inner
        .sessions
        .video_status_frame(&device.serial)
        .await;
    let stats = cx.state.video_hub().source_stats(&device.serial).await;
    // The stream knows the picture as it is turned now; the device list knows the panel.
    let (width, height) = (
        frame.width.unwrap_or(device.resolution.width),
        frame.height.unwrap_or(device.resolution.height),
    );
    value["screen"] = json!({ "width": width, "height": height, "orientation": if width > height { "landscape" } else { "portrait" } });
    value["stream"] = json!({
        "state": session.as_ref().map(|s| &s.stream),
        "note": session.as_ref().map(|s| &s.note),
        "frames": stats.frames,
        "lastFrameAgoMs": stats.idle.map(|d| d.as_millis() as u64),
    });
    done(value)
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindModelArgs {
    /// A model code (SM-N950F), a codename (greatlte) or words of the name (galaxy note8).
    pub query: String,
    /// 1 to 50; 10 when left out.
    pub limit: Option<usize>,
}

fn find_model_of(args: FindModelArgs) -> ToolResult {
    let limit = args.limit.unwrap_or(10);
    if !(1..=50).contains(&limit) || args.query.trim().is_empty() || args.query.len() > 100 {
        return Err(ToolError::invalid("query is 1 to 100 characters and limit 1 to 50"));
    }
    let phones = crate::phone_db::search(&args.query, limit)
        .ok_or_else(|| ToolError::new(Code::Unavailable, "The specification database has not been downloaded yet. This computer needs to reach cdn.jsdelivr.net."))?;
    Ok(CallToolResult::structured(serde_json::json!({ "phones": phones })))
}

#[tool_router(router = read_tools, vis = "pub(super)")]
impl Server {
    #[tool(description = "Look a phone model up in the specification database: names, model codes, codename, chip, RAM in MiB (smallest and largest) and screen sizes. Screen sizes are those the Play catalog lists, which can be below the panel's.")]
    async fn find_model(&self, Parameters(args): Parameters<FindModelArgs>) -> CallToolResult {
        reply(find_model_of(args))
    }

    #[tool(
        description = "The phones you may see, with their state."
    )]
    async fn list_devices(&self, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { done(devices_value(&self.cx, &caller(&context)?).await) }.await)
    }

    #[tool(
        description = "One phone: details, screen size and orientation, and how fresh its video stream is."
    )]
    async fn get_device(
        &self,
        Parameters(args): Parameters<DeviceArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { device_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "A PNG of the phone's screen now."
    )]
    async fn screenshot(
        &self,
        Parameters(args): Parameters<ScreenshotArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { screenshot_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "The text on the phone's screen (OCR), with each line's box as 0-1 of the screen; optionally where given texts are. `confidence` (0-1) is null when the text engine in use reports none."
    )]
    async fn read_screen(
        &self,
        Parameters(args): Parameters<ReadScreenArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { read_screen_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "The saved macros."
    )]
    async fn list_macros(&self, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { done(macros_value(&self.cx, &caller(&context)?).await) }.await)
    }

    #[tool(
        description = "One saved macro with all its steps. Pictures a flow looks for are shown as kept:… names."
    )]
    async fn get_macro(
        &self,
        Parameters(args): Parameters<MacroArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let (tab, _) = find_tab(&self.cx, &caller(&context)?, &args.macro_id).await?;
                done(json!({ "macro": super::authoring::without_pictures(tab) }))
            }
            .await,
        )
    }

    #[tool(
        description = "Running and last macro runs, with a flow run's recent events."
    )]
    async fn get_runs(
        &self,
        Parameters(args): Parameters<RunsArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let caller = caller(&context)?;
                if let Some(id) = &args.device_id {
                    self.cx
                        .phone(&caller, id, Level::View, "mcp get_runs")
                        .await?;
                }
                done(runs_value(&self.cx, &caller, args.device_id.as_deref()).await)
            }
            .await,
        )
    }

    #[tool(
        description = "Check a flow without saving or running it. Needs a Global Admin."
    )]
    async fn validate_flow(
        &self,
        Parameters(args): Parameters<FlowArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                self.cx.admin(&caller(&context)?, "mcp validate_flow")?;
                let mut flow = Value::Object(args.flow);
                let library = self.cx.store().get("macros").map(|s| s.value).unwrap_or(Value::Null);
                super::authoring::with_pictures(&mut flow, &library)?;
                done(
                    match crate::flow::validate::parse(&flow) {
                        Ok(_) => json!({ "valid": true, "issues": [] }),
                        Err(issues) => json!({ "valid": false, "issues": issues }),
                    },
                )
            }
            .await,
        )
    }

    #[tool(
        description = "Earlier saved versions of the macro library. Needs a Global Admin."
    )]
    async fn list_macro_revisions(&self, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                self.cx
                    .admin(&caller(&context)?, "mcp list_macro_revisions")?;
                done(json!({ "revisions": self.cx.store().history("macros").unwrap_or_default() }))
            }
            .await,
        )
    }
}
