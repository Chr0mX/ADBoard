//! Plays a saved Shell Automation script on one phone, without a browser.
//!
//! The Shell Automation page plays scripts itself (`src/lib/desk/run-macro.ts`) and stops when it is closed. An automatic
//! rule (`auto_rules`) needs the same script played by the agent. Every step does here what it does there, through the
//! same operations as the page's requests, with the same values, coordinates and defaults.

use std::collections::HashMap;
use std::time::Duration;

use adboard_protocol::{
    ControlMode, DeviceCommandRequest, DeviceStatus, GestureRequest, GestureStroke, InjectStatus, NavActionType, NormalizedPoint, PointerPhase, PointerTool,
    StreamState,
};
use serde::Deserialize;
use serde_json::Value;

use crate::device_manager::AppState;

/// A script started by a rule ends after this long, whatever it repeats.
pub const TIME_LIMIT: Duration = Duration::from_secs(30 * 60);
const MAX_CYCLES: u32 = 10_000;
const DEFAULT_WAIT_LIMIT_MS: u64 = 15_000;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Step {
    id: String,
    kind: String,
    enabled: Option<bool>,
    delay_after_ms: Option<f64>,
    duration_ms: Option<f64>,
    direction: Option<String>,
    distance: Option<f64>,
    package_name: Option<String>,
    activity: Option<String>,
    ms: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
    x2: Option<f64>,
    y2: Option<f64>,
    text: Option<String>,
    nav: Option<NavActionType>,
    command: Option<String>,
    bitrate: Option<String>,
    intent_verb: Option<String>,
    tweak: Option<String>,
    tweak_state: Option<String>,
    size: Option<String>,
    dest: Option<String>,
    host_path: Option<String>,
    samples: Vec<Sample>,
    frame_width: Option<f64>,
    frame_height: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
struct Sample {
    t: f64,
    phase: PointerPhase,
    x: f64,
    y: f64,
    #[serde(default)]
    tool: PointerTool,
}

/// One phone's own coordinates for a step (Shell Automation → Profiles).
#[derive(Debug, Clone, Copy, Default, Deserialize)]
struct Override {
    x: Option<f64>,
    y: Option<f64>,
    x2: Option<f64>,
    y2: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Script {
    pub name: String,
    steps: Vec<Step>,
    repeat: u32,
    keep_going: bool,
    values: HashMap<String, String>,
    device_values: HashMap<String, HashMap<String, String>>,
    overrides: HashMap<String, HashMap<String, Override>>,
}

fn field<T: serde::de::DeserializeOwned + Default>(value: &Value, name: &str) -> T {
    value.get(name).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// The saved scripts, as id and name.
pub fn list() -> Vec<(String, String)> {
    let desk = crate::shared_store::store().get("desk").map(|s| s.value).unwrap_or(Value::Null);
    let scripts = desk.get("macros").and_then(Value::as_array).cloned().unwrap_or_default();
    scripts.iter().filter_map(|s| Some((s.get("id")?.as_str()?.to_string(), s.get("name").and_then(Value::as_str).unwrap_or("").to_string()))).collect()
}

/// The saved script with this id.
pub fn load(id: &str) -> Result<Script, String> {
    let desk = crate::shared_store::store().get("desk").map(|s| s.value).unwrap_or(Value::Null);
    from_library(&desk, id)
}

fn from_library(desk: &Value, id: &str) -> Result<Script, String> {
    let saved = desk
        .get("macros")
        .and_then(Value::as_array)
        .and_then(|all| all.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(id)))
        .ok_or("the script was deleted")?;
    let steps: Vec<Step> = saved.get("steps").cloned().map(serde_json::from_value).transpose().map_err(|e| format!("the script cannot be read: {e}"))?.unwrap_or_default();
    if steps.is_empty() {
        return Err("the script has no steps".into());
    }
    let profiles: HashMap<String, Value> = field(desk, "profiles");
    Ok(Script {
        name: saved.get("name").and_then(Value::as_str).unwrap_or("Script").to_string(),
        steps,
        repeat: saved.get("repeat").and_then(Value::as_f64).map_or(1, |n| (n.round() as u32).clamp(1, MAX_CYCLES)),
        keep_going: saved.get("onError").and_then(Value::as_str) == Some("continue"),
        values: field(desk, "variables"),
        device_values: field(desk, "deviceVariables"),
        overrides: profiles.iter().map(|(phone, profile)| (phone.clone(), field(profile, "overrides"))).collect(),
    })
}

/// `${NAME}` → its value; an unknown name becomes nothing.
fn fill(template: &str, values: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let name = after.find('}').map(|end| &after[..end]).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'));
        match name {
            Some(name) => {
                out.push_str(values.get(name).map(String::as_str).unwrap_or(""));
                rest = &after[name.len() + 1..];
            }
            None => {
                out.push_str("${");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn point(x: f64, y: f64) -> NormalizedPoint {
    NormalizedPoint { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) }
}

/// The strokes of a touch step (the page's `touchGeometry` and `touchStrokes`); `None` for every other step.
fn strokes(step: &Step) -> Option<Vec<GestureStroke>> {
    let share = |value: Option<f64>, fallback: f64| value.unwrap_or(fallback) / 100.0;
    let (x, y) = (share(step.x, 50.0).clamp(0.0, 1.0), share(step.y, 50.0).clamp(0.0, 1.0));
    let start = point(x, y);
    let end = point(share(step.x2, 50.0), share(step.y2, 30.0));
    let ms = |fallback: f64| step.duration_ms.unwrap_or(fallback).round().clamp(10.0, 60_000.0) as u32;
    let stroke = |pointer: u8, start_ms: u32, duration_ms: u32, points: Vec<NormalizedPoint>| GestureStroke { pointer, start_ms, duration_ms, points };
    Some(match step.kind.as_str() {
        "tap" => vec![stroke(0, 0, 50, vec![start])],
        "doubleTap" => vec![stroke(0, 0, 50, vec![start]), stroke(0, 130, 50, vec![start])],
        "longPress" => vec![stroke(0, 0, ms(800.0), vec![start])],
        "swipe" => vec![stroke(0, 0, ms(300.0), vec![start, end])],
        // Held on the first part, moved on the second.
        "drag" => vec![stroke(0, 0, ms(1200.0), vec![start, start, end])],
        "scroll" => {
            let far = share(step.distance, 30.0);
            let to = if step.direction.as_deref() == Some("down") { y + far } else { y - far };
            vec![stroke(0, 0, ms(300.0), vec![start, point(x, to)])]
        }
        "pinch" => {
            let (near, far) = (0.02, share(step.distance, 20.0));
            let (from, to) = if step.direction.as_deref() == Some("in") { (far, near) } else { (near, far) };
            vec![stroke(0, 0, ms(400.0), vec![point(x - from, y), point(x - to, y)]), stroke(1, 0, ms(400.0), vec![point(x + from, y), point(x + to, y)])]
        }
        _ => return None,
    })
}

/// One phone's run.
struct Player<'a> {
    state: &'a AppState,
    device_id: &'a str,
    values: HashMap<String, String>,
    keep_playing: &'a (dyn Fn() -> bool + Send + Sync),
}

const STOPPED: &str = "stopped, because the rules were turned off or changed";

/// Play `script` on one phone. `keep_playing` is asked before each step and while waiting. Says what was done, or which
/// step failed and why.
pub async fn play(state: &AppState, script: &Script, device_id: &str, keep_playing: &(dyn Fn() -> bool + Send + Sync)) -> Result<String, String> {
    match tokio::time::timeout(TIME_LIMIT, play_steps(state, script, device_id, keep_playing)).await {
        Ok(result) => result,
        Err(_) => Err(format!("stopped after {} minutes", TIME_LIMIT.as_secs() / 60)),
    }
}

async fn play_steps(state: &AppState, script: &Script, device_id: &str, keep_playing: &(dyn Fn() -> bool + Send + Sync)) -> Result<String, String> {
    let mut values = script.values.clone();
    values.extend(script.device_values.get(device_id).cloned().unwrap_or_default());
    let player = Player { state, device_id, values, keep_playing };
    let overrides = script.overrides.get(device_id);
    let mut wait_limit = DEFAULT_WAIT_LIMIT_MS;
    let mut failed: Vec<String> = Vec::new();
    let mut played = 0usize;
    for _ in 0..script.repeat {
        for (index, step) in script.steps.iter().enumerate() {
            if !keep_playing() {
                return Err(STOPPED.into());
            }
            if step.enabled == Some(false) {
                continue;
            }
            let mut step = step.clone();
            if let Some(own) = overrides.and_then(|all| all.get(&step.id)) {
                step.x = own.x.or(step.x);
                step.y = own.y.or(step.y);
                step.x2 = own.x2.or(step.x2);
                step.y2 = own.y2.or(step.y2);
            }
            if step.kind == "timeout" {
                wait_limit = step.ms.map_or(wait_limit, millis);
            }
            let done = if step.kind != "waitDevice" && !player.online().await { Err("the phone is not connected".to_string()) } else { player.step(&step, wait_limit).await };
            match done {
                Ok(()) => {
                    played += 1;
                    if let Some(ms) = step.delay_after_ms.filter(|ms| *ms > 0.0) {
                        player.sleep(millis(ms)).await?;
                    }
                }
                Err(error) => {
                    if !keep_playing() {
                        return Err(STOPPED.into());
                    }
                    let error = format!("step {}: {error}", index + 1);
                    if !script.keep_going || !player.online().await {
                        return Err(error);
                    }
                    failed.push(error);
                }
            }
        }
    }
    match failed.len() {
        0 => Ok(format!("{played} step{} played", if played == 1 { "" } else { "s" })),
        1 => Err(failed.remove(0)),
        n => Err(format!("{n} steps failed, the last at {}", failed[n - 1])),
    }
}

fn millis(ms: f64) -> u64 {
    ms.clamp(0.0, 86_400_000.0) as u64
}

impl Player<'_> {
    async fn online(&self) -> bool {
        self.state.list_devices().await.iter().any(|d| d.id == self.device_id && d.status == DeviceStatus::Online)
    }

    async fn sleep(&self, ms: u64) -> Result<(), String> {
        let until = tokio::time::Instant::now() + Duration::from_millis(ms);
        loop {
            if !(self.keep_playing)() {
                return Err(STOPPED.into());
            }
            let left = until.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            tokio::time::sleep(left.min(Duration::from_millis(500))).await;
        }
    }

    async fn command(&self, op: &str, arg: Option<String>, arg2: Option<String>) -> Result<String, String> {
        let request = DeviceCommandRequest { target_ids: vec![self.device_id.into()], op: op.into(), arg, arg2 };
        only_result(self.state.handle_command(request).await?.results)
    }

    /// Until `probe` says yes, asked twice a second.
    async fn wait_until<F, Fut>(&self, limit_ms: u64, probe: F) -> Result<(), String>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<bool, String>>,
    {
        let start = tokio::time::Instant::now();
        while start.elapsed() < Duration::from_millis(limit_ms) {
            if probe().await? {
                return Ok(());
            }
            self.sleep(500).await?;
        }
        Err(format!("timed out after {} s", (limit_ms as f64 / 1000.0).round()))
    }

    async fn step(&self, step: &Step, wait_limit: u64) -> Result<(), String> {
        let ids = || vec![self.device_id.to_string()];
        let text = |value: &Option<String>| fill(value.as_deref().unwrap_or(""), &self.values);
        let either = |first: &Option<String>, second: &Option<String>| text(if first.as_deref().unwrap_or("").is_empty() { second } else { first });
        let limit = step.ms.map_or(wait_limit, millis);
        if let Some(strokes) = strokes(step) {
            let result = self.state.handle_gesture(GestureRequest { mode: ControlMode::Selected, target_ids: ids(), strokes }).await?;
            let target = result.targets.into_iter().next().ok_or("no answer for the touch")?;
            return inject(target.inject, target.detail, "the touch failed");
        }
        match step.kind.as_str() {
            "wait" => self.sleep(step.ms.map_or(500, millis)).await,
            // Read by `play_steps`.
            "timeout" => Ok(()),
            "waitDevice" => self.wait_until(limit, || async { Ok(self.online().await) }).await,
            "waitApp" => {
                let package = text(&step.package_name);
                if !crate::device_ops::valid_package(&package) {
                    return Err("not an app's package name".into());
                }
                // `pidof` ends with an error while the app does not run.
                self.wait_until(limit, || async { Ok(self.command("shell", Some(format!("pidof {package}")), None).await.is_ok_and(|out| !out.trim().is_empty())) }).await
            }
            "waitScreen" => {
                let serial = self.state.list_devices().await.into_iter().find(|d| d.id == self.device_id).map(|d| d.serial).ok_or("the phone is not connected")?;
                self.wait_until(limit, || async { Ok(self.state.list_sessions().await.iter().any(|s| s.serial == serial && s.stream == StreamState::Streaming)) }).await
            }
            "gesture" => self.replay(step).await,
            "text" => self.command("text", Some(text(&step.text)), None).await.map(drop),
            "nav" => {
                let result = self.state.handle_nav(ControlMode::Selected, &ids(), step.nav.unwrap_or(NavActionType::Home)).await?;
                let target = result.targets.into_iter().next().ok_or("no answer for the key")?;
                inject(target.inject, target.detail, "the key failed")
            }
            "launch" => {
                let package = text(&step.package_name);
                // Older scripts kept the activity in `text` (and sometimes a copy of the package there).
                let activity = step.activity.clone().filter(|a| !a.is_empty()).or_else(|| step.text.clone().filter(|t| !t.is_empty() && Some(t) != step.package_name.as_ref()));
                self.command("launch", Some(package), activity).await.map(drop)
            }
            "forceStop" | "clearData" | "uninstall" => self.command(&step.kind, Some(text(&step.package_name)), None).await.map(drop),
            "reboot" | "shutdown" | "screenshot" | "recordStop" => self.command(&step.kind, None, None).await.map(drop),
            "shell" => self.command("shell", Some(either(&step.command, &step.text)), None).await.map(drop),
            "intent" => {
                let verb = if step.intent_verb.as_deref() == Some("start") { "start" } else { "broadcast" };
                self.command("intent", Some(verb.into()), Some(text(&step.command))).await.map(drop)
            }
            "startShizuku" => self.command("shizuku", Some("start".into()), None).await.map(drop),
            "tweak" => {
                let on = if step.tweak_state.as_deref() == Some("off") { "off" } else { "on" };
                self.command("tweak", Some(step.tweak.clone().unwrap_or_else(|| "phantomKillerOff".into())), Some(on.into())).await.map(drop)
            }
            "recordStart" => {
                let size = [&step.size, &step.dest].into_iter().flatten().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("|");
                let bitrate = step.bitrate.clone().filter(|b| !b.is_empty()).unwrap_or_else(|| "8000000".into());
                self.command("recordStart", Some(bitrate), (!size.is_empty()).then_some(size)).await.map(drop)
            }
            "upload" => {
                let (name, bytes) = host_file(&either(&step.host_path, &step.text)).await?;
                let dest = step.dest.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "/sdcard/Download/".into());
                let pushed = self.state.push_file(&ids(), &name, &dest, &bytes, Default::default()).await?;
                only_result(pushed.results).map(drop)
            }
            "download" => {
                let (name, staged) = self.state.pull_file(self.device_id, &text(&step.command)).await?;
                crate::host_files::valid_host_filename(&name, cfg!(windows))?;
                let folder = step.dest.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "Downloads".into());
                let to = crate::device_ops::host_path(&crate::device_ops::files_root(), &format!("{}/{name}", folder.trim_matches('/')))?;
                if let Some(parent) = to.parent() {
                    tokio::fs::create_dir_all(parent).await.map_err(|e| e.to_string())?;
                }
                tokio::fs::copy(staged.path(), &to).await.map(drop).map_err(|e| e.to_string())
            }
            "deleteFile" => self.command("delete", Some(text(&step.command)), None).await.map(drop),
            "install" => {
                let (name, bytes) = host_file(&either(&step.host_path, &step.text)).await?;
                crate::api::validate_apk_upload(&name, &bytes)?;
                let result = self.state.handle_install(ControlMode::Selected, &ids(), &name, &bytes).await?;
                crate::events::record_install(&name, &result.targets);
                let target = result.targets.into_iter().next().ok_or("no answer for the install")?;
                inject(target.inject, target.detail, "the install failed")
            }
            other => Err(format!("“{other}” is not a supported action")),
        }
    }

    /// A finger path recorded on the control screen, with its own timing.
    async fn replay(&self, step: &Step) -> Result<(), String> {
        let ids = [self.device_id.to_string()];
        let (width, height) = (step.frame_width.unwrap_or(0.0) as u32, step.frame_height.unwrap_or(0.0) as u32);
        let mut last = 0.0;
        let mut down: Option<(NormalizedPoint, PointerTool)> = None;
        let mut result = Ok(());
        for sample in &step.samples {
            if sample.t > last {
                result = self.sleep(millis(sample.t - last)).await;
                last = sample.t;
            }
            let at = point(sample.x, sample.y);
            if result.is_ok() {
                result = self.state.handle_pointer(ControlMode::Selected, &ids, sample.phase, sample.tool, at, width, height).await.map(drop);
            }
            if result.is_err() {
                break;
            }
            down = matches!(sample.phase, PointerPhase::Down | PointerPhase::Move).then_some((at, sample.tool));
        }
        // Never leave a finger on the screen.
        if let Some((at, tool)) = down {
            let _ = self.state.handle_pointer(ControlMode::Selected, &ids, PointerPhase::Up, tool, at, width, height).await;
        }
        result
    }
}

