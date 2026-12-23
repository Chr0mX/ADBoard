//! The MCP server: ADBoard's phones, screen reading, macros and Files folder for MCP clients, at `/mcp` (Streamable
//! HTTP). See `docs/mcp.md`.
//!
//! It is off unless `ADBOARD_MCP=1`, and reuses what the web UI uses: the same accounts and per-phone levels, the
//! same input and OCR code, the same one-run-per-phone lock. Requests are answered one by one, with no MCP
//! session, so a change to an account takes effect on the next call.

mod auth;
mod control;
mod errors;
mod files;
mod read;
mod resources;
#[cfg(test)]
mod tests;

pub use auth::Caller;
pub use errors::{Code, ToolError};

use crate::access::Level;
use crate::auth_log;
use crate::device_manager::AppState;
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
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ListResourcesResult,
    ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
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

/// The largest request body. Files are never sent through MCP, only their names.
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Shortest token accepted: a short one can be guessed.
const MIN_TOKEN_CHARS: usize = 16;
/// Flow events kept per phone for `get_runs`.
const EVENTS_KEPT: usize = 50;

#[derive(Clone, Debug)]
pub struct Settings {
    pub token: String,
    /// The account the token acts as. Needed once ADBoard has accounts.
    pub user: Option<String>,
    /// Allow input, live macro runs and file transfers.
    pub control: bool,
    /// Accept clients other than this computer.
    pub remote: bool,
    /// Screenshots are scaled down until neither side is longer than this.
    pub snapshot_max_px: u32,
    pub snapshot_max_bytes: usize,
    pub max_file_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            token: String::new(),
            user: None,
            control: false,
            remote: false,
            snapshot_max_px: 2048,
            snapshot_max_bytes: 4 * 1024 * 1024,
            max_file_bytes: 256 * 1024 * 1024,
        }
    }
}

impl Settings {
    /// `Ok(None)` when MCP is off. `Err` says why it was asked for but cannot start.
    pub fn from_env() -> Result<Option<Settings>, String> {
        if !crate::env::truthy("MCP") {
            return Ok(None);
        }
        let text = |name: &str| {
            crate::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let number = |name: &str, default: u64, low: u64, high: u64| {
            text(name)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(default)
                .clamp(low, high)
        };
        let token = text("MCP_TOKEN").unwrap_or_default();
        if token.chars().count() < MIN_TOKEN_CHARS {
            return Err(format!(
                "ADBOARD_MCP=1 needs ADBOARD_MCP_TOKEN of at least {MIN_TOKEN_CHARS} characters"
            ));
        }
        let defaults = Settings::default();
        Ok(Some(Settings {
            token,
            user: text("MCP_USER"),
            control: crate::env::truthy("MCP_CONTROL"),
            remote: crate::env::truthy("MCP_REMOTE"),
            snapshot_max_px: number(
                "MCP_SNAPSHOT_MAX_PX",
                u64::from(defaults.snapshot_max_px),
                320,
                4096,
            ) as u32,
            snapshot_max_bytes: number(
                "MCP_SNAPSHOT_MAX_BYTES",
                defaults.snapshot_max_bytes as u64,
                64 * 1024,
                16 * 1024 * 1024,
            ) as usize,
            max_file_bytes: number(
                "MCP_MAX_FILE_BYTES",
                defaults.max_file_bytes,
                1,
                crate::uploads::MAX_UPLOAD_BYTES,
            ),
        }))
    }
}

/// Cancelled when the agent stops.
fn stopping() -> &'static CancellationToken {
    static TOKEN: OnceLock<CancellationToken> = OnceLock::new();
    TOKEN.get_or_init(CancellationToken::new)
}

/// End calls in progress and the event listener. Called once as the agent stops.
pub fn shutdown() {
    stopping().cancel();
}

/// What the tools work with. The agent gives its own store, run registry and Files folder; tests give theirs.
#[derive(Clone)]
pub struct Context {
    pub state: AppState,
    pub auth: Arc<WebAuth>,
    pub settings: Arc<Settings>,
    pub store: &'static SharedStore,
    pub runs: &'static MacroRuns,
    pub files_root: PathBuf,
    events: Arc<Mutex<HashMap<String, VecDeque<FlowEvent>>>>,
    /// Input this server is sending right now, so `stop_run` can lift those fingers too.
    inflight: Arc<Mutex<HashMap<String, Vec<Arc<RunControl>>>>>,
}

