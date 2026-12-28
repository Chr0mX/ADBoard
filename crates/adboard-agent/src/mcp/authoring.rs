//! Tools that add something: an APK from the Files folder onto a phone, and a flow into the macro library. Both need a
//! Global Admin and `Allow control`.
//!
//! A flow is checked exactly as a run would check it before anything is written, and the library's earlier version is
//! kept first (**Versions** in Macros puts it back). Pictures of a flow never travel to the client: `get_macro` shows
//! each as `kept:<hash>`, and saving a flow with that in it keeps the picture.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::reply;
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::events::now_ms;
use crate::flow::validate;
use crate::shared_store::{PutError, StoredValue};
use adboard_protocol::{ControlMode, InjectStatus, Role};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// As many macros as the web UI keeps.
pub(super) const MAX_MACROS: usize = 50;
const MAX_NAME: usize = 60;
const APK_FOLDER: &str = "APKs/";
/// Somebody else may save at the same moment; the change is then made to their version.
const TRIES: usize = 3;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallArgs {
    pub device_id: String,
    /// An APK in the Files folder's APKs, such as APKs/game.apk (see list_files).
    pub file: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveMacroArgs {
    /// The flow macro to change. A new macro is made when left out.
    pub macro_id: Option<String>,
    /// Its name: needed for a new macro, up to 60 characters.
    pub name: Option<String>,
    /// The whole flow (schema v2). See docs/macros.md, and get_macro for an example.
    pub flow: Map<String, Value>,
    /// The phones it is ticked for. Unchanged when left out; none for a new macro.
    pub target_ids: Option<Vec<String>>,
    /// The macro's `updatedAt` from get_macro: refuse when somebody changed the macro since.
    pub if_updated_at: Option<u64>,
    /// Start it again by itself after ADBoard was restarted while it played. Unchanged when left out; off for a new
    /// macro.
    #[serde(alias = "resumeAfterRestart")]
    pub resume_on_restart: Option<bool>,
}

fn caller(context: &RequestContext<RoleServer>) -> Result<Caller, ToolError> {
    super::caller_of(context).map_err(|_| ToolError::forbidden("Not signed in."))
}

/* ------------------------------ pictures ------------------------------ */

const KEPT: &str = "kept:";

fn mark(image: &str) -> String {
    format!("{KEPT}{}", &crate::users::sha256_hex(image)[..16])
}

/// Every picture in a flow's steps and rules.
fn each_picture(flow: &mut Value, change: &mut impl FnMut(&mut Value)) {
    fn of(target: &mut Value, change: &mut impl FnMut(&mut Value)) {
        if let Some(image) = target.pointer_mut("/template/image").filter(|i| i.is_string()) {
            change(image);
        }
    }
    for step in flow.get_mut("steps").and_then(Value::as_array_mut).into_iter().flatten() {
        of(step, change);
        for rule in step.get_mut("rules").and_then(Value::as_array_mut).into_iter().flatten() {
            of(rule, change);
        }
    }
}

/// A macro as a client gets it: with a name for each picture instead of its bytes.
pub fn without_pictures(mut tab: Value) -> Value {
    if let Some(flow) = tab.get_mut("flow") {
        each_picture(flow, &mut |image| *image = json!(mark(image.as_str().unwrap_or_default())));
    }
    tab
}

/// Put the pictures back that a flow names, from the macros of the library.
pub fn with_pictures(flow: &mut Value, library: &Value) -> Result<(), ToolError> {
    let mut known: HashMap<String, String> = HashMap::new();
    let mut missing = Vec::new();
    each_picture(flow, &mut |image| {
        let Some(name) = image.as_str().filter(|i| i.starts_with(KEPT)).map(str::to_string) else { return };
        if known.is_empty() {
            for tab in library.get("tabs").and_then(Value::as_array).into_iter().flatten() {
                let mut flow = tab.get("flow").cloned().unwrap_or(Value::Null);
                each_picture(&mut flow, &mut |saved| {
                    let saved = saved.as_str().unwrap_or_default().to_string();
                    known.insert(mark(&saved), saved);
                });
            }
        }
        match known.get(&name) {
            Some(saved) => *image = json!(saved),
            None => missing.push(short(&name)),
        }
    });
    if missing.is_empty() {
        return Ok(());
    }
    Err(ToolError::invalid(format!("no saved macro has the picture {}", missing.join(", "))))
}

/* ------------------------------ saving ------------------------------ */

/// `name`, or "name 2", "name 3"…, as the web UI names a second one.
pub(super) fn free_name(name: &str, tabs: &[Value], own_id: Option<&str>) -> String {
    let taken = |wanted: &str| {
        tabs.iter()
            .filter(|t| t.get("id").and_then(Value::as_str) != own_id || own_id.is_none())
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .any(|n| n.trim().to_lowercase() == wanted.to_lowercase())
    };
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|n| format!("{name} {n}")).find(|candidate| !taken(candidate)).expect("some number is free")
}

