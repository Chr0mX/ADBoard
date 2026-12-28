//! Tools that act on a phone. Input goes through the same path a flow macro uses, one phone at a time, and is
//! refused while a macro run holds that phone. A macro run takes the same per-phone lock as one started from a
//! browser.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{find_tab, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::flow::ports::DeviceAction;
use crate::flow::schema::{key_code, Point, KEYS, MIN_LONG_PRESS_MS};
use crate::macro_automation::{check_start, run_devices, run_tools};
use crate::macro_runner::{RunDevice, Size, StartOptions};
use adboard_protocol::Device;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::json;

/// Longest touch this server sends.
const MAX_TOUCH_MS: u64 = 10_000;
const TAP_MS: u64 = 60;
/// The limit of one scrcpy text injection.
const MAX_TEXT_BYTES: usize = 300;

/// The size `screenshot` or `read_screen` reported, so touches land right on a turned phone without a live stream.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TapArgs {
    pub device_id: String,
    /// Across the screen, 0 to 1. Outside values are clamped.
    pub x: f64,
    /// Down the screen, 0 to 1.
    pub y: f64,
    pub screen: Option<Screen>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LongPressArgs {
    pub device_id: String,
    pub x: f64,
    pub y: f64,
    /// 500 to 10000; 700 when left out.
    pub duration_ms: Option<u64>,
    pub screen: Option<Screen>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SwipeArgs {
    pub device_id: String,
    pub from_x: f64,
    pub from_y: f64,
    pub to_x: f64,
    pub to_y: f64,
    /// 50 to 10000; 300 when left out.
    pub duration_ms: Option<u64>,
    pub screen: Option<Screen>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextArgs {
    pub device_id: String,
    /// Typed into the focused field; at most 300 bytes.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyArgs {
    pub device_id: String,
    /// A key name such as HOME, BACK, ENTER or VOLUME_UP.
    pub key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppArgs {
    pub device_id: String,
    /// Android package name, such as com.android.settings.
    pub package_name: String,
    /// A particular screen of the app.
    #[serde(default)]
    pub activity: String,
    /// Stop the app first.
    #[serde(default)]
    pub restart: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartArgs {
    pub device_id: String,
    /// A macro's id, from list_macros.
    pub macro_id: String,
    /// true (the default): read and match the screen, send nothing. false runs it for real.
    pub dry_run: Option<bool>,
    /// Flow macros: start at this step.
    pub from_step_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopArgs {
    pub device_id: String,
}

/// Which run: one phone's, or every run of one macro.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PauseArgs {
    /// The phone whose run it is. Give this or tabId.
    pub device_id: Option<String>,
    /// A macro's id: every phone playing it. Needs a Global Admin.
    pub tab_id: Option<String>,
}

fn caller(context: &RequestContext<RoleServer>) -> Result<Caller, ToolError> {
    super::caller_of(context).map_err(|_| ToolError::forbidden("Not signed in."))
}

fn point(x: f64, y: f64) -> Result<Point, ToolError> {
    if !x.is_finite() || !y.is_finite() {
        return Err(ToolError::invalid("positions are numbers from 0 to 1"));
    }
    Ok(Point {
        x: x.clamp(0.0, 1.0),
        y: y.clamp(0.0, 1.0),
    })
}

fn run_device(device: &Device) -> RunDevice {
    RunDevice {
        id: device.id.clone(),
        name: device.name.clone(),
        online: true,
        resolution: Size {
            width: f64::from(device.resolution.width),
            height: f64::from(device.resolution.height),
        },
    }
}

pub(super) fn busy(device: &Device) -> ToolError {
    ToolError::new(
        Code::DeviceBusy,
        format!(
            "A macro is running on {}. Stop it first (stop_run).",
            device.name
        ),
    )
}

/// Send one action to one phone.
async fn act(
    cx: &Context,
    caller: &Caller,
    device_id: &str,
    tool: &str,
    screen: Option<Screen>,
    action: DeviceAction,
) -> ToolResult {
    let device = cx
        .online_phone(caller, device_id, Level::Control, &format!("mcp {tool}"))
        .await?;
    if matches!(&action, DeviceAction::OpenApp { restart: true, .. }) {
        cx.may_stop_apps(caller, &device, &format!("mcp {tool}"))
            .await?;
    }
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    cx.throttle(caller, &format!("mcp-input:{}", device.id), 50)?;
    let simulated = cx.state.inner.adb_path.is_none();
    let sink = (crate::flow::adapters::phone_ports(cx.state.clone()))(run_device(&device)).sink;
    let guard = cx.input_control(&device.id);
    let name = action.name();
    let screen = screen.map_or((0, 0), |s| (s.width, s.height));
    // While this account follows with this phone as the leader: its screen before the input.
    let mirror = match super::follow::step_of(&action) {
        Some(step) => super::follow::watch(cx, caller, &device, step).await,
        None => None,
    };
    let sent = sink.perform(action, screen, &guard.control).await;
    if guard.control.stopped() {
        return Err(ToolError::new(Code::Cancelled, "Stopped."));
    }
    sent.map_err(|message| {
        ToolError::new(
            Code::Unavailable,
            format!("The phone did not take it: {}", short(&message)),
        )
    })?;
    let mut value = json!({ "ok": true, "deviceId": device.id, "action": name });
    if let Some(step) = mirror.and_then(super::follow::Mirror::commit) {
        value["mirroredStep"] = json!(step);
    }
    if simulated {
        value["simulated"] = json!(true);
    }
    Ok(CallToolResult::structured(value))
}

async fn start(cx: &Context, caller: &Caller, args: StartArgs) -> ToolResult {
    let dry_run = args.dry_run.unwrap_or(true);
    let device = cx
        .online_phone(caller, &args.device_id, Level::Control, "mcp start_macro")
        .await?;
    if !dry_run && !caller.settings.control {
        return Err(ToolError::forbidden(
            "A live run needs control over MCP, allowed in ADBoard's settings (MCP server). A dry run does not.",
        ));
    }
    let (_, tab) = find_tab(cx, caller, &args.macro_id).await?;
    let stops_an_app = tab
        .steps
        .iter()
        .any(|step| step.app.as_ref().is_some_and(|app| app.restart))
        || tab.flow.as_ref().is_some_and(crate::api::stops_an_app);
    if stops_an_app {
        cx.may_stop_apps(caller, &device, "mcp start_macro").await?;
    }
    let how = StartOptions {
        only_step_id: None,
        from_step_id: args.from_step_id,
        dry_run,
    };
    check_start(&tab, &how)
        .map_err(|message| ToolError::new(Code::ValidationFailed, short(&message)))?;
    if cx.runs.device_busy(&device.id) {
        return Err(busy(&device));
    }
    cx.throttle(caller, "mcp-start", 10)?;
    let run_device = run_devices(&cx.state, std::slice::from_ref(&device.id))
        .await
        .into_iter()
        .next()
        .ok_or_else(|| ToolError::not_found("No such phone."))?;
    cx.runs
        .start_device(tab, run_device, how, run_tools(&cx.state))
        .map_err(|message| {
            let code = if cx.runs.device_busy(&device.id) {
                Code::DeviceBusy
            } else {
                Code::ValidationFailed
            };
            ToolError::new(code, short(&message))
        })?;
    let run = cx
        .runs
        .view()
        .runs
        .into_iter()
        .find(|r| r.device_id == device.id);
    Ok(CallToolResult::structured(
        json!({ "dryRun": dry_run, "run": run }),
    ))
}

/// Hold or continue a run, with the same reach as the web routes: a phone's run with Control on the phone, a macro's
/// runs as a Global Admin.
async fn hold(cx: &Context, caller: &Caller, args: PauseArgs, pause: bool) -> ToolResult {
    let tool = if pause { "pause_run" } else { "resume_run" };
    let done = if pause { "paused" } else { "resumed" };
    let mut value = json!({});
    match (args.device_id, args.tab_id) {
        (Some(device_id), None) => {
            let device = cx.phone(caller, &device_id, Level::Control, &format!("mcp {tool}")).await?;
            value[done] = json!(if pause { cx.runs.pause_device(&device.id) } else { cx.runs.resume_device(&device.id) });
            value["deviceId"] = json!(device.id);
        }
        (None, Some(tab_id)) => {
            cx.admin(caller, &format!("mcp {tool}"))?;
            value[done] = json!(if pause { cx.runs.pause(&tab_id) } else { cx.runs.resume(&tab_id) });
            value["tabId"] = json!(tab_id);
        }
        _ => return Err(ToolError::invalid("give deviceId or tabId, one of the two")),
    }
    Ok(CallToolResult::structured(value))
}

#[tool_router(router = control_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Tap a point on the screen.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn tap(
        &self,
        Parameters(args): Parameters<TapArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let action = DeviceAction::Press {
                    point: point(args.x, args.y)?,
                    duration_ms: TAP_MS,
                };
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "tap",
                    args.screen,
                    action,
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Press and hold a point.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn long_press(
        &self,
        Parameters(args): Parameters<LongPressArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let duration_ms = args
                    .duration_ms
                    .unwrap_or(700)
                    .clamp(MIN_LONG_PRESS_MS, MAX_TOUCH_MS);
                let action = DeviceAction::Press {
                    point: point(args.x, args.y)?,
                    duration_ms,
                };
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "long_press",
                    args.screen,
                    action,
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Swipe from one point to another.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn swipe(
        &self,
        Parameters(args): Parameters<SwipeArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let duration_ms = args.duration_ms.unwrap_or(300).clamp(50, MAX_TOUCH_MS);
                let action = DeviceAction::Swipe {
                    from: point(args.from_x, args.from_y)?,
                    to: point(args.to_x, args.to_y)?,
                    duration_ms,
                };
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "swipe",
                    args.screen,
                    action,
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Type text into the focused field.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn type_text(
        &self,
        Parameters(args): Parameters<TextArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                if args.text.is_empty() || args.text.len() > MAX_TEXT_BYTES {
                    return Err(ToolError::invalid("text must be 1 to 300 bytes"));
                }
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "type_text",
                    None,
                    DeviceAction::Text(args.text),
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Press a key, such as HOME, BACK or ENTER.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn press_key(
        &self,
        Parameters(args): Parameters<KeyArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let name = args.key.trim().to_ascii_uppercase();
                let code = key_code(&name).ok_or_else(|| {
                    let names: Vec<&str> = KEYS.iter().map(|(name, _)| *name).collect();
                    ToolError::invalid(format!("key is one of {}", names.join(", ")))
                })?;
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "press_key",
                    None,
                    DeviceAction::Key { name, code },
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Open an app by its package name.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn open_app(
        &self,
        Parameters(args): Parameters<AppArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                if !crate::device_ops::valid_package(&args.package_name) {
                    return Err(ToolError::invalid("that is not a package name"));
                }
                let action = DeviceAction::OpenApp {
                    package_name: args.package_name,
                    activity: args.activity,
                    restart: args.restart,
                };
                act(
                    &self.cx,
                    &caller(&context)?,
                    &args.device_id,
                    "open_app",
                    None,
                    action,
                )
                .await
            }
            .await,
        )
    }

    #[tool(
        description = "Run a saved macro on a phone. A dry run unless dryRun is false. Follow it with get_runs.",
        annotations(destructive_hint = true, open_world_hint = false)
    )]
    async fn start_macro(
        &self,
        Parameters(args): Parameters<StartArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(async { start(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Emergency stop: end the macro run on a phone and lift any touch this server is sending.",
        annotations(
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn stop_run(
        &self,
        Parameters(args): Parameters<StopArgs>,
        context: RequestContext<RoleServer>,
    ) -> CallToolResult {
        reply(
            async {
                let caller = caller(&context)?;
                // An offline phone's run can still be stopped.
                let device = self
                    .cx
                    .phone(&caller, &args.device_id, Level::Control, "mcp stop_run")
                    .await?;
                let run = self.cx.runs.stop_device(&device.id);
                let input = self.cx.stop_input(&device.id);
                Ok(CallToolResult::structured(
                    json!({ "stopped": run || input, "deviceId": device.id }),
                ))
            }
            .await,
        )
    }

    #[tool(description = "Hold a macro run before its next step, on one phone (deviceId) or everywhere a macro plays (tabId).")]
    async fn pause_run(&self, Parameters(args): Parameters<PauseArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { hold(&self.cx, &caller(&context)?, args, true).await }.await)
    }

    #[tool(description = "Continue a paused macro run.")]
    async fn resume_run(&self, Parameters(args): Parameters<PauseArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { hold(&self.cx, &caller(&context)?, args, false).await }.await)
    }
}
