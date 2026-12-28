//! Tools for finding out what happened: the event history, app crashes and a phone's log. All only look, and every
//! answer is bounded.
//!
//! The event history is a Global Admin's in the REST API, because it covers every phone. Here each caller gets the
//! events of the phones they may see. What a command printed and a crash's stack trace come from the phone's shell and
//! log, which need Full Admin on the phone, so without it those events come without their details.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::reply;
use super::{Caller, Context, Server};
use crate::access::{Level, Snapshot};
use crate::api::visible_ids;
use crate::events::{Event, Query, Severity, CATEGORIES};
use crate::logcat::{self, Filter, MAX_SNAPSHOT_LINES};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_EVENTS: usize = 100;
const DEFAULT_EVENTS: usize = 30;
const MAX_CRASHES: usize = 50;
const DEFAULT_CRASHES: usize = 10;
const DEFAULT_LINES: usize = 200;
/// Of one event's details; the Events tab has the rest.
const MAX_DETAIL: usize = 1_500;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventsArgs {
    /// device, macro, app, scrcpy, health, adb, system or notification; several with commas.
    pub category: Option<String>,
    /// The lowest one wanted: debug, info, warning, error or critical.
    pub severity: Option<String>,
    /// Only this phone.
    #[serde(alias = "device")]
    pub device_id: Option<String>,
    /// Only this macro run (`runId` in get_runs).
    #[serde(alias = "run")]
    pub run_id: Option<String>,
    /// Only from this time on, in milliseconds since 1970.
    pub since: Option<u64>,
    /// How many, newest first: 30 when left out, at most 100.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrashesArgs {
    /// Only this phone.
    pub device_id: Option<String>,
    /// Only this app, such as com.example.game.
    pub package_name: Option<String>,
    /// Only from this time on, in milliseconds since 1970.
    pub since: Option<u64>,
    /// How many, newest first: 10 when left out, at most 50.
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogcatArgs {
    pub device_id: String,
    /// Only this app, such as com.example.game.
    pub package_name: Option<String>,
    /// The lowest level wanted: V (all, when left out), D, I, W, E or F.
    pub level: Option<String>,
    /// How many lines, the newest ones: 200 when left out, at most 500.
    pub lines: Option<usize>,
}

fn caller(context: &RequestContext<RoleServer>) -> Result<Caller, ToolError> {
    super::caller_of(context).map_err(|_| ToolError::forbidden("Not signed in."))
}

/// Are this event's details ADBoard's own words, and not what the phone's shell or log said?
fn own_words(event: &Event) -> bool {
    matches!(event.category.as_str(), "macro" | "health" | "scrcpy") || (event.category == "device" && event.source != "commands")
}

/// One event as `caller` may read it.
pub(super) fn shown(snap: &Snapshot, caller: &Caller, event: &Event) -> Value {
    let mut value = serde_json::to_value(event).unwrap_or(Value::Null);
    let admin_of = |id: &str| snap.level(&caller.principal, id) >= Level::Admin;
    // What is filed under a virtual display can be what the whole phone said.
    let full = caller.principal.is_global_admin()
        || event.device_id.as_deref().is_some_and(|id| admin_of(id) && crate::virtual_display::parse_display_key(id).is_none_or(|(phone, _)| admin_of(phone)));
    if !full && !own_words(event) {
        let map = value.as_object_mut().expect("an event is an object");
        let hidden = map.remove("detail").is_some();
        map.remove("meta");
        if hidden {
            map.insert("detailHidden".into(), json!(true));
        }
    } else if let Some(detail) = event.detail.as_deref().filter(|d| d.chars().count() > MAX_DETAIL) {
        value["detail"] = json!(format!("{}…", detail.chars().take(MAX_DETAIL).collect::<String>()));
    }
    // Fetching a screenshot takes Control on its phone, so where it is is for them too.
    let control = caller.principal.is_global_admin() || event.device_id.as_deref().is_some_and(|id| snap.level(&caller.principal, id) >= Level::Control);
    if event.kind == "macro.screenshot" && !control {
        if let Some(meta) = value.get_mut("meta").and_then(Value::as_object_mut).filter(|m| m.contains_key("path")) {
            meta.remove("path");
            meta.insert("pathHidden".into(), json!(true));
        }
    }
    value
}

/// The events `query` asks for, of the phones this caller may see (and, for a Global Admin, ADBoard's own).
pub(super) async fn events_for(cx: &Context, caller: &Caller, query: Query) -> (Vec<Event>, usize) {
    let page = if caller.principal.is_global_admin() {
        cx.event_log().query(&query)
    } else {
        let devices = cx.state.list_devices().await;
        let visible = visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices);
        cx.event_log().query_where(&query, |event| event.device_id.as_ref().is_some_and(|id| visible.contains(id)))
    };
    (page.events, page.total)
}

/// A phone given by the caller has to be one they may see; its id as the events have it.
async fn named_phone(cx: &Context, caller: &Caller, key: Option<&str>, tool: &str) -> Result<Option<String>, ToolError> {
    match key {
        Some(key) => Ok(Some(cx.phone(caller, key, Level::View, tool).await?.id)),
        None => Ok(None),
    }
}

