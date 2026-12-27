//! An original (reference-pixel) macro → a flow, for "Make a flow copy". The
//! original is only read. What a flow cannot express is listed and nothing is
//! converted, so no step is silently lost.

use super::schema::*;
use super::validate;
use crate::macro_runner::{MacroStep, MacroTab, Outcome, TextStep};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversion {
    pub flow: Flow,
    pub warnings: Vec<String>,
}

const MIN_RUNTIME: u64 = 600_000;

struct Convert<'a> {
    tab: &'a MacroTab,
    warnings: Vec<String>,
    refused: Vec<String>,
}

/// `Err` lists the steps that cannot be converted.
pub fn convert(tab: &MacroTab) -> Result<Conversion, Vec<String>> {
    if tab.flow.is_some() {
        return Err(vec!["This macro is already a flow".into()]);
    }
    if !(tab.reference.width > 0.0 && tab.reference.height > 0.0) {
        return Err(vec!["The macro has no reference screen".into()]);
    }
    let mut cx = Convert { tab, warnings: Vec::new(), refused: Vec::new() };
    let steps: Vec<Step> = tab.steps.iter().enumerate().filter_map(|(i, s)| cx.step(i + 1, s)).collect();
    if !cx.refused.is_empty() {
        return Err(cx.refused);
    }
    if tab.scale == "fit" {
        cx.warnings.push("Keep-aspect scaling becomes stretch: positions are a share of each screen.".into());
    }
    if tab.jitter_px > 0.0 {
        cx.warnings.push("The random offset is not carried over.".into());
    }
    let limits = cx.limits(&steps);
    let flow = Flow { schema: SCHEMA, revision: 1, limits, steps };
    let issues = validate::validate(&flow);
    if validate::has_errors(&issues) {
        return Err(issues.into_iter().filter(|i| i.level == validate::Level::Error).map(|i| {
            let n = i.step_id.as_deref().and_then(|id| tab.steps.iter().position(|s| s.id == id)).map(|n| format!("Step {}: ", n + 1)).unwrap_or_default();
            format!("{n}{}", i.message)
        }).collect());
    }
    Ok(Conversion { flow, warnings: cx.warnings })
}

