//! The MCP server: ADBoard's phones, screen reading, macros and Files folder for MCP clients, at `/mcp` (Streamable
//! HTTP). See `docs/mcp.md`.
//!
//! It is off until switched on (Settings in the web UI, or `ADBOARD_MCP=1`), and reuses what the web UI uses: the same accounts and per-phone levels, the
//! same input and OCR code, the same one-run-per-phone lock. Requests are answered one by one, with no MCP
//! session, so a change to an account takes effect on the next call.

mod apps;
mod auth;
mod authoring;
mod catalog;
mod control;
mod diagnostics;
mod errors;
mod files;
mod fleet;
mod follow;
mod library;
mod prompts;
mod read;
mod recording;
mod resources;
mod screen;
mod settings;
mod subscribe;
mod tasks;
#[cfg(test)]
mod tests;
mod touch;
mod wallpaper;

pub use auth::{principal_for, Caller};
pub use errors::{Code, ToolError};
pub use settings::{resolve, Account, Effective, Env, McpConfig, Saved, VAR_TOKEN};

use crate::access::Level;
use crate::auth_log;
use crate::device_manager::AppState;
use crate::events::EventLog;
use crate::macro_runner::{MacroRuns, RunControl};
use crate::shared_store::SharedStore;
use crate::web_auth::WebAuth;
use adboard_protocol::{Device, DeviceStatus, FlowEvent, ServerEvent};
use axum::middleware;
use axum::Router;
use futures_util::FutureExt;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{
    CancelTaskParams, CreateTaskResult, GetPromptRequestParams, GetPromptResponse, GetTaskParams, GetTaskResult, ListPromptsResult, ListResourceTemplatesResult, SubscriptionFilter, Task,
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ListResourcesResult,
    ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer, SubscriptionContext};
use rmcp::task_manager::{TaskContext, TaskExit, TaskOptions};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, ServerHandler};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tower::Layer;

/// The largest request body. Files are never sent through MCP, only their names.
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Flow events kept per phone for `get_runs`.
const EVENTS_KEPT: usize = 50;

/// Cancelled when the agent stops.
fn stopping() -> &'static CancellationToken {
    static TOKEN: OnceLock<CancellationToken> = OnceLock::new();
    TOKEN.get_or_init(CancellationToken::new)
}

/// End calls in progress and the event listener. Called once as the agent stops.
pub fn shutdown() {
    stopping().cancel();
}

/// What the tools work with. The agent's own store, run registry and Files folder unless a test gives others.
#[derive(Clone)]
pub struct Context {
    pub state: AppState,
    pub auth: Arc<WebAuth>,
    store: Option<&'static SharedStore>,
    pub runs: &'static MacroRuns,
    files_root: Option<PathBuf>,
    event_log: Option<&'static EventLog>,
    events: Arc<Mutex<HashMap<String, VecDeque<FlowEvent>>>>,
    /// Input this server is sending right now, so `stop_run` can lift those fingers too.
    inflight: Arc<Mutex<HashMap<String, Vec<Arc<RunControl>>>>>,
    /// Turns for the tools that wait on a screen.
    waits: Arc<tokio::sync::Semaphore>,
    /// Screen recordings started through this server.
    recordings: Arc<recording::Handles>,
    /// Open `subscriptions/listen` streams.
    streams: Arc<subscribe::Streams>,
    /// Tasks made for calls that take long.
    tasks: Arc<tasks::Tasks>,
}

impl Context {
    pub fn new(state: AppState, auth: Arc<WebAuth>) -> Self {
        Self {
            state,
            auth,
            store: None,
            runs: crate::macro_runner::runs(),
            files_root: None,
            event_log: None,
            events: Arc::default(),
            inflight: Arc::default(),
            waits: Arc::new(tokio::sync::Semaphore::new(screen::MAX_WAITS)),
            recordings: Arc::default(),
            streams: Arc::default(),
            tasks: Arc::default(),
        }
    }

