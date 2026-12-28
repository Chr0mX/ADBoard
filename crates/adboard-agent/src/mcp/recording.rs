//! Screen recordings into the Files folder's `Recordings/<serial>/`. The video never travels through MCP: the answer
//! names the file. A recording is stopped by `stop_recording`, or by itself after its longest time, so one that is
//! forgotten cannot fill a disk.
//!
//! The recorder is the device command path's (`recordStart`/`recordStop`), and which phones are being recorded is kept
//! there too ([`crate::screen_recording`]), so scripts and MCP see the same. A `recordingId` belongs to the account
//! that started the recording.

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{caller, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::device_ops::sh_quote;
use crate::screen_recording::ANDROID_LIMIT_SECS;
use adboard_protocol::{Device, Platform};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::task_manager::TaskContext;
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const DEFAULT_SECS: u64 = 60;
pub const MAX_SECS: u64 = 600;
/// Recordings this server keeps track of at once, finished ones included.
const MAX_HANDLES: usize = 32;
/// A finished recording's handle answers this long.
const KEEP_DONE: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRecordingArgs {
    pub device_id: String,
    /// When it stops by itself, 1 to 600; 60 when left out. Android's recorder itself stops after 180.
    pub max_duration_secs: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopRecordingArgs {
    /// From start_recording. Give this or deviceId.
    pub recording_id: Option<String>,
    /// Stop what is recording this phone.
    pub device_id: Option<String>,
}

/// What became of a recording.
#[derive(Debug, Clone)]
pub struct Saved {
    path: String,
    bytes: u64,
    duration_ms: u64,
}

pub type Outcome = Result<Saved, ToolError>;

struct Handle {
    id: String,
    owner: String,
    device: Device,
    started: Instant,
    started_ms: u64,
    max: Duration,
    simulated: bool,
    /// Where the video is while it is being made.
    location: String,
    on_phone: bool,
    /// One stop at a time.
    stopping: tokio::sync::Mutex<()>,
    done: watch::Sender<Option<(Instant, Outcome)>>,
}

impl Handle {
    fn outcome(&self) -> Option<Outcome> {
        self.done.borrow().as_ref().map(|(_, o)| o.clone())
    }
}

/// The recordings started through this server.
#[derive(Default)]
pub struct Handles(Mutex<HashMap<String, Arc<Handle>>>);

impl Handles {
    fn all(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Handle>>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, h| h.done.borrow().as_ref().is_none_or(|(at, _)| at.elapsed() < KEEP_DONE));
        all
    }

    fn add(&self, handle: Arc<Handle>) -> Result<(), ToolError> {
        let mut all = self.all();
        while all.len() >= MAX_HANDLES {
            let oldest = all.values().filter_map(|h| h.done.borrow().as_ref().map(|(at, _)| (*at, h.id.clone()))).min();
            let Some((_, id)) = oldest else { return Err(ToolError::new(Code::RateLimited, "Too many recordings are running.")) };
            all.remove(&id);
        }
        all.insert(handle.id.clone(), handle);
        Ok(())
    }

    /// The running recording of this phone that `owner` started here.
    fn running(&self, owner: &str, device_id: &str) -> Option<Arc<Handle>> {
        self.all().values().find(|h| h.owner == owner && h.device.id == device_id && h.outcome().is_none()).cloned()
    }
}

fn saved_json(handle: &Handle, saved: &Saved) -> Value {
    let mut value = json!({
        "recordingId": handle.id,
        "deviceId": handle.device.id,
        "stopped": true,
        "path": saved.path,
        "durationMs": saved.duration_ms,
        "bytes": saved.bytes,
    });
    if handle.simulated {
        value["simulated"] = json!(true);
    }
    value
}

/// Wait until the phone's recorder has written its file, at most ten seconds.
async fn recorder_gone(adb: &Path, serial: &str) {
    let args = ["-s", serial, "shell", "pidof screenrecord; true"].map(String::from);
    for _ in 0..40 {
        match crate::device_ops::adb_text(adb, &args).await {
            Ok(out) if !out.trim().is_empty() => tokio::time::sleep(Duration::from_millis(250)).await,
            _ => break,
        }
    }
}

/// Make `name` a new file in `Recordings/<serial>/`; gives its path inside Files and on this computer.
fn place(root: &Path, serial: &str, name: &str) -> Result<(String, PathBuf), ToolError> {
    // A serial can hold `:` (a phone over the network), which not every system takes in a name.
    let folder: String = serial.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let folder = format!("Recordings/{}", if folder.trim_matches('.').is_empty() { "phone" } else { &folder });
    let dir = crate::device_ops::host_path(root, &folder).map_err(|_| ToolError::internal())?;
    std::fs::create_dir_all(&dir).map_err(|_| ToolError::new(Code::Unavailable, "The Recordings folder cannot be made."))?;
    for n in 1..100 {
        let candidate = if n == 1 { name.to_string() } else { crate::device_ops::numbered_name(name, n) };
        if !dir.join(&candidate).exists() {
            return Ok((format!("{folder}/{candidate}"), dir.join(candidate)));
        }
    }
    Err(ToolError::new(Code::Unavailable, "Too many files with that name."))
}

/// The video, brought into the Files folder.
async fn collect(cx: &Context, handle: &Handle, duration_ms: u64) -> Outcome {
    let root = cx.files_root();
    let unavailable = |why: String| ToolError::new(Code::Unavailable, format!("The recording could not be saved: {}", short(&why)));
    if handle.simulated && handle.on_phone {
        // The mock fleet has no screen to record: a stand-in file, so what follows can be tried.
        let (path, file) = place(&root, &handle.device.serial, &format!("adboard-{}.mp4", handle.started_ms))?;
        std::fs::write(&file, b"mock recording").map_err(|e| unavailable(e.to_string()))?;
        return Ok(Saved { path, bytes: 14, duration_ms });
    }
    if !handle.on_phone {
        // An iPhone is recorded on this computer: the file is already in Files.
        let file = root.join(&handle.location);
        let bytes = std::fs::metadata(&file).map(|m| m.len()).map_err(|_| unavailable("there is no file (no picture arrived)".into()))?;
        return Ok(Saved { path: handle.location.clone(), bytes, duration_ms });
    }
    let adb = cx.state.inner.adb_path.clone().ok_or_else(|| unavailable("adb is not available".into()))?;
    recorder_gone(&adb, &handle.device.serial).await;
    let (name, staged) = cx.state.pull_file(&handle.device.id, &handle.location).await.map_err(unavailable)?;
    let (path, file) = place(&root, &handle.device.serial, &name)?;
    if std::fs::rename(staged.path(), &file).is_err() {
        std::fs::copy(staged.path(), &file).map_err(|e| unavailable(e.to_string()))?;
    }
    let bytes = std::fs::metadata(&file).map_err(|e| unavailable(e.to_string()))?.len();
    if bytes == 0 {
        let _ = std::fs::remove_file(&file);
        return Err(unavailable("the video is empty".into()));
    }
    // It is here now: the phone's copy goes.
    let remove = ["-s", &handle.device.serial, "shell", &format!("rm -f {}", sh_quote(&handle.location))].map(String::from);
    let _ = crate::device_ops::adb_text(&adb, &remove).await;
    Ok(Saved { path, bytes, duration_ms })
}

/// Stop the recorder and save the video, once; later calls get the same answer.
async fn finish(cx: &Context, handle: &Handle) -> Outcome {
    let _one = handle.stopping.lock().await;
    if let Some(outcome) = handle.outcome() {
        return outcome;
    }
    let duration_ms = handle.started.elapsed().min(handle.max).as_millis() as u64;
    // Not an error when the recorder had ended by itself (its time, or a stop from somewhere else).
    let _ = super::apps::command(cx, &handle.device, "recordStop", None, None, true).await;
    let outcome = collect(cx, handle, duration_ms).await;
    handle.done.send_replace(Some((Instant::now(), outcome.clone())));
    outcome
}

/// What a call to `start_recording` begins.
pub(super) struct Started {
    handle: Arc<Handle>,
}

impl Started {
    pub(super) fn value(&self) -> Value {
        let handle = &self.handle;
        let mut value = json!({
            "recordingId": handle.id,
            "deviceId": handle.device.id,
            "startedAtMs": handle.started_ms,
            "maxDurationSecs": handle.max.as_secs(),
        });
        // Android writes on the phone until it is stopped; an iPhone straight into Files.
        value[if handle.on_phone { "phonePath" } else { "path" }] = json!(handle.location);
        if handle.simulated {
            value["simulated"] = json!(true);
        }
        value
    }

    /// Wait until it has ended and been saved, however that happens.
    pub(super) async fn ended(&self) -> Result<Value, ToolError> {
        let mut done = self.handle.done.subscribe();
        let outcome = done.wait_for(|o| o.is_some()).await.map_err(|_| ToolError::internal())?.clone();
        let (_, outcome) = outcome.ok_or_else(ToolError::internal)?;
        outcome.map(|saved| saved_json(&self.handle, &saved))
    }

    /// Stop it now (a cancelled task).
    pub(super) async fn stop(&self, cx: &Context) {
        let _ = finish(cx, &self.handle).await;
    }
}

/// `start_recording` as a task: it lasts until the recording has ended and been saved, and cancelling it stops the
/// recording. The answer has what `start_recording` says and what `stop_recording` would. `None`: cancelled.
pub(super) async fn as_task(cx: &Context, caller: &Caller, request: &CallToolRequestParams, task: &TaskContext) -> Option<CallToolResult> {
    let args = Value::Object(request.arguments.clone().unwrap_or_default());
    let args = match serde_json::from_value::<StartRecordingArgs>(args) {
        Ok(args) => args,
        Err(error) => return Some(ToolError::invalid(short(&error.to_string())).into_result()),
    };
    let started = match begin(cx, caller, args).await {
        Ok(started) => started,
        Err(error) => return Some(error.into_result()),
    };
    let mut value = started.value();
    task.set_status_message(format!("recording {}", started.handle.id));
    tokio::select! {
        ended = started.ended() => Some(match ended {
            Ok(saved) => {
                if let (Some(all), Value::Object(saved)) = (value.as_object_mut(), saved) {
                    all.extend(saved);
                }
                CallToolResult::structured(value)
            }
            Err(error) => error.into_result(),
        }),
        _ = task.cancelled() => {
            started.stop(cx).await;
            None
        }
    }
}

pub(super) async fn begin(cx: &Context, caller: &Caller, args: StartRecordingArgs) -> Result<Started, ToolError> {
    let device = cx.online_phone(caller, &args.device_id, Level::Control, "mcp start_recording").await?;
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(ToolError::new(Code::Unavailable, crate::virtual_display::NO_PICTURE));
    }
    if !cx.state.local_serial_set().await.contains(&device.serial) {
        return Err(ToolError::new(Code::Unavailable, "A phone on another computer is recorded there: its video cannot be brought here."));
    }
    let wanted = args.max_duration_secs.unwrap_or(DEFAULT_SECS);
    if wanted == 0 || wanted > MAX_SECS {
        return Err(ToolError::invalid("maxDurationSecs is 1 to 600"));
    }
    if cx.state.inner.recordings.active(&device.id).is_some() {
        return Err(ToolError::new(Code::Conflict, "This phone is being recorded already."));
    }
    cx.throttle(caller, &format!("mcp-record:{}", device.id), 6)?;
    let max = Duration::from_secs(if device.platform == Platform::Ios { wanted } else { wanted.min(ANDROID_LIMIT_SECS) });
    super::apps::command(cx, &device, "recordStart", None, None, true).await?;
    let noted = cx.state.inner.recordings.active(&device.id).ok_or_else(|| ToolError::new(Code::Unavailable, "The recording did not start."))?;
    let handle = Arc::new(Handle {
        id: format!("rec-{}", uuid::Uuid::new_v4().simple()),
        owner: caller.ctx(&cx.auth).owner_key(),
        started: Instant::now(),
        started_ms: noted.started_ms,
        max,
        simulated: cx.state.inner.adb_path.is_none(),
        location: noted.location,
        on_phone: noted.on_phone,
        device,
        stopping: tokio::sync::Mutex::new(()),
        done: watch::Sender::new(None),
    });
    if let Err(error) = cx.recordings.add(Arc::clone(&handle)) {
        let _ = super::apps::command(cx, &handle.device, "recordStop", None, None, true).await;
        return Err(error);
    }
    // Stops and saves by itself after its longest time.
    let (cx, timed) = (cx.clone(), Arc::clone(&handle));
    tokio::spawn(async move {
        let mut done = timed.done.subscribe();
        tokio::select! {
            _ = tokio::time::sleep(timed.max) => {
                let _ = finish(&cx, &timed).await;
            }
            // The value is dropped at once: it cannot cross an await.
            _ = async { done.wait_for(|o| o.is_some()).await.map(drop) } => {}
        }
    });
    Ok(Started { handle })
}

