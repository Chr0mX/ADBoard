//! What every tool says about itself: its annotations and the shape of its answer, in one table so they can be read
//! side by side. Annotations are hints for a client. Nothing here decides what a caller may do: every tool checks
//! that itself.
//!
//! The answer types below only describe what the tools build; `mcp::tests` checks each answer a test gets against the
//! schema its tool advertises.

use super::Server;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::schema_for_output;
use rmcp::model::{JsonObject, ToolAnnotations};
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// Read only, destructive, idempotent, open world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hints(pub bool, pub bool, pub bool, pub bool);

/// Only looks.
const LOOK: Hints = Hints(true, false, true, false);
/// Puts input into apps: anything can follow, also outside the phone, and doing it twice does it twice.
const INPUT: Hints = Hints(false, true, false, true);
/// Replaces or removes something.
const REPLACE: Hints = Hints(false, true, false, false);
/// Removes something; asking again changes nothing more.
const REMOVE: Hints = Hints(false, true, true, false);
/// Adds something new each time, takes nothing away.
const ADD: Hints = Hints(false, false, false, false);
/// Sets a state; asking again changes nothing more, and nothing is lost.
const SET: Hints = Hints(false, false, true, false);

/* ------------------------------ parts of answers ------------------------------ */

macro_rules! answer {
    ($($(#[$meta:meta])* struct $name:ident { $($(#[$field_meta:meta])* $field:ident: $type:ty),* $(,)? })*) => {$(
        $(#[$meta])*
        #[derive(Serialize, JsonSchema)]
        #[schemars(crate = "rmcp::schemars")]
        #[serde(rename_all = "camelCase")]
        #[allow(dead_code)]
        struct $name { $($(#[$field_meta])* $field: $type),* }
    )*};
}

type Object = Map<String, Value>;

answer! {
    struct Area { x: f64, y: f64, width: f64, height: f64 }
    struct Spot { x: f64, y: f64 }
    struct Node { text: String, content_desc: String, resource_id: String, class: String, clickable: bool, enabled: bool, bounds: Area, depth: u32 }
    struct Element { index: usize, text: String, content_desc: String, resource_id: String, class: String, clickable: bool, enabled: bool, bounds: Area, depth: u32, center: Spot }
    struct FoundText { text: String, value: String, similarity: f64, confidence: Option<f64>, #[serde(rename = "box")] area: Area, center: Spot, line: usize }
    struct FoundPicture { score: f64, #[serde(rename = "box")] area: Area, center: Spot }
    struct ReadLine { text: String, #[serde(rename = "box")] area: Area, confidence: Option<f64> }
    struct LineMatch { text: String, value: String, #[serde(rename = "box")] area: Area, line: usize }
    struct Package { package: String, version_name: Option<String>, version_code: Option<String>, enabled: bool, system: bool }
    struct Permission { name: String, granted: bool }
    struct Host { host_id: String, name: String, os: String, status: String, device_count: usize, local: bool, last_seen_ms: Option<u64>, link: Option<Object>, capabilities: Option<Object> }
    struct Follower { device_id: String, name: String, state: String, done: u64, reason: Option<String>, waited_ms: u64, unchecked: u64, paused_at_step: Option<u64> }
    struct Session { id: String, mine: bool, leader_id: String, leader_name: String, steps: u64, timeout_secs: u64, similarity: f64, followers: Vec<Follower> }
    struct QueueItem { id: String, macro_id: String, name: Option<Value>, state: Option<Value> }
    struct PhoneEntry { name: String, kind: String, size: Option<u64>, mtime: Option<i64>, permissions: Option<String> }
    struct FileEntry { name: String, path: String, dir: bool, size: u64 }
    struct MacroSummary { id: Option<Value>, name: Option<Value>, kind: String, format: Value, steps: usize, resume_on_restart: bool, target_ids: Value }
    struct Revision { rev: u64, saved_at: u64, items: usize }
    struct Crash { at: u64, last_at: Option<u64>, times: u64, device_id: Option<String>, device_name: Option<String>, package_name: String, native: bool, trace_hidden: bool, trace: Option<String> }
    struct Schedule { id: Option<Value>, kind: Option<Value>, enabled: Option<Value>, at: Option<Value>, every_minutes: Option<Value>, cron: Option<Value>, event: Option<Value>, last_run_at: Option<Value>, last_result: Option<Value>, target: Object, next_run_at: Option<u64>, webhook: bool }
    struct Assignment { device_id: String, device_name: Option<String>, macro_id: String, macro_name: Option<Value> }
    struct Hook { schedule_id: String, schedule_exists: bool, enabled: bool, macro_id: Option<String> }
    struct Counts { total: usize, online: usize }
    struct Referenced { queue_items: usize, schedules: usize }

    /* ------------------------------ answers ------------------------------ */

    struct Devices { devices: Vec<Object> }
    struct OneDevice { device: Object, screen: Object, stream: Object }
    struct Screenshot { device_id: String, width: u32, height: u32, screen_width: u32, screen_height: u32, captured_at: u64 }
    struct ScreenText { device_id: String, width: u32, height: u32, lines: Vec<ReadLine>, matches: Option<Vec<LineMatch>>, ms: u64, cached: bool }
    struct Macros { revision: u64, macros: Vec<MacroSummary> }
    struct OneMacro { r#macro: Object }
    struct Runs { runs: Vec<Object>, paused: Vec<String> }
    struct Checked { valid: bool, issues: Vec<Object> }
    struct Revisions { revisions: Vec<Revision> }
    struct Events { events: Vec<Object>, total: usize }
    struct Crashes { crashes: Vec<Crash>, total: usize }
    struct Logcat { device_id: String, lines: Vec<String>, captured_at: u64 }
    struct Touched { ok: bool, device_id: String, action: String, simulated: Option<bool>, mirrored_step: Option<u64> }
    struct Started { dry_run: bool, run: Option<Object> }
    struct Stopped { stopped: bool, device_id: String }
    struct TappedText { ok: bool, device_id: String, action: String, matched: Option<String>, similarity: Option<f64>, confidence: Option<f64>, #[serde(rename = "box")] area: Option<Area>, point: Option<Spot>, frame_age_ms: Option<u64>, simulated: Option<bool>, mirrored_step: Option<u64> }
    struct TappedElement { ok: bool, device_id: String, action: String, element: Element, point: Spot, total: usize, simulated: Option<bool>, mirrored_step: Option<u64> }
    struct Gestured { ok: bool, device_id: String, action: String, fingers: usize, simulated: Option<bool>, mirrored_step: Option<u64> }
    struct Hierarchy { device_id: String, screen_width: u32, screen_height: u32, captured_at_ms: u64, total: usize, returned: usize, truncated: bool, nodes: Vec<Node> }
    struct Elements { device_id: String, captured_at_ms: u64, total: usize, matches: Vec<Element>, waited_ms: Option<u64>, reads: Option<u32> }
    struct Located { device_id: String, width: u32, height: u32, captured_at_ms: u64, total: usize, matches: Vec<FoundText>, waited_ms: Option<u64>, reads: Option<u32> }
    struct Gone { device_id: String, gone: bool, captured_at_ms: u64, waited_ms: u64, reads: u32 }
    struct Pictures { device_id: String, screen_width: u32, screen_height: u32, captured_at_ms: u64, matches: Vec<FoundPicture>, best_only: Option<bool> }
    struct Packages { device_id: String, total: usize, offset: usize, returned: usize, packages: Vec<Package>, next_offset: Option<usize> }
    struct AppControls { device_id: String, package: String, uid: Option<u32>, version_name: Option<String>, version_code: Option<String>, target_sdk: Option<u32>, installed: bool, suspended: bool, disabled: bool, system: bool, permissions: Vec<Permission>, ops: std::collections::BTreeMap<String, String>, bucket: Option<String>, battery_exempt: Option<String>, network_allowed: Option<bool> }
    struct AppChanged { ok: bool, device_id: String, package_name: String, result: String, kept_data: Option<bool>, simulated: Option<bool> }
    struct ShellRan { ok: bool, device_id: String, output: String, truncated: bool }
    struct WallpaperSet { ok: bool, device_id: String, screen: String, wallpaper_id: Option<u64>, simulated: bool }
    struct Models { phones: Vec<Object> }
    struct DeviceInformation { device_id: String, name: String, model: String, serial: String, host: String, online: bool, offline: bool, stale: bool, last_seen_ms: Option<u64>, info: Object, error: Option<String> }
    struct Paused { paused: bool, device_id: Option<String>, tab_id: Option<String> }
    struct Resumed { resumed: bool, device_id: Option<String>, tab_id: Option<String> }
    struct Deleted { deleted: bool, macro_id: String, name: Option<Value>, stopped_run: bool, library_revision: u64, previous_revision: u64, referenced_by: Referenced }
    struct RolledBack { macro_id: String, name: Option<Value>, restored_from: u64, recreated: bool, updated_at: u64, library_revision: u64, previous_revision: u64 }
    struct Schedules { schedules: Vec<Schedule> }
    struct CronTimes { expression: String, next: Vec<u64>, utc_offset_minutes: i64 }
    struct Converted { macro_id: String, saved: bool, flow: Object, warnings: Option<Vec<Value>> }
    struct Assignments { assignments: Vec<Assignment> }
    struct Assigned { device_id: String, macro_id: Option<String>, previous_macro_id: Option<String> }
    struct Hooks { hooks: Vec<Hook> }
    struct Queue { items: Vec<QueueItem>, running: bool, index: usize, stopped: Option<bool> }
    struct Sessions { sessions: Vec<Session> }
    struct OneSession { session: Session }
    struct SessionEnded { stopped: bool, session_id: String }
    struct FileList { entries: Vec<FileEntry>, total: usize }
    struct FileRange { path: String, total_bytes: u64, offset: u64, bytes_read: u64, eof: bool, sha256: String, encoding: String, content: String }
    struct FileDeleted { deleted: bool, path: String }
    struct FileRenamed { path: String, new_path: String, replaced: bool }
    struct PhoneFiles { device_id: String, path: String, total: usize, offset: usize, returned: usize, truncated: bool, entries: Vec<PhoneEntry> }
    struct Pushed { ok: bool, device_id: String, bytes: usize, output: Option<String> }
    struct Pulled { ok: bool, device_id: String, file: String, bytes: u64 }
    struct Installed { ok: bool, device_id: String, file: String, bytes: usize, output: Option<String> }
    struct Saved { macro_id: String, name: String, created: bool, updated_at: u64, target_ids: Value, resume_on_restart: bool, library_revision: u64, previous_revision: Option<u64>, warnings: Vec<Value> }
    // As a task it answers when the recording has ended, with the last three too.
    struct RecordingStarted { recording_id: String, device_id: String, started_at_ms: u64, max_duration_secs: u64, phone_path: Option<String>, path: Option<String>, simulated: Option<bool>, stopped: Option<bool>, duration_ms: Option<u64>, bytes: Option<u64> }
    struct RecordingStopped { device_id: String, stopped: bool, recording_id: Option<String>, path: Option<String>, duration_ms: Option<u64>, bytes: Option<u64>, phone_path: Option<String>, started_elsewhere: Option<bool>, simulated: Option<bool> }
    struct Hosts { hosts: Vec<Host> }
    struct Health { version: String, role: String, uptime_secs: u64, memory_bytes: Option<u64>, adb: String, scrcpy: String, phones: Counts, streams: Object, h265_conversions: Object, web_sockets: Object, controller_link: Option<Object>, text_reading: Object, queue: Object, alerts: Object }
    struct Rules { enabled: bool, rules: Vec<Object>, status: Object, triggers: Vec<String>, scripts: Vec<Object>, limits: Object, ran_last_hour: u64, stopped_by_limit: u64 }
}

/// May this property be `null`, or anything at all?
fn nullable(schema: &Value) -> bool {
    match schema {
        Value::Bool(any) => *any,
        Value::Object(rules) => {
            let null = |v: &Value| v.as_str() == Some("null");
            rules.get("type").is_some_and(|t| null(t) || t.as_array().is_some_and(|all| all.iter().any(null)))
                || rules.get("anyOf").and_then(Value::as_array).is_some_and(|all| all.iter().any(nullable))
        }
        _ => false,
    }
}

/// `schemars` requires every field that is always written, `null` or not. A tool leaves an empty one out as often as
/// not, so only what cannot be `null` is required.
fn relax(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            let optional: Vec<String> = map
                .get("properties")
                .and_then(Value::as_object)
                .map(|all| all.iter().filter(|(_, s)| nullable(s)).map(|(name, _)| name.clone()).collect())
                .unwrap_or_default();
            if let Some(Value::Array(required)) = map.get_mut("required") {
                required.retain(|name| !optional.iter().any(|o| name.as_str() == Some(o)));
            }
            map.values_mut().for_each(relax);
        }
        Value::Array(list) => list.iter_mut().for_each(relax),
        _ => {}
    }
}

/// The schema of `T`, or of the error object a failed call answers with: a client checks either against it.
fn or_error<T: JsonSchema + std::any::Any>() -> Arc<JsonObject> {
    let mut whole = Value::Object((*schema_for_output::<T>()).clone());
    relax(&mut whole);
    let Value::Object(mut schema) = whole else { return Arc::default() };
    let required = schema.remove("required").unwrap_or_else(|| json!([]));
    schema.insert("type".into(), json!("object"));
    let properties = schema.entry("properties").or_insert_with(|| json!({}));
    let failed = json!({
        "type": "object",
        "properties": { "code": { "type": "string" }, "message": { "type": "string" } },
        "required": ["code", "message"],
    });
    // An answer may have an `error` of its own (a phone that could not be read).
    properties["error"] = match properties.get("error") {
        Some(own) => json!({ "anyOf": [own, failed] }),
        None => failed,
    };
    schema.insert("anyOf".into(), json!([{ "required": required }, { "required": ["error"] }]));
    Arc::new(schema)
}

type Entry = (Hints, fn() -> Arc<JsonObject>);

/// The entry of one tool.
pub fn entry(tool: &str) -> Option<Entry> {
    fn of<T: JsonSchema + std::any::Any>(hints: Hints) -> Option<Entry> {
        Some((hints, or_error::<T>))
    }
    match tool {
        "list_devices" => of::<Devices>(LOOK),
        "get_device" => of::<OneDevice>(LOOK),
        "get_device_info" => of::<DeviceInformation>(LOOK),
        "screenshot" => of::<Screenshot>(LOOK),
        "read_screen" => of::<ScreenText>(LOOK),
        "list_macros" => of::<Macros>(LOOK),
        "get_macro" => of::<OneMacro>(LOOK),
        "get_runs" => of::<Runs>(LOOK),
        "validate_flow" => of::<Checked>(LOOK),
        "list_macro_revisions" => of::<Revisions>(LOOK),
        "get_events" => of::<Events>(LOOK),
        "get_crashes" => of::<Crashes>(LOOK),
        "get_logcat" => of::<Logcat>(LOOK),

        "tap" | "long_press" | "swipe" | "type_text" | "press_key" | "open_app" => of::<Touched>(INPUT),
        "tap_text" => of::<TappedText>(INPUT),
        "tap_element" => of::<TappedElement>(INPUT),
        "gesture" => of::<Gestured>(INPUT),
        "start_macro" => of::<Started>(INPUT),
        "stop_run" => of::<Stopped>(SET),
        "pause_run" => of::<Paused>(SET),
        "resume_run" => of::<Resumed>(SET),

        "dump_ui_hierarchy" => of::<Hierarchy>(LOOK),
        "find_elements" | "wait_for_element" => of::<Elements>(LOOK),
        "locate_text" | "wait_for_text" => of::<Located>(LOOK),
        "wait_until_gone" => of::<Gone>(LOOK),
        "match_template" => of::<Pictures>(LOOK),

        // Anything the shell can do.
        "run_shell" => of::<ShellRan>(INPUT),
        // The old wallpaper is gone; setting the same one again changes nothing.
        "set_wallpaper" => of::<WallpaperSet>(REMOVE),
        "find_model" => of::<Models>(LOOK),
        "list_packages" => of::<Packages>(LOOK),
        "get_app_controls" => of::<AppControls>(LOOK),
        "force_stop_app" | "clear_app_data" | "uninstall_apk" => of::<AppChanged>(REMOVE),
        "set_app_controls" => of::<AppChanged>(REMOVE),

        "delete_macro" => of::<Deleted>(REMOVE),
        "rollback_macro" => of::<RolledBack>(REPLACE),
        "save_macro" => of::<Saved>(REPLACE),
        "list_schedules" => of::<Schedules>(LOOK),
        "check_cron" => of::<CronTimes>(LOOK),
        "convert_macro_to_flow" => of::<Converted>(LOOK),
        "list_macro_assignments" => of::<Assignments>(LOOK),
        // The phone's earlier choice is gone.
        "set_macro_assignment" => of::<Assigned>(REMOVE),
        "list_macro_hooks" => of::<Hooks>(LOOK),
        // It can start every macro in the queue, and clear it.
        "manage_macro_queue" => of::<Queue>(INPUT),

        "get_follow_sessions" => of::<Sessions>(LOOK),
        // From now on input goes to several phones.
        "start_follow" => of::<OneSession>(Hints(false, false, false, true)),
        "stop_follow" => of::<SessionEnded>(SET),
        "resolve_follow_pause" => of::<OneSession>(INPUT),

        "list_files" => of::<FileList>(LOOK),
        "read_file" => of::<FileRange>(LOOK),
        "list_device_files" => of::<PhoneFiles>(LOOK),
        "delete_file" => of::<FileDeleted>(REMOVE),
        "rename_file" => of::<FileRenamed>(REPLACE),
        // It can be told to overwrite a file on the phone.
        "push_file" => of::<Pushed>(REPLACE),
        // It never overwrites.
        "pull_file" => of::<Pulled>(ADD),
        "install_apk" => of::<Installed>(REPLACE),

        "start_recording" => of::<RecordingStarted>(ADD),
        "stop_recording" => of::<RecordingStopped>(SET),

        "list_hosts" => of::<Hosts>(LOOK),
        "get_host_health" => of::<Health>(LOOK),
        "get_auto_rules" => of::<Rules>(LOOK),
        _ => None,
    }
}

/// Give every tool its annotations and output schema.
pub fn apply(tools: &mut ToolRouter<Server>) {
    for (name, route) in tools.map.iter_mut() {
        // A tool without an entry stays bare; a test refuses that.
        let Some((Hints(read_only, destructive, idempotent, open_world), schema)) = entry(name) else { continue };
        route.attr.annotations = Some(ToolAnnotations::new().read_only(read_only).destructive(destructive).idempotent(idempotent).open_world(open_world));
        route.attr.output_schema = Some(schema());
    }
}