    /// Its own macro store, run registry, Files folder and event history.
    #[cfg(test)]
    fn apart(
        mut self,
        store: &'static SharedStore,
        runs: &'static MacroRuns,
        files_root: PathBuf,
        event_log: &'static EventLog,
    ) -> Self {
        (self.store, self.runs, self.files_root, self.event_log) = (Some(store), runs, Some(files_root), Some(event_log));
        self
    }

    pub fn event_log(&self) -> &'static EventLog {
        self.event_log.unwrap_or_else(crate::events::log)
    }

    pub fn store(&self) -> &'static SharedStore {
        self.store.unwrap_or_else(crate::shared_store::store)
    }

    pub fn files_root(&self) -> PathBuf {
        self.files_root
            .clone()
            .unwrap_or_else(crate::device_ops::files_root)
    }

    /// Keep each phone's recent flow events: the run list only holds the latest one.
    fn collect_events(&self) {
        let mut feed = self.state.subscribe();
        let events = Arc::clone(&self.events);
        tokio::spawn(async move {
            loop {
                let event = tokio::select! {
                    _ = stopping().cancelled() => return,
                    event = feed.recv() => event,
                };
                match event {
                    Ok(ServerEvent::MacroFlow { event }) => {
                        let mut kept = events.lock().unwrap_or_else(|e| e.into_inner());
                        let queue = kept.entry(event.device_id.clone()).or_default();
                        if queue.len() == EVENTS_KEPT {
                            queue.pop_front();
                        }
                        queue.push_back(event);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    _ => {}
                }
            }
        });
    }

    pub fn recent_events(&self, device_id: &str) -> Vec<FlowEvent> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// The phone called `key`, if this caller has at least `need` on it. A phone they may not see answers like one
    /// that does not exist, with the same check and audit line the REST API uses.
    pub async fn phone(
        &self,
        caller: &Caller,
        key: &str,
        need: Level,
        action: &str,
    ) -> Result<Device, ToolError> {
        let ctx = caller.ctx(&self.auth);
        // As the web routes: what takes Full Admin (the log, files, installs) reaches the whole phone, so naming one of
        // its virtual displays needs that level on the phone too.
        let checked = if need == Level::Admin {
            ctx.whole_phones(&self.state, &[key.to_string()], need, action).await
        } else {
            ctx.phone(&self.state, key, need, action).await
        };
        if let Err(response) = checked {
            return Err(if response.status() == axum::http::StatusCode::NOT_FOUND {
                ToolError::not_found("No such phone.")
            } else {
                ToolError::forbidden(
                    "This account does not have enough access to this phone for this.",
                )
            });
        }
        let devices = self.state.list_devices().await;
        let id = self
            .state
            .phone_id(key)
            .await
            .unwrap_or_else(|| key.to_string());
        devices
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| ToolError::not_found("No such phone."))
    }

    /// The same, for a phone that must be connected now.
    pub async fn online_phone(
        &self,
        caller: &Caller,
        key: &str,
        need: Level,
        action: &str,
    ) -> Result<Device, ToolError> {
        let device = self.phone(caller, key, need, action).await?;
        if device.status != DeviceStatus::Online {
            return Err(ToolError::new(
                Code::DeviceOffline,
                format!("{} is offline", device.name),
            ));
        }
        Ok(device)
    }

    /// Force-stopping an app closes it on every screen of the phone, so for a virtual display this needs control of the
    /// phone behind it too (the REST API's rule).
    pub async fn may_stop_apps(
        &self,
        caller: &Caller,
        device: &Device,
        action: &str,
    ) -> Result<(), ToolError> {
        caller
            .ctx(&self.auth)
            .whole_phones(
                &self.state,
                std::slice::from_ref(&device.id),
                Level::Control,
                action,
            )
            .await
            .map_err(|_| {
                ToolError::forbidden(
                    "Restarting an app closes it on the whole phone, and this account only has access to the phone's virtual display.",
                )
            })
    }

    /// Server-wide things (files, other people's macro history): a Global Admin, as in the REST API.
    pub fn admin(&self, caller: &Caller, action: &str) -> Result<(), ToolError> {
        caller
            .ctx(&self.auth)
            .require_admin(action)
            .map_err(|_| ToolError::forbidden("This needs a Global Admin."))
    }

    /// A turn from the REST API's limit for work that is costly for the phone or this computer.
    pub fn throttle(&self, caller: &Caller, what: &str, times: u32) -> Result<(), ToolError> {
        let key = format!("{what}:{}", caller.principal.name());
        match self
            .auth
            .limiter
            .burst(&key, times, Duration::from_secs(10))
            .retry_after_secs()
        {
            Some(wait) => Err(ToolError::new(
                Code::RateLimited,
                format!("Too many of these. Try again in {wait} s."),
            )),
            None => Ok(()),
        }
    }

    /// A stop switch for input about to be sent to `device_id`; dropping the guard forgets it.
    pub fn input_control(&self, device_id: &str) -> InputGuard {
        let control = Arc::new(RunControl::default());
        self.inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(device_id.to_string())
            .or_default()
            .push(Arc::clone(&control));
        InputGuard {
            inflight: Arc::clone(&self.inflight),
            device_id: device_id.to_string(),
            control,
        }
    }

    /// Stop input this server is sending to `device_id`. Says whether there was any.
    pub fn stop_input(&self, device_id: &str) -> bool {
        let inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        let Some(controls) = inflight.get(device_id) else {
            return false;
        };
        controls.iter().for_each(|c| c.stop());
        !controls.is_empty()
    }
}