fn inject(status: InjectStatus, detail: Option<String>, fallback: &str) -> Result<(), String> {
    match status {
        InjectStatus::Error => Err(detail.unwrap_or_else(|| fallback.into())),
        // A mock phone takes the touch and does nothing with it.
        InjectStatus::Ok | InjectStatus::Stub => Ok(()),
    }
}

fn only_result(results: Vec<adboard_protocol::DeviceOpResult>) -> Result<String, String> {
    let result = results.into_iter().next().ok_or("no answer from the phone")?;
    if result.ok {
        Ok(result.output.unwrap_or_default())
    } else {
        Err(result.error.unwrap_or_else(|| "failed".into()))
    }
}

/// A file in ADBoard's Files folder (never a path outside it).
async fn host_file(rel: &str) -> Result<(String, Vec<u8>), String> {
    if rel.trim().is_empty() {
        return Err("no file was chosen".into());
    }
    let path = crate::device_ops::host_path(&crate::device_ops::files_root(), rel)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let bytes = tokio::fs::read(&path).await.map_err(|e| format!("{name}: {e}"))?;
    Ok((name, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(value: Value) -> Step {
        serde_json::from_value(value).unwrap()
    }

    fn close(point: &NormalizedPoint, x: f64, y: f64) {
        assert!((point.x - x).abs() < 1e-9 && (point.y - y).abs() < 1e-9, "{point:?} is not {x}, {y}");
    }

    #[test]
    fn values_are_filled_in_as_on_the_page() {
        let values = HashMap::from([("USER".to_string(), "ann".to_string()), ("PIN_2".to_string(), "12".to_string())]);
        assert_eq!(fill("hi ${USER}, ${PIN_2}${NONE}!", &values), "hi ann, 12!");
        assert_eq!(fill("${user} ${} $USER ${USER", &values), "${user} ${} $USER ${USER", "only ${{CAPITALS}} are names");
        assert_eq!(fill("é ${USER} é", &values), "é ann é");
    }

    #[test]
    fn touch_steps_make_the_strokes_the_page_makes() {
        let tap = strokes(&step(json!({ "kind": "tap", "x": 25, "y": 75 }))).unwrap();
        assert_eq!((tap.len(), tap[0].duration_ms), (1, 50));
        close(&tap[0].points[0], 0.25, 0.75);
        assert_eq!(strokes(&step(json!({ "kind": "doubleTap" }))).unwrap()[1].start_ms, 130);
        let swipe = strokes(&step(json!({ "kind": "swipe" }))).unwrap();
        close(&swipe[0].points[0], 0.5, 0.5);
        close(&swipe[0].points[1], 0.5, 0.3);
        assert_eq!(swipe[0].duration_ms, 300);
        let drag = strokes(&step(json!({ "kind": "drag", "durationMs": 5 }))).unwrap();
        assert_eq!((drag[0].points.len(), drag[0].duration_ms), (3, 10), "never shorter than 10 ms");
        let scroll = strokes(&step(json!({ "kind": "scroll", "y": 90, "direction": "down", "distance": 30 }))).unwrap();
        close(&scroll[0].points[1], 0.5, 1.0);
        let pinch = strokes(&step(json!({ "kind": "pinch", "direction": "in" }))).unwrap();
        assert_eq!((pinch[0].pointer, pinch[1].pointer), (0, 1));
        close(&pinch[0].points[0], 0.3, 0.5);
        close(&pinch[1].points[1], 0.52, 0.5);
        assert!(strokes(&step(json!({ "kind": "launch" }))).is_none());
    }

    #[test]
    fn a_script_is_read_from_the_saved_library() {
        let desk = json!({
            "macros": [
                { "id": "m1", "name": "Restart game", "repeat": 0, "onError": "continue", "steps": [{ "id": "s1", "kind": "nav", "nav": "volume_up" }, { "id": "s2", "kind": "wait", "ms": 5 }] },
                { "id": "m2", "name": "Empty", "steps": [] },
            ],
            "variables": { "A": "1" },
            "deviceVariables": { "p1": { "A": "2" } },
            "profiles": { "p1": { "overrides": { "s1": { "x": 10 } }, "assignedMacros": [] } },
        });
        let script = from_library(&desk, "m1").unwrap();
        assert_eq!((script.name.as_str(), script.repeat, script.keep_going, script.steps.len()), ("Restart game", 1, true, 2));
        assert_eq!(script.steps[0].nav, Some(NavActionType::VolumeUp));
        assert_eq!(script.device_values["p1"]["A"], "2");
        assert_eq!(script.overrides["p1"]["s1"].x, Some(10.0));
        assert_eq!(from_library(&desk, "gone").unwrap_err(), "the script was deleted");
        assert!(from_library(&desk, "m2").unwrap_err().contains("no steps"));
    }

    fn mock_state() -> AppState {
        AppState::new(adboard_protocol::Role::Controller, "script-test".into(), "script-test".into(), 0, None)
    }

    fn script(steps: Value, on_error: &str) -> Script {
        from_library(&json!({ "macros": [{ "id": "m", "name": "M", "onError": on_error, "steps": steps }] }), "m").unwrap()
    }

    async fn online_phone(state: &AppState) -> String {
        state.list_devices().await.into_iter().find(|d| d.status == DeviceStatus::Online && !crate::device_manager::is_iphone(d)).expect("a mock phone").id
    }

    #[tokio::test]
    async fn a_script_plays_on_a_phone_and_says_what_failed() {
        let state = mock_state();
        let phone = online_phone(&state).await;
        let always = || true;
        let good = script(json!([{ "kind": "launch", "packageName": "com.game" }, { "kind": "tap" }, { "kind": "wait", "ms": 1 }, { "kind": "nav", "enabled": false }]), "stop");
        assert_eq!(play(&state, &good, &phone, &always).await, Ok("3 steps played".into()));

        let bad = json!([{ "kind": "teleport" }, { "kind": "wait", "ms": 1 }, { "kind": "install", "hostPath": "../../etc/passwd" }]);
        let error = play(&state, &script(bad.clone(), "stop"), &phone, &always).await.unwrap_err();
        assert!(error.starts_with("step 1:"), "{error}");
        let error = play(&state, &script(bad, "continue"), &phone, &always).await.unwrap_err();
        assert!(error.contains("2 steps failed") && error.contains("step 3: invalid path"), "{error}");

        assert_eq!(play(&state, &good, "no-such-phone", &always).await.unwrap_err(), "step 1: the phone is not connected");
    }

    #[tokio::test]
    async fn turning_the_rules_off_ends_a_script_that_waits() {
        let state = mock_state();
        let phone = online_phone(&state).await;
        let started = std::time::Instant::now();
        let long = script(json!([{ "kind": "wait", "ms": 60_000 }]), "continue");
        let keep = || started.elapsed() < Duration::from_millis(300);
        assert_eq!(play(&state, &long, &phone, &keep).await.unwrap_err(), STOPPED);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