async fn stop(cx: &Context, caller: &Caller, args: StopRecordingArgs) -> ToolResult {
    let owner = caller.ctx(&cx.auth).owner_key();
    let handle = match (args.recording_id, args.device_id) {
        (Some(id), None) => {
            // Somebody else's recording answers like none at all, a Global Admin too.
            let handle = cx.recordings.all().get(&id).filter(|h| h.owner == owner).cloned().ok_or_else(|| ToolError::not_found("No such recording."))?;
            cx.phone(caller, &handle.device.id, Level::Control, "mcp stop_recording").await?;
            handle
        }
        (None, Some(device_id)) => {
            let device = cx.phone(caller, &device_id, Level::Control, "mcp stop_recording").await?;
            match cx.recordings.running(&owner, &device.id) {
                Some(handle) => handle,
                None => return stop_elsewhere(cx, &device).await,
            }
        }
        _ => return Err(ToolError::invalid("give recordingId or deviceId, one of the two")),
    };
    let saved = finish(cx, &handle).await?;
    Ok(CallToolResult::structured(saved_json(&handle, &saved)))
}

/// A recording a script or another account started: it is stopped, and its video stays where the recorder put it.
async fn stop_elsewhere(cx: &Context, device: &Device) -> ToolResult {
    let noted = cx.state.inner.recordings.active(&device.id).ok_or_else(|| ToolError::new(Code::ValidationFailed, "This phone is not being recorded."))?;
    super::apps::command(cx, device, "recordStop", None, None, true).await?;
    let mut value = json!({ "deviceId": device.id, "stopped": true, "startedElsewhere": true });
    value[if noted.on_phone { "phonePath" } else { "path" }] = json!(noted.location);
    Ok(CallToolResult::structured(value))
}

#[tool_router(router = recording_tools, vis = "pub(super)")]
impl Server {
    #[tool(description = "Record a phone's screen into the Files folder's Recordings. Stops by itself after maxDurationSecs. Follow with stop_recording.")]
    async fn start_recording(&self, Parameters(args): Parameters<StartRecordingArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { begin(&self.cx, &caller(&context)?, args).await.map(|s| CallToolResult::structured(s.value())) }.await)
    }

    #[tool(description = "Stop a screen recording and get the saved file's path, length and size.")]
    async fn stop_recording(&self, Parameters(args): Parameters<StopRecordingArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { stop(&self.cx, &caller(&context)?, args).await }.await)
    }
}
