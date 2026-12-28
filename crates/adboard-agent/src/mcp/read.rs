//! Tools that only look: phones, their screens, the macro library and runs. The values built here are also the MCP
//! resources.

use super::errors::{short, Code, ToolError, ToolResult};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::api::{device_json, scrub_target_ids, visible_devices, visible_ids};
use crate::flow::snapshots;
use crate::imaging::{fit, SMALLEST_SIDE};
use crate::macro_runner::MacroTab;
use crate::ocr::{self, ReadErrorKind, TextQuery};
use adboard_protocol::Device;
use base64::Engine as _;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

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
                // The schema a flow is written in; 1 is a recorded macro.
                "format": flow.map_or(json!(1), |f| f.get("schema").cloned().unwrap_or(Value::Null)),
                "steps": steps,
                "resumeOnRestart": tab.get("resumeOnRestart") == Some(&json!(true)),
                "targetIds": tab.get("targetIds").cloned().unwrap_or_else(|| json!([])),
            })
        })
        .collect();
    json!({ "revision": revision, "macros": macros })
}

/// One macro as a client gets it: without its pictures, and with a switch that is stored only when it is on.
pub fn macro_shown(mut tab: Value) -> Value {
    let resume = tab.get("resumeOnRestart") == Some(&json!(true));
    if tab.is_object() {
        tab["resumeOnRestart"] = json!(resume);
    }
    super::authoring::without_pictures(tab)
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

/// Without where its pictures are, for somebody who may not fetch them (that takes Control, as taking one does).
fn hide_paths(run: &mut Value) {
    let hide = |shot: &mut Value| {
        if let Some(shot) = shot.as_object_mut() {
            shot.remove("path");
            shot.insert("pathHidden".into(), json!(true));
        }
    };
    run.get_mut("screenshots").and_then(Value::as_array_mut).into_iter().flatten().for_each(hide);
    let told = |event: &mut Value| {
        if event.get("screenshot").is_some() {
            hide(&mut event["screenshot"]);
            // It names the file too.
            event.as_object_mut().expect("an event is an object").remove("detail");
        }
    };
    run.get_mut("events").and_then(Value::as_array_mut).into_iter().flatten().for_each(told);
    run.get_mut("flow").into_iter().for_each(told);
    for row in run.get_mut("devices").and_then(Value::as_object_mut).into_iter().flat_map(|m| m.values_mut()) {
        if row.get("detail").and_then(Value::as_str).is_some_and(|d| d.contains("Screenshots/")) {
            row.as_object_mut().expect("a row is an object").remove("detail");
        }
    }
}

/// Live and last runs on the phones this caller may see, each with its recent flow events.
pub async fn runs_value(cx: &Context, caller: &Caller, only: Option<&str>) -> Value {
    let devices = cx.state.list_devices().await;
    let visible = visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices);
    let snapshot = cx.auth.access.snapshot();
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
                .map(|mut event| {
                    event.screenshot.iter_mut().for_each(crate::notify::shots::refresh);
                    event
                })
                .collect();
            value["events"] = serde_json::to_value(events).unwrap_or(Value::Null);
            if !caller.principal.is_global_admin() && snapshot.level(&caller.principal, &run.device_id) < Level::Control {
                hide_paths(&mut value);
            }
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
                done(json!({ "macro": macro_shown(tab) }))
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