impl Convert<'_> {
    fn point(&self, x: f64, y: f64) -> Point {
        super::coords::clamp_point(Point { x: x / self.tab.reference.width, y: y / self.tab.reference.height })
    }

    fn duration(&mut self, n: usize, ms: f64, min: u64, max: u64) -> u64 {
        let ms = ms.max(0.0).round() as u64;
        let kept = ms.clamp(min, max);
        if kept != ms {
            self.warnings.push(format!("Step {n}: the {ms} ms touch becomes {kept} ms."));
        }
        kept
    }

    fn step(&mut self, n: usize, step: &MacroStep) -> Option<Step> {
        let mut out = match step.kind.as_str() {
            "app" => self.app(n, step)?,
            "text" => self.text(n, step)?,
            "" | "touch" => self.touch(n, step)?,
            other => {
                self.refused.push(format!("Step {n}: unknown step kind “{other}”"));
                return None;
            }
        };
        out.id = step.id.clone();
        out.label = step.label.chars().take(80).collect();
        out.enabled = step.enabled;
        out.delay_ms = (step.delay_ms.max(0.0).round() as u64).min(MAX_DELAY_MS);
        Some(out)
    }

    fn app(&mut self, n: usize, step: &MacroStep) -> Option<Step> {
        let Some(app) = step.app.as_ref() else {
            self.refused.push(format!("Step {n}: the app step has no settings"));
            return None;
        };
        let mut out = Step::blank(&step.id, StepKind::Action);
        out.action = Some(Action::OpenApp { package_name: app.package_name.trim().into(), activity: app.activity.trim().into(), restart: app.restart });
        Some(out)
    }

    fn touch(&mut self, n: usize, step: &MacroStep) -> Option<Step> {
        if step.fingers.len() > 1 {
            self.refused.push(format!("Step {n}: flows have no multi-touch ({} fingers)", step.fingers.len()));
            return None;
        }
        let Some(finger) = step.fingers.first() else {
            self.warnings.push(format!("Step {n}: no fingers, left out."));
            return None;
        };
        if finger.start_ms > 0.0 {
            self.warnings.push(format!("Step {n}: the finger's start delay is not carried over."));
        }
        let from = self.point(finger.x, finger.y);
        let action = match (finger.to_x, finger.to_y) {
            (Some(x), Some(y)) if (x, y) != (finger.x, finger.y) => {
                Action::Swipe { from, to: self.point(x, y), duration_ms: self.duration(n, finger.duration_ms, MIN_SWIPE_MS, MAX_PRESS_MS) }
            }
            _ => Action::Tap { point: from, duration_ms: self.duration(n, finger.duration_ms, MIN_TAP_MS, MAX_PRESS_MS) },
        };
        let mut out = Step::blank(&step.id, StepKind::Action);
        out.action = Some(action);
        Some(out)
    }

    fn text(&mut self, n: usize, step: &MacroStep) -> Option<Step> {
        let Some(text) = step.text.as_ref() else {
            self.refused.push(format!("Step {n}: the text step has no settings"));
            return None;
        };
        let mode = match text.query.mode.as_str() {
            "exact" => MatchMode::Exact,
            "regex" => MatchMode::Regex,
            _ => MatchMode::Contains,
        };
        let mut spec = MatchSpec::new(&[], mode);
        spec.texts = text.query.texts.iter().filter(|t| !t.trim().is_empty()).cloned().collect();
        spec.case_sensitive = text.query.case_sensitive;

        let mut out = match text.action.as_str() {
            "tap" => {
                let mut s = Step::blank(&step.id, StepKind::Act);
                let offset = Point { x: (text.offset_x / self.tab.reference.width).clamp(-1.0, 1.0), y: (text.offset_y / self.tab.reference.height).clamp(-1.0, 1.0) };
                s.action = Some(Action::TapMatch { offset });
                s
            }
            "wait" => {
                let mut s = Step::blank(&step.id, StepKind::Act);
                s.action = Some(Action::None);
                s
            }
            "read" => {
                let mut s = Step::blank(&step.id, StepKind::Act);
                let variable = text.variable.trim();
                // Without a name the value was only shown, so finding the text is all that is left of it.
                s.action = Some(if variable.is_empty() { Action::None } else { Action::SaveText { variable: variable.into() } });
                if variable.is_empty() {
                    self.warnings.push(format!("Step {n}: Read text had no name to keep the value under, so the flow only waits for the text."));
                    if !spec.has_text() {
                        // Any text will do.
                        (spec.texts, spec.mode) = (vec![r"\S".into()], MatchMode::Regex);
                    }
                }
                s
            }
            "gone" | "check" => {
                let mut s = Step::blank(&step.id, StepKind::Assert);
                s.expect = Some(if text.action == "gone" { Expect::Absent } else { Expect::Present });
                s
            }
            other => {
                self.refused.push(format!("Step {n}: unknown text action “{other}”"));
                return None;
            }
        };
        out.matching = Some(spec).filter(|s| s.has_text() || !out.reads_all());
        out.roi = self.area(text);
        out.timeout_ms = (text.timeout_ms.max(0.0).round() as u64).min(MAX_TIMEOUT_MS);
        out.poll_ms = (text.interval_ms.max(0.0).round() as u64).clamp(MIN_POLL_MS, MAX_POLL_MS);
        out.on_success = outcome(&text.on_success);
        out.on_timeout = outcome(&text.on_failure);
        Some(out)
    }

    fn area(&self, text: &TextStep) -> Option<Roi> {
        let area = text.area?;
        let a = self.point(area.x, area.y);
        let b = self.point(area.x + area.width, area.y + area.height);
        (b.x > a.x && b.y > a.y).then_some(Roi { x: a.x, y: a.y, width: b.x - a.x, height: b.y - a.y })
    }

    /// Caps big enough for the macro's Repeat setting (which flows keep).
    fn limits(&mut self, steps: &[Step]) -> Limits {
        let enabled = steps.iter().filter(|s| s.enabled).count() as u64;
        let cycle_ms: u64 = steps.iter().filter(|s| s.enabled).map(|s| s.delay_ms + s.timeout_ms.min(60_000) + 1_000).sum();
        let (max_steps, runtime) = match self.tab.stop.mode.as_str() {
            "cycles" => {
                let cycles = self.tab.stop.cycles.max(1.0).round() as u64;
                if enabled.saturating_mul(cycles) > MAX_EXECUTED_STEPS {
                    self.warnings.push(format!("A flow stops after {MAX_EXECUTED_STEPS} steps, before {cycles} cycles are played."));
                }
                (enabled.saturating_mul(cycles).saturating_mul(2), cycle_ms.saturating_mul(cycles))
            }
            "time" => (MAX_EXECUTED_STEPS, (self.tab.stop.seconds.max(0.0) * 1000.0) as u64 + 60_000),
            _ => {
                self.warnings.push("A flow always stops: after 10,000 steps or 24 hours at the latest.".into());
                (MAX_EXECUTED_STEPS, MAX_RUNTIME_MS)
            }
        };
        Limits {
            max_steps: Some(max_steps.clamp(200, MAX_EXECUTED_STEPS)),
            max_runtime_ms: Some(runtime.clamp(MIN_RUNTIME, MAX_RUNTIME_MS)),
            max_frame_age_ms: DEFAULT_FRAME_AGE_MS,
        }
    }
}