pub struct InputGuard {
    inflight: Arc<Mutex<HashMap<String, Vec<Arc<RunControl>>>>>,
    device_id: String,
    pub control: Arc<RunControl>,
}

impl Drop for InputGuard {
    fn drop(&mut self) {
        // A dropped call (timeout, cancel) must not leave fingers down.
        self.control.stop();
        let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(controls) = inflight.get_mut(&self.device_id) {
            controls.retain(|c| !Arc::ptr_eq(c, &self.control));
            if controls.is_empty() {
                inflight.remove(&self.device_id);
            }
        }
    }
}

/// Tools that send something to a phone, or change a file, a macro or a session. They need `ADBOARD_MCP_CONTROL=1`; so
/// does a live `start_macro`, which checks for itself, and every `manage_macro_queue` action but `list`. `stop_run` does
/// not: stopping is always allowed.
const NEEDS_CONTROL: [&str; 31] = [
    "set_wallpaper",
    "run_shell",
    "force_stop_app",
    "clear_app_data",
    "uninstall_apk",
    "set_app_controls",
    "tap",
    "tap_text",
    "tap_element",
    "gesture",
    "long_press",
    "swipe",
    "type_text",
    "press_key",
    "open_app",
    "push_file",
    "pull_file",
    "install_apk",
    "save_macro",
    "delete_macro",
    "rollback_macro",
    "set_macro_assignment",
    "pause_run",
    "resume_run",
    "start_follow",
    "stop_follow",
    "resolve_follow_pause",
    "delete_file",
    "rename_file",
    "start_recording",
    "stop_recording",
];

/// `action` is `manage_macro_queue`'s.
fn needs_control(tool: &str, action: Option<&str>) -> bool {
    NEEDS_CONTROL.contains(&tool) || (tool == "manage_macro_queue" && !library::queue_only_looks(action))
}

