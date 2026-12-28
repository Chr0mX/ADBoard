//! Apps on an Android phone: what is installed, how one is set up, and changing that. Every call goes through the same
//! command path as the web pages, so a phone on another computer and the mock fleet work alike. Reading needs View on
//! the phone; changing needs Full Admin on the whole phone (not only on a virtual display of it) and control over MCP.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{caller, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::app_controls::{valid_op, valid_permission, ListedPackage, BUCKETS, OP_MODES};
use crate::device_ops::valid_package;
use adboard_protocol::{Device, DeviceCommandRequest, Platform};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

/// The most `run_shell` answers with.
const MAX_SHELL_OUTPUT: usize = 64 * 1024;
const DEFAULT_PACKAGES: usize = 100;
const MAX_PACKAGES: usize = 500;
const STATES: [&str; 5] = ["suspend", "unsuspend", "disable", "enable", "restore"];

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListPackagesArgs {
    pub device_id: String,
    /// all (default), user (installed by someone) or system.
    pub scope: Option<String>,
    /// Only enabled (true) or only disabled (false) apps.
    pub enabled: Option<bool>,
    /// Only package names containing this, ignoring case.
    pub query: Option<String>,
    /// 1 to 500; 100 when left out.
    pub limit: Option<usize>,
    /// How many to skip, for the next page.
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageArgs {
    pub device_id: String,
    /// The Android package name, such as com.android.chrome.
    pub package_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UninstallArgs {
    pub device_id: String,
    pub package_name: String,
    /// Keep the app's data and cache for a later reinstall.
    #[serde(default)]
    pub keep_data: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionChange {
    /// Such as android.permission.CAMERA.
    pub name: String,
    /// true grants it, false takes it back.
    pub grant: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppOpChange {
    /// Such as CAMERA or RUN_ANY_IN_BACKGROUND.
    pub name: String,
    /// allow, ignore, deny, default or foreground.
    pub mode: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetControlsArgs {
    pub device_id: String,
    pub package_name: String,
    /// Give exactly one of the changes below.
    pub permission: Option<PermissionChange>,
    pub app_op: Option<AppOpChange>,
    /// active, working_set, frequent, rare or restricted.
    pub standby_bucket: Option<String>,
    /// Exempt from battery optimisation.
    pub battery_exempt: Option<bool>,
    /// Cut this app off the network (Android 13 and newer).
    pub network_blocked: Option<bool>,
    /// suspend, unsuspend, disable, enable or restore (put back a system app removed for this user).
    pub state: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShellArgs {
    pub device_id: String,
    /// One line for the phone's shell, at most 2000 bytes, as typed after `adb shell`.
    pub command: String,
}

/// `output` cut to what an answer carries, and whether anything was left out.
fn capped(mut output: String) -> (String, bool) {
    let mut end = MAX_SHELL_OUTPUT.min(output.len());
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    let cut = end < output.len();
    output.truncate(end);
    (output, cut)
}

/// One line in the phone's shell, through the same command path as the web pages. The line and what it prints go to the
/// caller only: not to a log or the event history.
async fn shell(cx: &Context, caller: &Caller, args: ShellArgs) -> ToolResult {
    // `Level::Admin` checks the whole phone.
    let device = cx.online_phone(caller, &args.device_id, Level::Admin, "mcp run_shell").await?;
    android_only(&device)?;
    let line = crate::device_ops::shell_line(&args.command).map_err(|_| ToolError::invalid("command is one line of at most 2000 bytes"))?;
    if phone_busy(cx, &device).await {
        return Err(super::control::busy(&device));
    }
    cx.throttle(caller, &format!("mcp-shell:{}", device.id), 20)?;
    let request = DeviceCommandRequest { target_ids: vec![device.id.clone()], op: "shell".into(), arg: Some(line.to_string()), arg2: None };
    let response = cx.state.handle_command(request).await.map_err(|message| ToolError::new(Code::Unavailable, short(&message)))?;
    let result = response.results.into_iter().find(|r| r.device_id == device.id).ok_or_else(|| ToolError::new(Code::Unavailable, "The phone did not answer."))?;
    if !result.ok {
        let (output, truncated) = capped(result.error.unwrap_or_default());
        let failed = ToolError::new(Code::Unavailable, "The command failed or did not finish in time.");
        return Err(failed.with("output", json!(if truncated { format!("{output}\n[cut]") } else { output })));
    }
    let (output, truncated) = capped(result.output.unwrap_or_default());
    Ok(CallToolResult::structured(json!({ "ok": true, "deviceId": device.id, "output": output, "truncated": truncated })))
}

fn package(name: &str) -> Result<String, ToolError> {
    let name = name.trim();
    valid_package(name).then(|| name.to_string()).ok_or_else(|| ToolError::invalid("that is not a package name"))
}

pub(super) fn android_only(device: &Device) -> Result<(), ToolError> {
    if device.platform == Platform::Ios {
        return Err(ToolError::new(Code::Unavailable, "Apps can only be managed on an Android phone."));
    }
    Ok(())
}

/// A connected Android phone whose apps this caller may read. The apps are the phone's, so naming a virtual display
/// needs the same level on the phone behind it (as the web pages ask).
async fn readable_phone(cx: &Context, caller: &Caller, device_id: &str, tool: &str) -> Result<Device, ToolError> {
    let action = format!("mcp {tool}");
    let device = cx.online_phone(caller, device_id, Level::View, &action).await?;
    caller
        .ctx(&cx.auth)
        .whole_phones(&cx.state, std::slice::from_ref(&device.id), Level::View, &action)
        .await
        .map_err(|_| ToolError::forbidden("Apps belong to the whole phone, and this account only has access to the phone's virtual display."))?;
    android_only(&device)?;
    Ok(device)
}

/// Run one device command and give what the phone answered.
pub(super) async fn command(cx: &Context, device: &Device, op: &str, arg: Option<String>, arg2: Option<String>, record: bool) -> Result<String, ToolError> {
    let recorded = arg.clone();
    let request = DeviceCommandRequest { target_ids: vec![device.id.clone()], op: op.into(), arg, arg2 };
    let failed = |message: &str| ToolError::new(Code::Unavailable, format!("The phone did not do it: {}", short(message.trim())));
    let response = cx.state.handle_command(request).await.map_err(|message| failed(&message))?;
    if record {
        crate::events::record_command(op, recorded.as_deref(), &response.results);
    }
    let result = response.results.into_iter().find(|r| r.device_id == device.id).ok_or_else(|| failed("no answer"))?;
    if !result.ok {
        return Err(failed(result.error.as_deref().unwrap_or("it refused")));
    }
    Ok(result.output.unwrap_or_default())
}

/// Is a macro running on the phone, or on a display of it?
pub(super) async fn phone_busy(cx: &Context, device: &Device) -> bool {
    let phone = crate::virtual_display::phone_serial(&device.serial).to_string();
    let devices = cx.state.list_devices().await;
    devices.iter().filter(|d| crate::virtual_display::phone_serial(&d.serial) == phone).any(|d| cx.runs.device_busy(&d.id))
}

/// One change to an app: Full Admin on the whole phone, and no macro in the middle of using it.
async fn change(cx: &Context, caller: &Caller, device_id: &str, tool: &str, package_name: &str, op: &str, arg2: Option<String>) -> Result<(Device, String, String), ToolError> {
    // `Level::Admin` checks the whole phone.
    let device = cx.online_phone(caller, device_id, Level::Admin, &format!("mcp {tool}")).await?;
    android_only(&device)?;
    let package = package(package_name)?;
    if phone_busy(cx, &device).await {
        return Err(super::control::busy(&device));
    }
    cx.throttle(caller, &format!("mcp-app:{}", device.id), 20)?;
    let said = command(cx, &device, op, Some(package.clone()), arg2, true).await?;
    // `pm` reports some failures in words with a successful exit.
    if said.trim_start().starts_with("Failed") || said.contains("Failure [") {
        return Err(ToolError::new(Code::Unavailable, format!("The phone did not do it: {}", short(said.trim()))));
    }
    Ok((device, package, said))
}

fn changed(cx: &Context, device: &Device, package: &str, said: &str) -> Value {
    let mut value = json!({ "ok": true, "deviceId": device.id, "packageName": package, "result": short(said.trim()) });
    if cx.state.inner.adb_path.is_none() {
        value["simulated"] = json!(true);
    }
    value
}

async fn list_packages_of(cx: &Context, caller: &Caller, args: ListPackagesArgs) -> ToolResult {
    let device = readable_phone(cx, caller, &args.device_id, "list_packages").await?;
    let system = match args.scope.as_deref().unwrap_or("all") {
        "all" => None,
        "user" => Some(false),
        "system" => Some(true),
        _ => return Err(ToolError::invalid("scope is all, user or system")),
    };
    let limit = args.limit.unwrap_or(DEFAULT_PACKAGES);
    if limit == 0 || limit > MAX_PACKAGES {
        return Err(ToolError::invalid("limit is 1 to 500"));
    }
    let query = args.query.unwrap_or_default().trim().to_lowercase();
    cx.throttle(caller, &format!("mcp-packages:{}", device.id), 12)?;
    let said = command(cx, &device, "packageList", None, None, false).await?;
    let all: Vec<ListedPackage> = serde_json::from_str(&said)
        .map_err(|_| ToolError::new(Code::Unavailable, "The computer with this phone runs an older ADBoard: update it first."))?;
    let matching: Vec<&ListedPackage> = all
        .iter()
        .filter(|app| system.is_none_or(|system| app.system == system))
        .filter(|app| args.enabled.is_none_or(|enabled| app.enabled == enabled))
        .filter(|app| query.is_empty() || app.package.to_lowercase().contains(&query))
        .collect();
    let page: Vec<&&ListedPackage> = matching.iter().skip(args.offset).take(limit).collect();
    let next = args.offset.saturating_add(page.len());
    let mut value = json!({ "deviceId": device.id, "total": matching.len(), "offset": args.offset, "returned": page.len(), "packages": page });
    if next < matching.len() {
        value["nextOffset"] = json!(next);
    }
    Ok(CallToolResult::structured(value))
}

async fn controls_of(cx: &Context, caller: &Caller, args: PackageArgs) -> ToolResult {
    let device = readable_phone(cx, caller, &args.device_id, "get_app_controls").await?;
    let package = package(&args.package_name)?;
    cx.throttle(caller, &format!("mcp-packages:{}", device.id), 12)?;
    let said = command(cx, &device, "appDetail", Some(package), None, false).await?;
    let mut value: Value = serde_json::from_str(&said).map_err(|_| ToolError::internal())?;
    value["deviceId"] = json!(device.id);
    Ok(CallToolResult::structured(value))
}

/// The command for the one change asked for.
fn operation(args: &SetControlsArgs) -> Result<(&'static str, String), ToolError> {
    let asked = [
        args.permission.is_some(),
        args.app_op.is_some(),
        args.standby_bucket.is_some(),
        args.battery_exempt.is_some(),
        args.network_blocked.is_some(),
        args.state.is_some(),
    ];
    if asked.iter().filter(|a| **a).count() != 1 {
        return Err(ToolError::invalid("give exactly one of permission, appOp, standbyBucket, batteryExempt, networkBlocked or state"));
    }
    let on_off = |on: bool| if on { "on" } else { "off" }.to_string();
    if let Some(permission) = &args.permission {
        if !valid_permission(&permission.name) {
            return Err(ToolError::invalid("that is not a permission name"));
        }
        return Ok(("permission", format!("{}:{}", if permission.grant { "grant" } else { "revoke" }, permission.name)));
    }
    if let Some(op) = &args.app_op {
        if !valid_op(&op.name) || !OP_MODES.contains(&op.mode.as_str()) {
            return Err(ToolError::invalid("appOp.name is like CAMERA, and mode allow, ignore, deny, default or foreground"));
        }
        return Ok(("appop", format!("{}={}", op.name, op.mode)));
    }
    if let Some(bucket) = &args.standby_bucket {
        if !BUCKETS.contains(&bucket.as_str()) {
            return Err(ToolError::invalid("standbyBucket is active, working_set, frequent, rare or restricted"));
        }
        return Ok(("standby", bucket.clone()));
    }
    if let Some(on) = args.battery_exempt {
        return Ok(("batteryExempt", on_off(on)));
    }
    if let Some(on) = args.network_blocked {
        return Ok(("netBlock", on_off(on)));
    }
    let state = args.state.as_deref().unwrap_or_default();
    if !STATES.contains(&state) {
        return Err(ToolError::invalid("state is suspend, unsuspend, disable, enable or restore (uninstall_apk removes)"));
    }
    Ok(("appState", state.to_string()))
}

#[tool_router(router = app_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Run one line in an Android phone's shell (as `adb shell` does) and get what it prints, at most 64 KiB. A command that exits with an error answers `unavailable` with the output. It can change or destroy anything the shell user can. Needs Full Admin on the whole phone and control over MCP."
    )]
    async fn run_shell(&self, Parameters(args): Parameters<ShellArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { shell(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "The apps installed on an Android phone for its main user: package, version name and code, whether enabled, whether a system app. Page with limit and offset."
    )]
    async fn list_packages(&self, Parameters(args): Parameters<ListPackagesArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { list_packages_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "How one app is set up: version, permissions, app ops (RUN_ANY_IN_BACKGROUND and the like), standby bucket, battery optimisation and network access."
    )]
    async fn get_app_controls(&self, Parameters(args): Parameters<PackageArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { controls_of(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Stop an app now."
    )]
    async fn force_stop_app(&self, Parameters(args): Parameters<PackageArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                let (device, package, said) = change(&self.cx, &caller(&context)?, &args.device_id, "force_stop_app", &args.package_name, "forceStop", None).await?;
                Ok(CallToolResult::structured(changed(&self.cx, &device, &package, &said)))
            }
            .await,
        )
    }

    #[tool(
        description = "Delete all of an app's data on the phone (accounts, settings, files of its own). This cannot be undone."
    )]
    async fn clear_app_data(&self, Parameters(args): Parameters<PackageArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                let (device, package, said) = change(&self.cx, &caller(&context)?, &args.device_id, "clear_app_data", &args.package_name, "clearData", None).await?;
                Ok(CallToolResult::structured(changed(&self.cx, &device, &package, &said)))
            }
            .await,
        )
    }

    #[tool(
        description = "Uninstall an app for the phone's main user. Its data goes too unless keepData is true."
    )]
    async fn uninstall_apk(&self, Parameters(args): Parameters<UninstallArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                // `pm uninstall -k` is the command path's "uninstall for this user, keep data".
                let (op, arg2) = if args.keep_data { ("appState", Some("uninstallUser".to_string())) } else { ("uninstall", None) };
                let (device, package, said) = change(&self.cx, &caller(&context)?, &args.device_id, "uninstall_apk", &args.package_name, op, arg2).await?;
                let mut value = changed(&self.cx, &device, &package, &said);
                value["keptData"] = json!(args.keep_data);
                Ok(CallToolResult::structured(value))
            }
            .await,
        )
    }

    #[tool(
        description = "Change one thing about an app: a permission, an app op, its standby bucket, battery optimisation, network access, or its state (suspend, disable, enable, ...)."
    )]
    async fn set_app_controls(&self, Parameters(args): Parameters<SetControlsArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                let caller = caller(&context)?;
                // The phone first: an account that may not change it learns nothing from the arguments' checks.
                self.cx.phone(&caller, &args.device_id, Level::Admin, "mcp set_app_controls").await?;
                let (op, arg2) = operation(&args)?;
                let (device, package, said) = change(&self.cx, &caller, &args.device_id, "set_app_controls", &args.package_name, op, Some(arg2)).await?;
                Ok(CallToolResult::structured(changed(&self.cx, &device, &package, &said)))
            }
            .await,
        )
    }
}
