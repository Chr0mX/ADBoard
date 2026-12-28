//! A flow run as one of the agent's macro runs: the same per-phone lock, Stop
//! and Pause, live view and history as the original runner. This turns the
//! engine's events into that run's snapshot and sends them on to browsers.

use super::engine::{self, Io, Repeat, RunSpec};
use super::ports::*;
use super::validate;
use crate::macro_runner::{now_ms, orientation_mismatch, DeviceRunStatus, MacroTab, RunControl, RunDevice, RunSnapshot, StartOptions};
use adboard_protocol::{FlowEvent, FlowReason};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Pictures a run's state names: the newest ones. The event history has them all.
const MAX_SHOTS: usize = 10;

/// Sends an event to the browsers that may see it.
pub type Publish = Arc<dyn Fn(FlowEvent) + Send + Sync>;

/// How a flow reaches one phone.
pub struct FlowPhone {
    pub frames: Arc<dyn FrameProvider>,
    pub ocr: Arc<dyn OcrEngine>,
    pub sink: Arc<dyn ActionSink>,
    /// Where screenshot steps keep their pictures, and what they are named after.
    pub facts: Arc<dyn ShotFactsSource>,
    pub shots: Arc<dyn ShotStore>,
    pub publish: Publish,
}

fn update(snapshot: &Mutex<RunSnapshot>, change: impl FnOnce(&mut RunSnapshot)) {
    change(&mut snapshot.lock().unwrap_or_else(|e| e.into_inner()));
}

struct Emitter {
    snapshot: Arc<Mutex<RunSnapshot>>,
    publish: Publish,
    device_id: String,
}

impl EventEmitter for Emitter {
    fn emit(&self, event: FlowEvent) {
        update(&self.snapshot, |s| {
            if s.status != "stopping" {
                s.status = if event.state == "paused" { "paused".into() } else { "running".into() };
            }
            s.cycle = event.cycle;
            s.step_index = event.step_number.saturating_sub(1);
            if let Some(vars) = &event.vars {
                s.vars = vars.clone();
            }
            if let Some(shot) = &event.screenshot {
                if s.screenshots.len() >= MAX_SHOTS {
                    s.screenshots.remove(0);
                }
                s.screenshots.push(shot.clone());
            }
            let row = match event.state.as_str() {
                "step" | "looking" | "retrying" => Some("reading"),
                "matched" | "saved" => Some("found"),
                "screenshot" => Some(if event.dry_run { "stub" } else { "ok" }),
                "action" => {
                    s.touches += 1;
                    // Ripples mean a touch happened; a dry run's target is drawn by the overlay only.
                    if let Some(target) = event.target.filter(|_| !event.dry_run) {
                        s.touch_seq += 1;
                        s.last_points = std::iter::once(target).chain(event.target_to).collect();
                        s.last_device_ids = vec![self.device_id.clone()];
                    }
                    Some(if event.dry_run { "stub" } else { "ok" })
                }
                _ => None,
            };
            if let (Some(state), Some(device)) = (row, s.devices.get_mut(&self.device_id)) {
                device.state = state.into();
                device.detail = match event.state.as_str() {
                    "action" => event.action.as_ref().map(|a| if event.dry_run { format!("would {a}") } else { a.clone() }),
                    "screenshot" => event.screenshot.as_ref().map(|s| format!("{} {}", if event.dry_run { "would save" } else { "Saved" }, s.path)),
                    "matched" => event.matched.as_ref().map(|m| format!("Found “{m}”")),
                    _ => event.detail.clone().or_else(|| device.detail.clone()),
                };
            }
            s.flow = Some(event.clone());
        });
        (self.publish)(event);
    }
}

/// The macro's Repeat setting, as the original runner reads it.
fn repeat_of(tab: &MacroTab) -> Repeat {
    match tab.stop.mode.as_str() {
        "cycles" => Repeat::Cycles(tab.stop.cycles.max(1.0).round() as u64),
        "time" => Repeat::For(Duration::from_secs_f64(tab.stop.seconds.clamp(0.0, 1e9))),
        _ => Repeat::Forever,
    }
}

/// Play `tab`'s flow on `device` until it ends; the snapshot holds the result.
pub async fn play(tab: MacroTab, device: RunDevice, how: StartOptions, phone: Option<FlowPhone>, control: Arc<RunControl>, snapshot: Arc<Mutex<RunSnapshot>>) {
    update(&snapshot, |s| {
        s.dry_run = how.dry_run;
        s.devices.insert(device.id.clone(), DeviceRunStatus { name: device.name.clone(), state: "waiting".into(), detail: None });
    });
    let finish = |status: &str, message: String| {
        update(&snapshot, |s| {
            s.status = status.into();
            s.finished_at = Some(now_ms());
            if let Some(row) = s.devices.get_mut(&device.id) {
                if status == "failed" {
                    row.state = "error".into();
                    row.detail = Some(message.clone());
                }
            }
            s.message = Some(message);
        });
    };
    let Some(phone) = phone else { return finish("failed", "Flow macros need the ADBoard agent".into()) };
    let flow = match tab.flow.as_ref().map(validate::parse) {
        Some(Ok((flow, _))) => flow,
        Some(Err(issues)) => {
            let message = validate::summary(&issues);
            report_refusal(&tab, &device, how.dry_run, &phone.publish, &snapshot, message.clone());
            return finish("failed", message);
        }
        None => return finish("failed", "This macro has no flow".into()),
    };
    if tab.orientation == "match" && orientation_mismatch(tab.reference, Some(device.resolution)) {
        return finish("failed", format!("{}: other orientation", device.name));
    }
    let repeat = repeat_of(&tab);
    let (run_id, steps) = {
        let steps = flow.steps.iter().filter(|s| s.enabled).count();
        let s = snapshot.lock().unwrap_or_else(|e| e.into_inner());
        (s.run_id.clone(), if how.only_step_id.is_some() { 1 } else { steps })
    };
    update(&snapshot, |s| {
        s.step_count = steps;
        if let (Repeat::For(time), None) = (repeat, &how.only_step_id) {
            s.deadline = Some(s.started_at + time.as_millis() as u64);
        }
    });

    let events = Arc::new(Emitter { snapshot: snapshot.clone(), publish: phone.publish, device_id: device.id.clone() });
    let io = if how.dry_run { Io::dry_run(phone.frames, phone.ocr, events) } else { Io::live(phone.frames, phone.ocr, phone.sink, events) }.with_shots(phone.facts, phone.shots);
    let spec = RunSpec {
        flow,
        run_id,
        device_id: device.id.clone(),
        macro_id: tab.id.clone(),
        macro_name: tab.name.clone(),
        repeat,
        from_step: how.from_step_id,
        only_step: how.only_step_id,
    };
    let done = engine::run(spec, io, control).await;
    let status = match done.reason {
        FlowReason::Completed => "done",
        FlowReason::Cancelled => "stopped",
        _ => "failed",
    };
    finish(status, done.message);
}

/// A flow refused at the start still tells the overlay why.
fn report_refusal(tab: &MacroTab, device: &RunDevice, dry_run: bool, publish: &Publish, snapshot: &Mutex<RunSnapshot>, message: String) {
    let run_id = snapshot.lock().unwrap_or_else(|e| e.into_inner()).run_id.clone();
    let event = FlowEvent {
        run_id,
        device_id: device.id.clone(),
        macro_id: tab.id.clone(),
        state: "finished".into(),
        dry_run,
        reason: Some(FlowReason::ValidationError),
        detail: Some(message),
        ..Default::default()
    };
    update(snapshot, |s| s.flow = Some(event.clone()));
    publish(event);
}