fn time_limit(tool: &str) -> Duration {
    Duration::from_secs(match tool {
        "push_file" | "pull_file" | "install_apk" => 600,
        // Longer than the longest gesture.
        "gesture" => 150,
        // The longest wait, and the last look it began.
        "wait_for_text" | "wait_until_gone" | "wait_for_element" => screen::MAX_WAIT_SECS + 60,
        "tap_text" => touch::MAX_TAP_WAIT_SECS + 90,
        "read_screen" | "locate_text" | "list_packages" => 90,
        // Bringing a video off the phone takes a while.
        "stop_recording" => 300,
        "read_file" => 120,
        // Longer than the limit adb itself is given.
        "run_shell" => 130,
        // Two files to the phone, then the helper.
        "set_wallpaper" => 300,
        "start_recording" | "list_device_files" | "get_device_info" => 60,
        "screenshot" | "match_template" | "dump_ui_hierarchy" | "find_elements" | "tap_element" => 60,
        "get_app_controls" | "force_stop_app" | "clear_app_data" | "uninstall_apk" | "set_app_controls" => 60,
        _ => 30,
    })
}

#[derive(Clone)]
pub struct Server {
    pub cx: Context,
    tools: Arc<ToolRouter<Server>>,
}

impl Server {
    pub fn new(cx: Context) -> Self {
        let mut tools = Self::read_tools()
            + Self::screen_tools()
            + Self::diagnostic_tools()
            + Self::control_tools()
            + Self::touch_tools()
            + Self::app_tools()
            + Self::file_tools()
            + Self::authoring_tools()
            + Self::library_tools()
            + Self::follow_tools()
            + Self::recording_tools()
            + Self::fleet_tools()
            + Self::wallpaper_tools();
        catalog::apply(&mut tools);
        Self {
            cx,
            tools: Arc::new(tools),
        }
    }

    /// Run one tool with its time limit, catching a panic so it cannot take the request down with a stack trace.
    async fn run(
        &self,
        name: &str,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let cancelled = context.ct.clone();
        let call = AssertUnwindSafe(
            self.tools
                .call(ToolCallContext::new(self, request, context)),
        )
        .catch_unwind();
        let result = tokio::select! {
            done = tokio::time::timeout(time_limit(name), call) => match done {
                Err(_) => ToolError::new(Code::Timeout, format!("{name} took too long and was given up.")).into_result(),
                Ok(Err(_)) => {
                    tracing::error!(target: "mcp", tool = name, "a tool panicked");
                    ToolError::internal().into_result()
                }
                Ok(Ok(response)) => match response? {
                    // Arguments that do not fit the schema come back as a bare message: give it a code.
                    CallToolResponse::Complete(result) if result.is_error == Some(true) && result.structured_content.is_none() => {
                        let message = result.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default();
                        ToolError::invalid(errors::short(&message)).into_result()
                    }
                    CallToolResponse::Complete(result) => result,
                    _ => ToolError::internal().into_result(),
                },
            },
            _ = cancelled.cancelled() => ToolError::new(Code::Cancelled, "The call was cancelled.").into_result(),
            _ = stopping().cancelled() => ToolError::new(Code::Cancelled, "ADBoard is stopping.").into_result(),
        };
        Ok(result)
    }

    /// Answer a long call with a task: it runs on after the request has ended, until it is done or cancelled.
    async fn start_task(&self, caller: &Caller, call: &Call, request: CallToolRequestParams, mut context: RequestContext<RoleServer>) -> Result<Task, ToolError> {
        let owner = caller.ctx(&self.cx.auth).owner_key();
        self.cx.tasks.room(&owner)?;
        // Who may look at the task later: the phone the call names, checked now as the tool itself will.
        let need = tasks::needs(&call.name);
        let device = self.cx.phone(caller, &call.subject, need, &format!("mcp {}", call.name)).await?.id;
        // The request is over once the task is answered; its token must not end the work.
        context.ct = CancellationToken::new();
        let (server, caller, call) = (self.clone(), caller.clone(), call.clone());
        let options = TaskOptions::new().with_ttl_ms(tasks::TTL_MS).with_poll_interval_ms(1000);
        let task = self.cx.tasks.manager.spawn(options, move |task| Box::pin(server.work(task, caller, call, request, context)));
        self.cx.tasks.record(&task.task_id, owner, device, need);
        Ok(task)
    }