fn outcome(o: &Outcome) -> Transition {
    match o.go.as_str() {
        "step" => Transition { go: Go::Step, step_id: o.step_id.clone() },
        "end" => Transition::end(),
        "fail" => Transition::fail(),
        _ => Transition::next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn tab(steps: Value) -> MacroTab {
        serde_json::from_value(json!({
            "id": "t", "name": "Old", "reference": { "width": 1000, "height": 2000 },
            "stop": { "mode": "cycles", "cycles": 3 }, "steps": steps
        }))
        .unwrap()
    }

    #[test]
    fn touches_texts_and_apps_become_flow_steps() {
        let old = tab(json!([
            { "id": "a", "label": "Open", "kind": "app", "app": { "packageName": "com.example.app", "restart": true }, "delayMs": 3000, "fingers": [] },
            { "id": "b", "fingers": [{ "x": 500, "y": 1000, "durationMs": 50 }], "delayMs": 10 },
            { "id": "c", "fingers": [{ "x": 100, "y": 200, "toX": 900, "toY": 200, "durationMs": 20 }] },
            { "id": "d", "kind": "text", "text": { "action": "tap", "texts": ["Sign in"], "match": "exact", "offsetX": 10, "offsetY": -20,
              "area": { "x": 0, "y": 1000, "width": 1000, "height": 1000 }, "timeoutMs": 9000, "intervalMs": 500 } },
            { "id": "e", "kind": "text", "text": { "action": "gone", "texts": ["Loading"], "timeoutMs": 5000 } },
            { "id": "f", "kind": "text", "text": { "action": "check", "texts": ["Wrong"], "onSuccess": { "go": "step", "stepId": "d" }, "onFailure": { "go": "end" } } }
        ]));
        let done = convert(&old).unwrap();
        let s = &done.flow.steps;
        assert_eq!(s.len(), 6);
        assert_eq!(s[0].label, "Open");
        assert!(matches!(&s[0].action, Some(Action::OpenApp { restart: true, .. })));
        assert_eq!(s[1].action, Some(Action::Tap { point: Point { x: 0.5, y: 0.5 }, duration_ms: 50 }));
        assert_eq!(s[2].action, Some(Action::Swipe { from: Point { x: 0.1, y: 0.1 }, to: Point { x: 0.9, y: 0.1 }, duration_ms: 50 }));
        assert_eq!(s[3].action, Some(Action::TapMatch { offset: Point { x: 0.01, y: -0.01 } }));
        assert_eq!(s[3].roi, Some(Roi { x: 0.0, y: 0.5, width: 1.0, height: 0.5 }));
        assert_eq!((s[3].matching.as_ref().unwrap().mode, s[3].timeout_ms, s[3].poll_ms), (MatchMode::Exact, 9000, 500));
        assert_eq!((s[4].kind, s[4].expect), (StepKind::Assert, Some(Expect::Absent)));
        assert_eq!((s[5].on_success.clone(), s[5].on_timeout.clone()), (Transition::step("d"), Transition::end()));
        assert_eq!(done.flow.limits.max_steps, Some(200));
        assert!(done.warnings.iter().any(|w| w.contains("20 ms touch becomes 50 ms")), "{:?}", done.warnings);
    }

    #[test]
    fn what_a_flow_cannot_express_is_listed_and_nothing_is_converted() {
        let old = tab(json!([
            { "id": "a", "fingers": [{ "x": 1, "y": 1 }, { "x": 2, "y": 2 }] },
            { "id": "b", "kind": "text", "text": { "action": "shout", "texts": ["x"] } },
            { "id": "d", "fingers": [{ "x": 1, "y": 1 }] }
        ]));
        let refused = convert(&old).unwrap_err();
        assert_eq!(refused.len(), 2, "{refused:?}");
        assert!(refused[0].starts_with("Step 1") && refused[1].starts_with("Step 2"));
    }

    #[test]
    fn read_text_and_its_value_come_along() {
        let old = tab(json!([
            { "id": "a", "kind": "text", "text": { "action": "read", "match": "regex", "texts": ["code: (\\d+)"], "variable": "code", "timeoutMs": 4000, "onFailure": { "go": "end" } } },
            { "id": "b", "kind": "text", "text": { "action": "read", "texts": [], "variable": "all", "area": { "x": 0, "y": 0, "width": 1000, "height": 400 } } },
            { "id": "c", "kind": "text", "text": { "action": "tap", "texts": ["Use {code}"] } },
            { "id": "d", "kind": "text", "text": { "action": "read", "texts": ["Balance"], "variable": "" } },
            { "id": "e", "kind": "text", "text": { "action": "read", "texts": [""], "variable": "" } }
        ]));
        let done = convert(&old).unwrap();
        let s = &done.flow.steps;
        assert_eq!((s[0].kind, &s[0].action), (StepKind::Act, &Some(Action::SaveText { variable: "code".into() })));
        assert_eq!((s[0].timeout_ms, s[0].on_timeout.clone(), s[0].matching.as_ref().unwrap().texts[0].as_str()), (4000, Transition::end(), r"code: (\d+)"));
        assert!(s[1].reads_all() && s[1].matching.is_none() && s[1].roi.is_some(), "without a text the whole area is read, as before");
        assert_eq!(s[2].matching.as_ref().unwrap().texts, ["Use {code}"]);
        assert_eq!(s[3].action, Some(Action::None));
        assert!(s[4].matching.as_ref().unwrap().has_text());
        assert_eq!(done.warnings.iter().filter(|w| w.contains("no name")).count(), 2, "{:?}", done.warnings);
        // A name the flow cannot use is reported with its step.
        let odd = tab(json!([{ "id": "a", "kind": "text", "text": { "action": "read", "texts": ["x"], "variable": "2 words" } }]));
        assert!(convert(&odd).unwrap_err()[0].starts_with("Step 1: a name has letters"));
    }

    #[test]
    fn a_jump_to_a_missing_step_is_reported() {
        let old = tab(json!([{ "id": "a", "kind": "text", "text": { "action": "check", "texts": ["x"], "onSuccess": { "go": "step", "stepId": "gone" } } }]));
        let refused = convert(&old).unwrap_err();
        assert!(refused[0].contains("Step 1") && refused[0].contains("does not exist"), "{refused:?}");
    }
}