impl Context {
    pub fn new(
        state: AppState,
        auth: Arc<WebAuth>,
        settings: Settings,
        store: &'static SharedStore,
        runs: &'static MacroRuns,
        files_root: PathBuf,
    ) -> Self {
        Self {
            state,
            auth,
            settings: Arc::new(settings),
            store,
            runs,
            files_root,
            events: Arc::default(),
            inflight: Arc::default(),
        }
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
        if let Err(response) = ctx.phone(&self.state, key, need, action).await {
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

/// Tools that send something to a phone or write a file. They need `ADBOARD_MCP_CONTROL=1`; so does a live
/// `start_macro`, which checks for itself. `stop_run` does not: stopping is always allowed.
const NEEDS_CONTROL: [&str; 8] = [
    "tap",
    "long_press",
    "swipe",
    "type_text",
    "press_key",
    "open_app",
    "push_file",
    "pull_file",
];

fn time_limit(tool: &str) -> Duration {
    Duration::from_secs(match tool {
        "push_file" | "pull_file" => 600,
        "read_screen" => 90,
        "screenshot" => 45,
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
        let tools = Self::read_tools() + Self::control_tools() + Self::file_tools();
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

    /// Who, what, on which phone, how it ended. Never the arguments: typed text and paths stay out of the logs.
    fn audit(
        &self,
        caller: &Caller,
        tool: &str,
        device: &str,
        dry_run: Option<bool>,
        result: &CallToolResult,
        took: Duration,
    ) {
        let outcome = result
            .structured_content
            .as_ref()
            .filter(|_| result.is_error == Some(true))
            .and_then(|v| v["error"]["code"].as_str())
            .unwrap_or("ok")
            .to_string();
        let mode = match dry_run {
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
            device,
            mode,
            outcome,
            ms = took.as_millis() as u64,
            "MCP call"
        );
        // Reads go to the log above only; the sign-in log keeps what changed something.
        if NEEDS_CONTROL.contains(&tool) || matches!(tool, "start_macro" | "stop_run") {
            let detail = if mode.is_empty() {
                outcome
            } else {
                format!("{mode}: {outcome}")
            };
            let event = if matches!(tool, "push_file" | "pull_file") {
                auth_log::FILE_ACTION
            } else {
                auth_log::DEVICE_ACTION
            };
            caller
                .ctx(&self.cx.auth)
                .audit(event, device, &format!("mcp {tool}"), &detail);
        }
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
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_resources().build())
            .with_server_info(Implementation::new("adboard", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Android (and iPhone) phones connected to ADBoard. Call list_devices first and use a phone's id. \
                 Positions are 0 to 1 across the screen, as in screenshot and read_screen results. \
                 start_macro is a dry run unless dryRun is false. stop_run stops at once.",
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
        let argument = |key: &str| request.arguments.as_ref().and_then(|a| a.get(key)).cloned();
        let device = argument("deviceId")
            .and_then(|v| v.as_str().map(errors::short))
            .unwrap_or_default();
        let dry_run = (name == "start_macro").then(|| {
            argument("dryRun")
                .and_then(|v: Value| v.as_bool())
                .unwrap_or(true)
        });
        let started = Instant::now();
        let result = if NEEDS_CONTROL.contains(&name.as_str()) && !self.cx.settings.control {
            ToolError::forbidden(
                "Control over MCP is off. Set ADBOARD_MCP_CONTROL=1 on the ADBoard computer.",
            )
            .into_result()
        } else {
            self.run(&name, request, context).await?
        };
        self.audit(&caller, &name, &device, dry_run, &result, started.elapsed());
        Ok(result.into())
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

/// `/mcp`, behind its own gate. It is merged beside the web UI's routes, not under their sign-in layers: those take
/// a browser's session, and MCP takes only the MCP token.
pub fn router(cx: Context) -> Router {
    cx.collect_events();
    let gate = auth::Gate {
        settings: Arc::clone(&cx.settings),
        auth: Arc::clone(&cx.auth),
    };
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
    Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(gate, auth::gate))
}

/// The agent's `/mcp` when the settings ask for one.
pub fn from_env(state: &AppState, auth: &Arc<WebAuth>) -> Option<Router> {
    match Settings::from_env() {
        Ok(Some(settings)) => {
            tracing::info!(
                control = settings.control,
                remote = settings.remote,
                "MCP server on /mcp"
            );
            let cx = Context::new(
                state.clone(),
                Arc::clone(auth),
                settings,
                crate::shared_store::store(),
                crate::macro_runner::runs(),
                crate::device_ops::files_root(),
            );
            Some(router(cx))
        }
        Ok(None) => None,
        Err(error) => {
            tracing::error!(target: "mcp", "{error}; MCP is off");
            None
        }
    }
}