async fn events(cx: &Context, caller: &Caller, args: EventsArgs) -> ToolResult {
    let severity = match args.severity.as_deref() {
        None => None,
        Some(name) => Some(
            serde_json::from_value::<Severity>(json!(name.to_ascii_lowercase()))
                .map_err(|_| ToolError::invalid("severity is debug, info, warning, error or critical"))?,
        ),
    };
    if let Some(unknown) = args.category.iter().flat_map(|c| c.split(',')).map(str::trim).find(|c| !CATEGORIES.contains(c)) {
        return Err(ToolError::invalid(format!("there is no category {}: use {}", short(unknown), CATEGORIES.join(", "))));
    }
    let device = named_phone(cx, caller, args.device_id.as_deref(), "mcp get_events").await?;
    let limit = args.limit.unwrap_or(DEFAULT_EVENTS).clamp(1, MAX_EVENTS);
    let query = Query { severity, category: args.category, device, run: args.run_id, since: args.since, limit: Some(limit), ..Query::default() };
    let (found, total) = events_for(cx, caller, query).await;
    let snap = cx.auth.access.snapshot();
    let list: Vec<Value> = found.iter().map(|e| shown(&snap, caller, e)).collect();
    Ok(CallToolResult::structured(json!({ "events": list, "total": total })))
}

async fn crashes(cx: &Context, caller: &Caller, args: CrashesArgs) -> ToolResult {
    let device = named_phone(cx, caller, args.device_id.as_deref(), "mcp get_crashes").await?;
    let limit = args.limit.unwrap_or(DEFAULT_CRASHES).clamp(1, MAX_CRASHES);
    let wanted = args.package_name.as_deref().map(str::trim).filter(|p| !p.is_empty());
    // Everything of the category: other app events are sorted out here.
    let query = Query { category: Some("app".into()), device, since: args.since, limit: Some(crate::events::MAX_PAGE), ..Query::default() };
    let package_of = |e: &Event| e.meta.get("package").and_then(Value::as_str).unwrap_or_default().to_string();
    let snap = cx.auth.access.snapshot();
    let (mut list, mut query, mut total) = (Vec::new(), query, 0);
    loop {
        let (page, _) = events_for(cx, caller, query.clone()).await;
        let last = page.last().map(|e| e.id);
        for event in page.iter().filter(|e| e.kind == "app.crashed" && wanted.is_none_or(|p| package_of(e) == p)) {
            total += 1;
            if list.len() == limit {
                continue;
            }
            let trace = shown(&snap, caller, event).get("detail").cloned();
            list.push(json!({
                "at": event.at,
                "lastAt": event.last_at,
                "times": 1 + event.repeats,
                "deviceId": event.device_id,
                "deviceName": event.device_name,
                "packageName": package_of(event),
                "native": event.summary.contains("crashed (native)"),
                "traceHidden": trace.is_none() && event.detail.is_some(),
                "trace": trace,
            }));
        }
        match last {
            Some(id) if page.len() == crate::events::MAX_PAGE => query.before = Some(id),
            _ => break,
        }
    }
    Ok(CallToolResult::structured(json!({ "crashes": list, "total": total })))
}

async fn log_of(cx: &Context, caller: &Caller, args: LogcatArgs) -> ToolResult {
    // What the Logcat tab asks for: a log can hold anything its apps write, so it takes more than seeing the phone.
    let device = cx.online_phone(caller, &args.device_id, Level::Admin, "mcp get_logcat").await?;
    let level = args.level.unwrap_or_default().trim().to_ascii_uppercase();
    if !matches!(level.as_str(), "" | "V" | "D" | "I" | "W" | "E" | "F") {
        return Err(ToolError::invalid("level is V, D, I, W, E or F"));
    }
    let package = args.package_name.unwrap_or_default().trim().to_string();
    if !package.is_empty() && !crate::device_ops::valid_package(&package) {
        return Err(ToolError::invalid("that is not a package name"));
    }
    cx.throttle(caller, &format!("mcp-logcat:{}", device.id), 6)?;
    let lines = args.lines.unwrap_or(DEFAULT_LINES).clamp(1, MAX_SNAPSHOT_LINES);
    let found = logcat::snapshot(&cx.state, &device.serial, Filter { package, level }, lines)
        .await
        .map_err(|message| ToolError::new(Code::Unavailable, short(&message)))?;
    Ok(CallToolResult::structured(json!({ "deviceId": device.id, "lines": found, "capturedAt": crate::events::now_ms() })))
}

#[tool_router(router = diagnostic_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "What happened on the phones you may see, newest first: connections, macro runs, installs, crashes, health. A Global Admin also gets ADBoard's own events. Details of commands and crashes need Full Admin on the phone."
    )]
    async fn get_events(&self, Parameters(args): Parameters<EventsArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { events(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "App crashes ADBoard saw on the phones you may see, newest first, with the start of the stack trace where you have Full Admin on the phone."
    )]
    async fn get_crashes(&self, Parameters(args): Parameters<CrashesArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { crashes(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "The newest lines of a phone's Android log (logcat), oldest first. A short look, not a stream. Needs Full Admin on the phone."
    )]
    async fn get_logcat(&self, Parameters(args): Parameters<LogcatArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { log_of(&self.cx, &caller(&context)?, args).await }.await)
    }
}