fn clean_name(name: &str) -> Result<String, ToolError> {
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if name.is_empty() {
        return Err(ToolError::invalid("a macro needs a name"));
    }
    Ok(name)
}

struct Change<'a> {
    args: &'a SaveMacroArgs,
    /// The flow as it is stored, checked and with every default written out.
    flow: Value,
}

/// Written only when it is on, as the web app does.
fn set_resume(tab: &mut Value, wanted: Option<bool>) {
    match wanted {
        Some(true) => tab["resumeOnRestart"] = json!(true),
        Some(false) => {
            tab.as_object_mut().map(|t| t.remove("resumeOnRestart"));
        }
        None => {}
    }
}

/// The library with this change made, and the macro it made or changed.
fn apply(library: &Value, change: &Change<'_>, new_id: &str, now: u64) -> Result<(Value, Value), ToolError> {
    let args = change.args;
    let mut library = match library {
        Value::Object(_) => library.clone(),
        _ => json!({ "version": 1, "tabs": [] }),
    };
    let tabs = library.as_object_mut().expect("an object").entry("tabs").or_insert_with(|| json!([])).as_array_mut().ok_or_else(ToolError::internal)?;
    let name = args.name.as_deref().map(clean_name).transpose()?;
    let mut flow = change.flow.clone();
    let saved = match &args.macro_id {
        Some(id) => {
            let free = name.map(|n| free_name(&n, tabs, Some(id)));
            let tab = tabs.iter_mut().find(|t| t.get("id").and_then(Value::as_str) == Some(id)).ok_or_else(|| ToolError::not_found("No such macro."))?;
            let Some(old) = tab.get("flow").filter(|f| f.is_object()) else {
                // Its touches would be lost.
                return Err(ToolError::invalid("that macro is a recorded one, not a flow: leave macroId out to save this as a new macro"));
            };
            if args.if_updated_at.is_some_and(|at| tab.get("updatedAt").and_then(Value::as_f64).map(|v| v as u64) != Some(at)) {
                return Err(ToolError::new(Code::Conflict, "The macro was changed since you read it. Read it again with get_macro."));
            }
            flow["revision"] = json!(old.get("revision").and_then(Value::as_u64).unwrap_or(0) + 1);
            tab["flow"] = flow;
            tab["updatedAt"] = json!(now);
            if let Some(name) = free {
                tab["name"] = json!(name);
            }
            if let Some(targets) = &args.target_ids {
                tab["targetIds"] = json!(targets);
            }
            set_resume(tab, args.resume_on_restart);
            tab.clone()
        }
        None => {
            if tabs.len() >= MAX_MACROS {
                return Err(ToolError::invalid(format!("there are already {MAX_MACROS} macros: delete one first")));
            }
            let name = free_name(&name.ok_or_else(|| ToolError::invalid("a new macro needs a name"))?, tabs, None);
            flow["revision"] = json!(1);
            // What the web UI makes for a new flow.
            let mut tab = json!({
                "id": new_id, "name": name, "reference": { "width": 1080, "height": 2400 }, "scale": "stretch", "orientation": "any",
                "stop": { "mode": "cycles", "seconds": 300, "cycles": 1 }, "jitterPx": 0, "steps": [], "targetIds": args.target_ids.clone().unwrap_or_default(),
                "notes": "", "flow": flow, "createdAt": now, "updatedAt": now,
            });
            set_resume(&mut tab, args.resume_on_restart);
            tabs.push(tab.clone());
            tab
        }
    };
    Ok((library, saved))
}

