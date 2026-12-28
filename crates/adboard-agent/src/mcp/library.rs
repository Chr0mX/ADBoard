//! The macro library, its queue and its schedules. All need a Global Admin, as in the web app; what changes something
//! also needs `Allow control`. A removed macro's file goes to `backups/deleted/`, and every earlier version of the
//! library is kept in `backups/history/`.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{caller, reply};
use super::{authoring, Caller, Context, Server};
use crate::events::now_ms;
use crate::shared_store::{PutError, StoredValue};
use adboard_protocol::Role;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_QUEUE: usize = 100;
/// Somebody else may save at the same moment; the change is then made to their version.
const TRIES: usize = 3;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteMacroArgs {
    pub macro_id: String,
    /// Stop it first when it is playing; without this a playing macro is not deleted.
    #[serde(default)]
    pub stop_active: bool,
    /// The macro's `updatedAt` from get_macro: refuse when somebody changed the macro since.
    pub if_updated_at: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RollbackArgs {
    pub macro_id: String,
    /// A `rev` from list_macro_revisions.
    pub revision: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueueArgs {
    /// list, add, remove, reorder, clear, start or stop.
    pub action: String,
    /// add: the macro to put in the queue.
    pub macro_id: Option<String>,
    /// add: its place, from 0; at the end when left out.
    pub position: Option<usize>,
    /// remove: the queue item's id.
    pub item_id: Option<String>,
    /// reorder: every item id, in the new order.
    pub item_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CronArgs {
    /// Five fields: minute, hour, day of month, month, day of week, such as `0 9 * * 1-5`.
    pub expression: String,
    /// How many of its next times to list: 3 when left out, at most 10.
    pub count: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConvertArgs {
    /// A recorded macro's id, from list_macros.
    pub macro_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssignArgs {
    pub device_id: String,
    /// The macro this phone plays when it is started without naming one. Nothing is assigned when left out or null.
    pub macro_id: Option<String>,
}

/// The queue actions that only look.
pub(super) fn queue_only_looks(action: Option<&str>) -> bool {
    action == Some("list")
}

fn on_controller(cx: &Context) -> Result<(), ToolError> {
    if cx.state.role() == Role::Agent {
        return Err(ToolError::new(Code::Unavailable, "This ADBoard is in Agent mode: macros are kept on its controller."));
    }
    Ok(())
}

fn stored(cx: &Context, name: &str) -> StoredValue {
    cx.store().get(name).unwrap_or_else(StoredValue::empty)
}

fn tabs(library: &Value) -> Vec<Value> {
    library.get("tabs").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn list_of(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Save a store, or say that it changed under us (`Ok(None)`: try again).
fn put(cx: &Context, name: &str, value: Value, rev: u64) -> Result<Option<u64>, ToolError> {
    match cx.store().put_reversible(name, value, rev) {
        Ok(rev) => Ok(Some(rev)),
        Err(PutError::Conflict(_)) => Ok(None),
        Err(PutError::TooLarge) => Err(ToolError::invalid("that would make the file too large")),
        Err(PutError::Io(why)) => Err(ToolError::new(Code::Unavailable, short(&why))),
        Err(PutError::UnknownName) => Err(ToolError::internal()),
    }
}

fn busy_elsewhere() -> ToolError {
    ToolError::new(Code::Conflict, "It is being changed by somebody else. Try again.")
}

/// How many queue items and schedules point at a macro.
fn references(cx: &Context, macro_id: &str) -> Value {
    let queued = list_of(&stored(cx, "macro-queue").value).iter().filter(|i| text(i, "tabId") == macro_id).count();
    let scheduled = list_of(&stored(cx, "macro-schedules").value).iter().filter(|s| s.pointer("/target/tabId").and_then(Value::as_str) == Some(macro_id)).count();
    json!({ "queueItems": queued, "schedules": scheduled })
}

async fn delete_macro(cx: &Context, caller: &Caller, args: DeleteMacroArgs) -> ToolResult {
    cx.admin(caller, "mcp delete_macro")?;
    on_controller(cx)?;
    cx.throttle(caller, "mcp-save-macro", 10)?;
    for _ in 0..TRIES {
        let current = stored(cx, "macros");
        let mut all = tabs(&current.value);
        let at = all.iter().position(|t| text(t, "id") == args.macro_id).ok_or_else(|| ToolError::not_found("No such macro."))?;
        if args.if_updated_at.is_some_and(|seen| all[at].get("updatedAt").and_then(Value::as_f64).map(|v| v as u64) != Some(seen)) {
            return Err(ToolError::new(Code::Conflict, "The macro was changed since you read it. Read it again with get_macro."));
        }
        let playing = cx.runs.is_running(&args.macro_id);
        if playing && !args.stop_active {
            return Err(ToolError::new(Code::DeviceBusy, "That macro is playing. Stop it, or pass stopActive: true."));
        }
        let removed = all.remove(at);
        let mut library = current.value.clone();
        library["tabs"] = Value::Array(all);
        let Some(revision) = put(cx, "macros", library, current.rev)? else { continue };
        cx.runs.forget(&args.macro_id);
        return Ok(CallToolResult::structured(json!({
            "deleted": true,
            "macroId": args.macro_id,
            "name": removed.get("name"),
            "stoppedRun": playing,
            "libraryRevision": revision,
            "previousRevision": current.rev,
            "referencedBy": references(cx, &args.macro_id),
        })));
    }
    Err(busy_elsewhere())
}

async fn rollback_macro(cx: &Context, caller: &Caller, args: RollbackArgs) -> ToolResult {
    cx.admin(caller, "mcp rollback_macro")?;
    on_controller(cx)?;
    cx.throttle(caller, "mcp-save-macro", 10)?;
    let kept = cx.store().revision("macros", args.revision).ok_or_else(|| ToolError::not_found("That revision is not kept."))?;
    let old = tabs(&kept.value).into_iter().find(|t| text(t, "id") == args.macro_id).ok_or_else(|| ToolError::not_found("That revision does not have the macro."))?;
    for _ in 0..TRIES {
        let current = stored(cx, "macros");
        let mut all = tabs(&current.value);
        let at = all.iter().position(|t| text(t, "id") == args.macro_id);
        let mut tab = old.clone();
        let now = now_ms();
        tab["updatedAt"] = json!(now);
        // Without a `flow` key the store would keep the present flow: say there was none.
        if !tab.get("flow").is_some_and(Value::is_object) {
            tab["flow"] = Value::Null;
        } else {
            let present = at.and_then(|i| all[i].pointer("/flow/revision")).and_then(Value::as_u64).unwrap_or(0);
            let was = tab.pointer("/flow/revision").and_then(Value::as_u64).unwrap_or(0);
            tab["flow"]["revision"] = json!(present.max(was) + 1);
        }
        match at {
            Some(at) => all[at] = tab.clone(),
            None => {
                if all.len() >= authoring::MAX_MACROS {
                    return Err(ToolError::invalid(format!("there are already {} macros: delete one first", authoring::MAX_MACROS)));
                }
                tab["name"] = json!(authoring::free_name(text(&old, "name"), &all, None));
                all.push(tab.clone());
            }
        }
        let mut library = match &current.value {
            Value::Object(_) => current.value.clone(),
            _ => json!({ "version": 1 }),
        };
        library["tabs"] = Value::Array(all);
        let Some(revision) = put(cx, "macros", library, current.rev)? else { continue };
        return Ok(CallToolResult::structured(json!({
            "macroId": args.macro_id,
            "name": tab["name"],
            "restoredFrom": args.revision,
            "recreated": at.is_none(),
            "updatedAt": now,
            "libraryRevision": revision,
            "previousRevision": current.rev,
        })));
    }
    Err(busy_elsewhere())
}

async fn schedules(cx: &Context, caller: &Caller) -> ToolResult {
    cx.admin(caller, "mcp list_schedules")?;
    let macros = tabs(&stored(cx, "macros").value);
    let hooks = crate::macro_triggers::hook_ids();
    let now = now_ms();
    let listed: Vec<Value> = list_of(&stored(cx, "macro-schedules").value)
        .iter()
        .map(|schedule| {
            let mut entry = serde_json::Map::new();
            for key in ["id", "kind", "enabled", "at", "everyMinutes", "cron", "event", "lastRunAt", "lastResult"] {
                if let Some(value) = schedule.get(key) {
                    entry.insert(key.into(), value.clone());
                }
            }
            // The page keeps `at` for every kind; for an event it is only a placeholder.
            if text(schedule, "kind") == "event" {
                entry.remove("at");
            }
            let mut target = schedule.get("target").cloned().unwrap_or_else(|| json!({}));
            if let Some(tab) = target.get("tabId").and_then(Value::as_str) {
                let name = macros.iter().find(|m| text(m, "id") == tab).map(|m| m["name"].clone());
                target["name"] = name.unwrap_or(Value::Null);
            }
            entry.insert("target".into(), target);
            entry.insert("nextRunAt".into(), json!(crate::macro_automation::next_run_at(schedule, now)));
            entry.insert("webhook".into(), json!(hooks.iter().any(|h| h == text(schedule, "id"))));
            Value::Object(entry)
        })
        .collect();
    Ok(CallToolResult::structured(json!({ "schedules": listed })))
}

fn check_cron(cx: &Context, caller: &Caller, args: CronArgs) -> ToolResult {
    cx.admin(caller, "mcp check_cron")?;
    if args.expression.len() > 200 {
        return Err(ToolError::invalid("a cron expression has at most 200 characters"));
    }
    let cron = crate::cron::parse(&args.expression).map_err(|why| ToolError::invalid(short(&why)))?;
    let next = crate::cron::next_times(&cron, now_ms(), args.count.unwrap_or(3).clamp(1, 10));
    Ok(CallToolResult::structured(json!({ "expression": args.expression, "next": next, "utcOffsetMinutes": crate::cron::local_offset_minutes() })))
}

async fn convert(cx: &Context, caller: &Caller, args: ConvertArgs) -> ToolResult {
    cx.admin(caller, "mcp convert_macro_to_flow")?;
    let (_, tab) = super::read::find_tab(cx, caller, &args.macro_id).await?;
    if tab.flow.as_ref().is_some_and(|f| !f.is_null()) {
        return Err(ToolError::invalid("that macro is a flow already"));
    }
    let done = match crate::flow::convert::convert(&tab) {
        Ok(done) => serde_json::to_value(done),
        Err(refused) => {
            let steps = serde_json::to_value(refused).unwrap_or(Value::Null);
            return Err(ToolError::new(Code::ValidationFailed, "Some steps cannot be converted to a flow.").with("refused", steps));
        }
    }
    .map_err(|_| ToolError::internal())?;
    let mut value = json!({ "macroId": args.macro_id, "saved": false });
    if let (Some(value), Value::Object(done)) = (value.as_object_mut(), done) {
        value.extend(done);
    }
    Ok(CallToolResult::structured(value))
}

/// Which macro each phone plays when it is started without one. Everybody sees it for their own phones, as in the web
/// app.
async fn list_assignments(cx: &Context, caller: &Caller) -> ToolResult {
    let macros = tabs(&stored(cx, "macros").value);
    let chosen = stored(cx, "macro-assignments").value;
    let devices = cx.state.list_devices().await;
    let visible = crate::api::visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices);
    let listed: Vec<Value> = chosen
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(phone, tab)| Some((phone, tab.as_str().filter(|t| !t.is_empty())?)))
        .filter(|(phone, _)| caller.principal.is_global_admin() || visible.contains(*phone))
        .map(|(phone, tab)| {
            json!({
                "deviceId": phone,
                "deviceName": devices.iter().find(|d| &d.id == phone).map(|d| d.name.clone()),
                "macroId": tab,
                // Missing when the macro was deleted.
                "macroName": macros.iter().find(|m| text(m, "id") == tab).map(|m| m["name"].clone()),
            })
        })
        .collect();
    Ok(CallToolResult::structured(json!({ "assignments": listed })))
}

async fn assign(cx: &Context, caller: &Caller, args: AssignArgs) -> ToolResult {
    cx.admin(caller, "mcp set_macro_assignment")?;
    on_controller(cx)?;
    let device = cx.phone(caller, &args.device_id, crate::access::Level::Control, "mcp set_macro_assignment").await?;
    cx.throttle(caller, "mcp-save-macro", 10)?;
    let wanted = args.macro_id.as_deref().map(str::trim).filter(|id| !id.is_empty());
    if let Some(id) = wanted {
        if !tabs(&stored(cx, "macros").value).iter().any(|t| text(t, "id") == id) {
            return Err(ToolError::not_found("No such macro."));
        }
    }
    for _ in 0..TRIES {
        let current = stored(cx, "macro-assignments");
        let mut all = current.value.as_object().cloned().unwrap_or_default();
        let before = all.get(&device.id).and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
        // The web app keeps a choice taken back as "", so that no browser brings it back.
        all.insert(device.id.clone(), json!(wanted.unwrap_or_default()));
        if put(cx, "macro-assignments", Value::Object(all), current.rev)?.is_none() {
            continue;
        }
        return Ok(CallToolResult::structured(json!({ "deviceId": device.id, "macroId": wanted, "previousMacroId": before })));
    }
    Err(busy_elsewhere())
}

/// Which schedules have a web address. Its key is kept only as a hash and is in no answer.
pub(super) fn hooks_value(cx: &Context, hooks: Vec<String>) -> Value {
    let schedules = list_of(&stored(cx, "macro-schedules").value);
    let mut listed: Vec<Value> = hooks
        .into_iter()
        .map(|id| {
            let schedule = schedules.iter().find(|s| text(s, "id") == id);
            json!({
                "scheduleId": id,
                // An address answers only while its schedule is there and waits for a call.
                "scheduleExists": schedule.is_some(),
                "enabled": schedule.is_some_and(|s| s.get("enabled") == Some(&json!(true)) && s.pointer("/event/on") == Some(&json!("webhook"))),
                "macroId": schedule.and_then(|s| s.pointer("/target/tabId").cloned()),
            })
        })
        .collect();
    listed.sort_by(|a, b| text(a, "scheduleId").cmp(text(b, "scheduleId")));
    json!({ "hooks": listed })
}

fn queue_value(cx: &Context) -> Value {
    let macros = tabs(&stored(cx, "macros").value);
    let progress = crate::macro_automation::queue_progress();
    let items: Vec<Value> = list_of(&stored(cx, "macro-queue").value)
        .iter()
        .map(|item| {
            let (id, tab) = (text(item, "id"), text(item, "tabId"));
            json!({
                "id": id,
                "macroId": tab,
                "name": macros.iter().find(|m| text(m, "id") == tab).map(|m| m["name"].clone()),
                "state": progress.states.get(id),
            })
        })
        .collect();
    json!({ "items": items, "running": progress.running, "index": progress.index })
}

/// The queue with `args`' change made.
fn changed_queue(cx: &Context, args: &QueueArgs, mut items: Vec<Value>) -> Result<Vec<Value>, ToolError> {
    match args.action.as_str() {
        "add" => {
            let macro_id = args.macro_id.as_deref().ok_or_else(|| ToolError::invalid("add needs macroId"))?;
            if !tabs(&stored(cx, "macros").value).iter().any(|t| text(t, "id") == macro_id) {
                return Err(ToolError::not_found("No such macro."));
            }
            if items.len() >= MAX_QUEUE {
                return Err(ToolError::invalid(format!("the queue holds at most {MAX_QUEUE}")));
            }
            let item = json!({ "id": format!("q-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]), "tabId": macro_id });
            let at = args.position.unwrap_or(items.len()).min(items.len());
            items.insert(at, item);
        }
        "remove" => {
            let id = args.item_id.as_deref().ok_or_else(|| ToolError::invalid("remove needs itemId"))?;
            let before = items.len();
            items.retain(|i| text(i, "id") != id);
            if items.len() == before {
                return Err(ToolError::not_found("No such queue item."));
            }
        }
        "reorder" => {
            let order = args.item_ids.as_ref().ok_or_else(|| ToolError::invalid("reorder needs itemIds"))?;
            let mut rest = items;
            let mut sorted = Vec::with_capacity(rest.len());
            for id in order {
                let at = rest.iter().position(|i| text(i, "id") == id).ok_or_else(|| ToolError::invalid("itemIds has to name every item once"))?;
                sorted.push(rest.remove(at));
            }
            if !rest.is_empty() {
                return Err(ToolError::invalid("itemIds has to name every item once"));
            }
            items = sorted;
        }
        _ => items.clear(),
    }
    Ok(items)
}

async fn queue(cx: &Context, caller: &Caller, args: QueueArgs) -> ToolResult {
    cx.admin(caller, "mcp manage_macro_queue")?;
    match args.action.as_str() {
        "list" => {}
        "add" | "remove" | "reorder" | "clear" => {
            on_controller(cx)?;
            cx.throttle(caller, "mcp-queue", 30)?;
            let mut saved = false;
            for _ in 0..TRIES {
                let current = stored(cx, "macro-queue");
                let items = changed_queue(cx, &args, list_of(&current.value))?;
                if put(cx, "macro-queue", Value::Array(items), current.rev)?.is_some() {
                    saved = true;
                    break;
                }
            }
            if !saved {
                return Err(busy_elsewhere());
            }
        }
        "start" => {
            on_controller(cx)?;
            cx.throttle(caller, "mcp-start", 10)?;
            // The runner takes each phone's run lock as any start does: a busy phone is skipped.
            crate::macro_automation::run_queue_in(cx.state.clone(), cx.store(), cx.runs).map_err(|why| {
                let code = if why.contains("already") { Code::Conflict } else { Code::ValidationFailed };
                ToolError::new(code, short(&why))
            })?;
        }
        "stop" => {
            let stopped = crate::macro_automation::stop_queue();
            let mut value = queue_value(cx);
            value["stopped"] = json!(stopped);
            return Ok(CallToolResult::structured(value));
        }
        _ => return Err(ToolError::invalid("action is list, add, remove, reorder, clear, start or stop")),
    }
    Ok(CallToolResult::structured(queue_value(cx)))
}

#[tool_router(router = library_tools, vis = "pub(super)")]
impl Server {
    #[tool(description = "Delete a saved macro. Its file is kept in backups/deleted and the library's earlier version in Versions. A playing macro is only deleted with stopActive. Needs a Global Admin.")]
    async fn delete_macro(&self, Parameters(args): Parameters<DeleteMacroArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { delete_macro(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "Put one macro back as it was in an earlier revision of the library (from list_macro_revisions), also one that was deleted. The present version is kept, so this can be undone. Needs a Global Admin.")]
    async fn rollback_macro(&self, Parameters(args): Parameters<RollbackArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { rollback_macro(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "When macros and the queue start by themselves: once, every, cron or on an event; whether each is on, what it plays, when next and how it went last. Needs a Global Admin.")]
    async fn list_schedules(&self, Parameters(_): Parameters<super::fleet::NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { schedules(&self.cx, &caller(&context)?).await }.await)
    }

    #[tool(description = "Check a cron expression and list its next times, on the clock of the ADBoard computer that schedules go by. Changes nothing. Needs a Global Admin.")]
    async fn check_cron(&self, Parameters(args): Parameters<CronArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { check_cron(&self.cx, &caller(&context)?, args) }.await)
    }

    #[tool(description = "A recorded macro as a flow (schema v2), or the steps that cannot become one, such as touches with several fingers. Saves nothing: look at the flow, then save it with save_macro as a new macro. Needs a Global Admin.")]
    async fn convert_macro_to_flow(&self, Parameters(args): Parameters<ConvertArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { convert(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "Which macro each phone plays when it is started without naming one, for the phones you may see.")]
    async fn list_macro_assignments(&self, Parameters(_): Parameters<super::fleet::NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { list_assignments(&self.cx, &caller(&context)?).await }.await)
    }

    #[tool(description = "Choose the macro a phone plays when it is started without naming one, or none. Starts nothing. Needs a Global Admin.")]
    async fn set_macro_assignment(&self, Parameters(args): Parameters<AssignArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { assign(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "The schedules that have a web address (webhook), without the address's key, which ADBoard does not keep. Needs a Global Admin.")]
    async fn list_macro_hooks(&self, Parameters(_): Parameters<super::fleet::NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(
            async {
                self.cx.admin(&caller(&context)?, "mcp list_macro_hooks")?;
                Ok(CallToolResult::structured(hooks_value(&self.cx, crate::macro_triggers::hook_ids())))
            }
            .await,
        )
    }

    #[tool(description = "The macro queue: list it, add, remove, reorder or clear items, start it or stop it. Needs a Global Admin; everything but list also needs control over MCP.")]
    async fn manage_macro_queue(&self, Parameters(args): Parameters<QueueArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { queue(&self.cx, &caller(&context)?, args).await }.await)
    }
}