    /// The work of one task.
    async fn work(self, task: TaskContext, caller: Caller, call: Call, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResult, TaskExit> {
        let started = Instant::now();
        let finished = if call.name == "start_recording" {
            recording::as_task(&self.cx, &caller, &request, &task).await
        } else {
            tokio::select! {
                done = self.run(&call.name, request, context) => Some(done.map_err(TaskExit::Error)?),
                _ = task.cancelled() => None,
            }
        };
        let cancelled = finished.is_none();
        let result = finished.unwrap_or_else(|| ToolError::new(Code::Cancelled, "The task was cancelled.").into_result());
        self.audit(&caller, &call, &result, started.elapsed());
        if cancelled {
            return Err(TaskExit::Cancelled);
        }
        Ok(result)
    }

    /// Who, what, on which phone, how it ended. Never the arguments: typed text, contents and paths stay out of the
    /// log. The sign-in log also names the file a file tool was about, as it does for the web pages.
    fn audit(&self, caller: &Caller, call: &Call, result: &CallToolResult, took: Duration) {
        let tool = call.name.as_str();
        let outcome = result
            .structured_content
            .as_ref()
            .filter(|_| result.is_error == Some(true))
            .and_then(|v| v["error"]["code"].as_str())
            .unwrap_or("ok")
            .to_string();
        let mode = match call.dry_run {
            Some(true) => "dry run",
            Some(false) => "live",
            None => "",
        };
        tracing::info!(
            target: "mcp",
            principal = %caller.principal.name(),
            transport = "http",
            ip = %caller.client.ip_text(),
            tool,
            device = call.subject,
            mode,
            outcome,
            ms = took.as_millis() as u64,
            "MCP call"
        );
        // Reads go to the log above only; the sign-in log keeps what changed something, and files that left.
        if needs_control(tool, call.action.as_deref()) || matches!(tool, "start_macro" | "stop_run" | "read_file") {
            let detail = if mode.is_empty() {
                outcome
            } else {
                format!("{mode}: {outcome}")
            };
            let event = match tool {
                "push_file" | "pull_file" | "install_apk" | "read_file" | "delete_file" | "rename_file" | "set_wallpaper" => auth_log::FILE_ACTION,
                "save_macro" | "delete_macro" | "rollback_macro" | "set_macro_assignment" => auth_log::SETTINGS_CHANGED,
                "manage_macro_queue" if !matches!(call.action.as_deref(), Some("start" | "stop")) => auth_log::SETTINGS_CHANGED,
                _ => auth_log::DEVICE_ACTION,
            };
            caller
                .ctx(&self.cx.auth)
                .audit(event, &call.target, &format!("mcp {tool}"), &detail);
        }
    }
}

/// What of a call's arguments is logged.
#[derive(Clone)]
struct Call {
    name: String,
    /// The phone, or the macro it is about.
    subject: String,
    /// The same, or for a file tool the file: for the sign-in log only.
    target: String,
    /// `manage_macro_queue`'s action.
    action: Option<String>,
    dry_run: Option<bool>,
}

impl Call {
    fn of(request: &CallToolRequestParams) -> Self {
        let name = request.name.to_string();
        let argument = |key: &str| request.arguments.as_ref().and_then(|a| a.get(key)).and_then(|v| v.as_str()).map(errors::short);
        let subject = argument("deviceId")
            .or_else(|| argument("leaderId"))
            .or_else(|| argument("tabId"))
            .or_else(|| argument("macroId").filter(|_| matches!(name.as_str(), "save_macro" | "delete_macro" | "rollback_macro" | "manage_macro_queue")))
            .or_else(|| argument("recordingId"))
            .unwrap_or_default();
        let target = argument("path")
            .filter(|_| matches!(name.as_str(), "read_file" | "delete_file" | "rename_file"))
            .unwrap_or_else(|| subject.clone());
        let dry_run = (name == "start_macro").then(|| request.arguments.as_ref().and_then(|a| a.get("dryRun")).and_then(Value::as_bool).unwrap_or(true));
        let action = argument("action").filter(|_| name == "manage_macro_queue");
        Self { name, subject, target, action, dry_run }
    }
}

/// The caller the gate put on the request. A request without one never reaches a tool.
fn caller_of(context: &RequestContext<RoleServer>) -> Result<Caller, ErrorData> {
    context
        .extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Caller>())
        .cloned()
        .ok_or_else(|| ErrorData::invalid_request("Not signed in.", None))
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().enable_resources().enable_resources_subscribe().enable_prompts().enable_tasks().build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("adboard", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Android (and iPhone) phones connected to ADBoard. Call list_devices first and use a phone's id. \
                 Positions are 0 to 1 across the screen, as in screenshot and read_screen results. \
                 To find things use locate_text, find_elements (Android) or match_template; to wait use wait_for_text, \
                 wait_until_gone or wait_for_element; tap_text and tap_element find and touch in one call. \
                 For apps use list_packages and get_app_controls; force_stop_app, clear_app_data, uninstall_apk and \
                 set_app_controls change them. run_shell runs one line in the phone's shell. \
                 set_wallpaper sets an Android wallpaper from a picture in Files. \
                 start_macro is a dry run unless dryRun is false. stop_run stops at once. \
                 get_device_info, list_hosts and get_host_health describe phones and computers. \
                 When something went wrong, get_events, get_crashes and get_logcat say what; the prompts give ways \
                 to go about common jobs.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        caller_of(&context)?;
        Ok(ListToolsResult::with_all_items(self.tools.list_all()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.get(name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = caller_of(&context)?;
        let name = request.name.to_string();
        if !self.tools.has_route(&name) {
            return Err(ErrorData::invalid_params(
                format!("unknown tool: {}", errors::short(&name)),
                None,
            ));
        }
        let call = Call::of(&request);
        let started = Instant::now();
        let result = if needs_control(&call.name, call.action.as_deref()) && !caller.settings.control {
            ToolError::forbidden(
                "Control over MCP is off. Allow it in ADBoard's settings (MCP server).",
            )
            .into_result()
        } else if tasks::TASKABLE.contains(&call.name.as_str()) && context.client_capabilities().is_some_and(|c| c.supports_tasks()) {
            // The declaration only changes the form of the answer: every check is the tool's own.
            match self.start_task(&caller, &call, request, context).await {
                Ok(task) => return Ok(CallToolResponse::Task(CreateTaskResult::new(task))),
                Err(error) => error.into_result(),
            }
        } else {
            self.run(&call.name, request, context).await?
        };
        self.audit(&caller, &call, &result, started.elapsed());
        Ok(result.into())
    }

    async fn get_task(&self, request: GetTaskParams, context: RequestContext<RoleServer>) -> Result<GetTaskResult, ErrorData> {
        let caller = caller_of(&context)?;
        self.cx.tasks.check(&self.cx, &caller, &request.task_id).await?;
        self.cx.tasks.manager.get_task(&request.task_id).map(GetTaskResult::new)
    }

    async fn cancel_task(&self, request: CancelTaskParams, context: RequestContext<RoleServer>) -> Result<(), ErrorData> {
        let caller = caller_of(&context)?;
        self.cx.tasks.check(&self.cx, &caller, &request.task_id).await?;
        tracing::info!(target: "mcp", principal = %caller.principal.name(), ip = %caller.client.ip_text(), "MCP task cancel");
        self.cx.tasks.manager.cancel_task(&request.task_id)
    }

    async fn list_prompts(&self, _request: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListPromptsResult, ErrorData> {
        caller_of(&context)?;
        Ok(ListPromptsResult::with_all_items(prompts::list()))
    }

    async fn get_prompt(&self, request: GetPromptRequestParams, context: RequestContext<RoleServer>) -> Result<GetPromptResponse, ErrorData> {
        let caller = caller_of(&context)?;
        let result = prompts::get(&self.cx, &caller, &request.name, request.arguments.as_ref()).await;
        tracing::info!(target: "mcp", principal = %caller.principal.name(), ip = %caller.client.ip_text(), prompt = %errors::short(&request.name), ok = result.is_ok(), "MCP prompt");
        result.map(Into::into).map_err(ToolError::into_protocol)
    }

    async fn list_resource_templates(&self, _request: Option<PaginatedRequestParams>, context: RequestContext<RoleServer>) -> Result<ListResourceTemplatesResult, ErrorData> {
        caller_of(&context)?;
        Ok(ListResourceTemplatesResult::with_all_items(resources::templates()))
    }

    fn accepted_subscription_filter(&self, requested: &SubscriptionFilter) -> Option<SubscriptionFilter> {
        Some(subscribe::accepted(requested))
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let caller = caller_of(context.request_context())?;
        tracing::info!(target: "mcp", principal = %caller.principal.name(), ip = %caller.client.ip_text(), resources = context.accepted().resource_subscriptions.as_ref().map_or(0, Vec::len), "MCP subscription opened");
        subscribe::listen(&self.cx, &caller, context).await
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        caller_of(&context)?;
        Ok(ListResourcesResult::with_all_items(resources::list()))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let caller = caller_of(&context)?;
        let read =
            AssertUnwindSafe(resources::read(&self.cx, &caller, &request.uri)).catch_unwind();
        let result = match tokio::time::timeout(Duration::from_secs(30), read).await {
            Err(_) => Err(ToolError::new(
                Code::Timeout,
                "Reading the resource took too long.",
            )),
            Ok(Err(_)) => Err(ToolError::internal()),
            Ok(Ok(result)) => result,
        };
        tracing::info!(target: "mcp", principal = %caller.principal.name(), ip = %caller.client.ip_text(), resource = %errors::short(&request.uri), ok = result.is_ok(), "MCP read");
        result.map(Into::into).map_err(ToolError::into_protocol)
    }
}

/// `router` with `/mcp` added, behind its own gate. Call this after the web UI's sign-in layers are applied: those
/// take a browser's session, and MCP takes only the MCP token. (One added route, not a merged router: `merge` would
/// also replace the web UI's fallback and its sign-in layers.) The route is always there, so the switch in the web
/// UI works at once; while MCP is off the gate answers 404.
pub fn add_route(router: Router, cx: Context) -> Router {
    // Routers are also built where no tasks can run (some tests); nothing calls MCP there.
    if tokio::runtime::Handle::try_current().is_ok() {
        cx.collect_events();
    }
    let auth = Arc::clone(&cx.auth);
    let server = Server::new(cx);
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(MAX_BODY_BYTES)
        // The gate checks the host against this agent's own settings.
        .disable_allowed_hosts()
        .with_cancellation_token(stopping().child_token());
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    router.route_service(
        "/mcp",
        middleware::from_fn_with_state(auth, auth::gate).layer(service),
    )
}

/// The agent's `/mcp`, and a line in the log about its state at start.
pub fn mount(router: Router, state: &AppState, auth: &Arc<WebAuth>) -> Router {
    match auth.mcp.current() {
        Some(settings) => tracing::info!(
            control = settings.control,
            remote = settings.remote,
            "MCP server on /mcp"
        ),
        None => {
            let effective = auth.mcp.effective();
            if let Some(problem) = effective.token_problem.filter(|_| effective.enabled) {
                tracing::error!(target: "mcp", "MCP is switched on but cannot start: {problem}");
            }
        }
    }
    add_route(router, Context::new(state.clone(), Arc::clone(auth)))
}