async fn save(cx: &Context, caller: &Caller, mut args: SaveMacroArgs) -> ToolResult {
    cx.admin(caller, "mcp save_macro")?;
    if cx.state.role() == Role::Agent {
        return Err(ToolError::new(Code::Unavailable, "This ADBoard is in Agent mode: macros are kept on its controller."));
    }
    cx.throttle(caller, "mcp-save-macro", 10)?;
    if let Some(targets) = &args.target_ids {
        let known = cx.state.list_devices().await;
        if let Some(unknown) = targets.iter().find(|id| !known.iter().any(|d| &d.id == *id)) {
            return Err(ToolError::not_found(format!("No such phone: {}", short(unknown))));
        }
    }
    let empty = || StoredValue { value: Value::Null, rev: 0, saved_at: None, warnings: Vec::new() };
    let mut current = cx.store().get("macros").unwrap_or_else(empty);

    let mut flow = Value::Object(std::mem::take(&mut args.flow));
    with_pictures(&mut flow, &current.value)?;
    let (flow, warnings) = validate::parse(&flow).map_err(|issues| {
        ToolError::new(Code::ValidationFailed, short(&validate::summary(&issues))).with("issues", serde_json::to_value(&issues).unwrap_or(Value::Null))
    })?;
    let change = Change { args: &args, flow: serde_json::to_value(&flow).map_err(|_| ToolError::internal())? };
    let new_id = format!("tab-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);

    for _ in 0..TRIES {
        let (library, tab) = apply(&current.value, &change, &new_id, now_ms())?;
        match cx.store().put_reversible("macros", library, current.rev) {
            Ok(rev) => {
                return Ok(CallToolResult::structured(json!({
                    "macroId": tab["id"], "name": tab["name"], "created": args.macro_id.is_none(), "updatedAt": tab["updatedAt"],
                    "targetIds": tab["targetIds"], "resumeOnRestart": tab.get("resumeOnRestart") == Some(&json!(true)), "libraryRevision": rev,
                    // The version Versions (or list_macro_revisions) goes back to.
                    "previousRevision": (current.rev > 0).then_some(current.rev),
                    "warnings": warnings,
                })));
            }
            Err(PutError::Conflict(newer)) => current = newer,
            Err(PutError::TooLarge) => return Err(ToolError::invalid("the macro library would get too large: use fewer or smaller pictures")),
            Err(PutError::Io(why)) => return Err(ToolError::new(Code::Unavailable, short(&why))),
            Err(PutError::UnknownName) => return Err(ToolError::internal()),
        }
    }
    Err(ToolError::new(Code::Conflict, "The macro library is being changed by somebody else. Try again."))
}

/* ------------------------------ installing ------------------------------ */

async fn install(cx: &Context, caller: &Caller, args: InstallArgs) -> ToolResult {
    cx.admin(caller, "mcp install_apk")?;
    let device = cx.online_phone(caller, &args.device_id, Level::Admin, "mcp install_apk").await?;
    if !args.file.starts_with(APK_FOLDER) {
        return Err(ToolError::invalid("the file has to be in the Files folder's APKs, such as APKs/game.apk"));
    }
    // An install replaces the app under a running macro.
    if cx.runs.device_busy(&device.id) {
        return Err(super::control::busy(&device));
    }
    cx.throttle(caller, "mcp-install", 6)?;
    let (root, file, max) = (cx.files_root(), args.file, caller.settings.limits.max_file_bytes);
    let (name, bytes) = super::files::blocking(move || super::files::read_for_push(&root, &file, max)).await?;
    crate::api::validate_apk_upload(&name, &bytes).map_err(ToolError::invalid)?;
    let size = bytes.len();
    let done = cx
        .state
        .handle_install(ControlMode::Selected, std::slice::from_ref(&device.id), &name, &bytes)
        .await
        .map_err(|why| ToolError::new(Code::Unavailable, short(&why)))?;
    crate::events::record_install(&name, &done.targets);
    match done.targets.into_iter().next() {
        Some(target) if target.inject != InjectStatus::Error => {
            Ok(CallToolResult::structured(json!({ "ok": true, "deviceId": device.id, "file": name, "bytes": size, "output": target.detail.map(|d| short(&d)) })))
        }
        target => Err(ToolError::new(Code::Unavailable, short(&target.and_then(|t| t.detail).unwrap_or_else(|| "the phone did not install it".into())))),
    }
}

#[tool_router(router = authoring_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Install an APK that is in ADBoard's Files folder, under APKs, on one phone. An installed version is updated. Needs a Global Admin."
    )]
    async fn install_apk(&self, Parameters(args): Parameters<InstallArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { install(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(
        description = "Save a flow as a new macro, or change an existing flow macro. The flow is checked first and refused with its errors; the library's earlier version is kept. Read the macro with get_macro before changing it and send the whole flow back: pictures stay as their kept:… name. Nothing is started. resumeOnRestart makes it start again after ADBoard was restarted. Needs a Global Admin."
    )]
    async fn save_macro(&self, Parameters(args): Parameters<SaveMacroArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { save(&self.cx, &caller(&context)?, args).await }.await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(image: &str) -> Value {
        json!({ "schema": 2, "steps": [
            { "id": "a", "template": { "image": image } },
            { "id": "b", "rules": [{ "template": { "image": "ANOTHERPICTURE" } }, { "match": { "texts": ["x"] } }] },
        ] })
    }

    #[test]
    fn pictures_stay_here_and_come_back_by_name() {
        let library = json!({ "tabs": [{ "id": "old" }, { "id": "t", "flow": flow("AAAA") }] });
        let sent = without_pictures(library["tabs"][1].clone());
        let text = sent.to_string();
        assert!(!text.contains("AAAA") && !text.contains("ANOTHERPICTURE") && text.matches(KEPT).count() == 2, "{text}");
        let mut back = sent["flow"].clone();
        with_pictures(&mut back, &library).unwrap();
        assert_eq!(back, library["tabs"][1]["flow"]);
        // A picture nobody saved, and one the client brought itself.
        let mut strange = flow("kept:0000000000000000");
        assert_eq!(with_pictures(&mut strange, &library).unwrap_err().code, Code::InvalidArgs);
        let mut own = flow("BBBB");
        with_pictures(&mut own, &Value::Null).unwrap();
        assert_eq!(own, flow("BBBB"));
    }

    #[test]
    fn names_are_cleaned_and_never_shared() {
        let tabs = [json!({ "id": "a", "name": "Farm" }), json!({ "id": "b", "name": "farm 2" })];
        assert_eq!(free_name("FARM", &tabs, None), "FARM 3");
        assert_eq!(free_name("Farm", &tabs, Some("a")), "Farm", "its own name is not in the way");
        assert_eq!(free_name("Farm", &tabs, Some("b")), "Farm 2");
        assert_eq!(clean_name("  a \n b ").unwrap(), "a b");
        assert_eq!(clean_name(&"x".repeat(99)).unwrap().len(), MAX_NAME);
        assert!(clean_name(" \n ").is_err());
    }
}
