//! Strict checks of a flow, used before every run and by the editor. Errors
//! stop a run; warnings are shown and it may run.

use super::schema::*;
use super::{nodes, template};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    pub field: String,
    pub message: String,
}

pub fn has_errors(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.level == Level::Error)
}

/// The errors in one line, for a refused run.
pub fn summary(issues: &[Issue]) -> String {
    let errors: Vec<&Issue> = issues.iter().filter(|i| i.level == Level::Error).collect();
    let Some(first) = errors.first() else { return "The flow is not valid".into() };
    let at = first.step_id.as_deref().map(|id| format!("step “{id}”, ")).unwrap_or_default();
    let more = if errors.len() > 1 { format!(" (and {} more)", errors.len() - 1) } else { String::new() };
    format!("The flow is not valid: {at}{}: {}{more}", first.field, first.message)
}

struct Issues(Vec<Issue>);

impl Issues {
    fn push(&mut self, level: Level, step: Option<&str>, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(Issue { level, step_id: step.map(str::to_string), field: field.into(), message: message.into() });
    }
    fn error(&mut self, step: Option<&str>, field: impl Into<String>, message: impl Into<String>) {
        self.push(Level::Error, step, field, message);
    }
    fn warn(&mut self, step: Option<&str>, field: impl Into<String>, message: impl Into<String>) {
        self.push(Level::Warning, step, field, message);
    }
    fn range(&mut self, step: Option<&str>, field: &str, value: u64, min: u64, max: u64) {
        if value < min || value > max {
            self.error(step, field, format!("{value} is outside {min}–{max}"));
        }
    }
}

/// Read and check a flow as stored or sent. `Ok` has only warnings.
pub fn parse(value: &Value) -> Result<(Flow, Vec<Issue>), Vec<Issue>> {
    let mut issues = Issues(Vec::new());
    // Steps first, one by one, so a mistake names its step.
    if let Some(steps) = value.get("steps").and_then(Value::as_array) {
        for (index, step) in steps.iter().enumerate() {
            if let Err(error) = serde_json::from_value::<Step>(step.clone()) {
                let id = step.get("id").and_then(Value::as_str);
                issues.error(id, format!("steps[{index}]"), error.to_string());
            }
        }
    }
    if !issues.0.is_empty() {
        return Err(issues.0);
    }
    match serde_json::from_value::<Flow>(value.clone()) {
        Err(error) => {
            issues.error(None, "flow", error.to_string());
            Err(issues.0)
        }
        Ok(flow) => {
            let found = validate(&flow);
            if has_errors(&found) {
                Err(found)
            } else {
                Ok((flow, found))
            }
        }
    }
}

pub fn validate(flow: &Flow) -> Vec<Issue> {
    let mut issues = Issues(Vec::new());
    if flow.schema != SCHEMA {
        issues.error(None, "schema", format!("this ADBoard runs flow schema {SCHEMA}, not {}", flow.schema));
    }
    limits(&flow.limits, &mut issues);
    if flow.steps.is_empty() {
        issues.error(None, "steps", "add a step");
    } else if flow.steps.len() > MAX_DEFINED_STEPS {
        issues.error(None, "steps", format!("more than {MAX_DEFINED_STEPS} steps"));
    } else if flow.steps.iter().all(|s| !s.enabled) {
        issues.error(None, "steps", "every step is turned off");
    }

    let mut ids: HashMap<&str, bool> = HashMap::new();
    for step in &flow.steps {
        let id = step.id.as_str();
        if id.trim().is_empty() || id.len() > 64 {
            issues.error(Some(id), "id", "a step id needs 1–64 characters");
        } else if ids.insert(id, step.enabled).is_some() {
            issues.error(Some(id), "id", "two steps have this id");
        }
    }
    for step in &flow.steps {
        check_step(step, &ids, &mut issues);
    }
    variables(flow, &mut issues);
    let pictures: usize = flow.steps.iter().flat_map(|s| s.template.iter().chain(s.rules.iter().filter_map(|r| r.template.as_ref()))).map(|t| t.image.len()).sum();
    if pictures > MAX_TEMPLATE_CHARS {
        issues.error(None, "steps", format!("the pictures of all steps together are over {} KB: use fewer or smaller ones", MAX_TEMPLATE_CHARS * 3 / 4 / 1000));
    }
    if !has_errors(&issues.0) {
        graph(flow, &mut issues);
    }
    issues.0
}

/// The checks the studio's preview needs, on an area and a target not yet in a step.
pub fn check_preview(roi: Option<&Roi>, target: Target<'_>) -> Vec<Issue> {
    let mut issues = Issues(Vec::new());
    if let Some(roi) = roi {
        check_roi(roi, "roi", None, &mut issues);
    }
    match target.find {
        // An empty text or element is fine here: the preview then only lists what is there.
        FindBy::Ocr => {
            if let Some(spec) = target.matching.filter(|s| s.has_text()) {
                check_match(spec, "match", None, &mut issues);
            }
        }
        FindBy::TemplateMatch => check_target(target, "", None, false, &mut issues),
        FindBy::UiNode => {
            if let Some(spec) = target.node.filter(|n| nodes::names_something(n)) {
                check_node(spec, "node", None, &mut issues);
            }
        }
    }
    issues.0
}

fn limits(limits: &Limits, issues: &mut Issues) {
    match limits.max_steps {
        None => issues.error(None, "limits.maxSteps", "set the most steps one run may play"),
        Some(n) => issues.range(None, "limits.maxSteps", n, 1, MAX_EXECUTED_STEPS),
    }
    match limits.max_runtime_ms {
        None => issues.error(None, "limits.maxRuntimeMs", "set the longest one run may take"),
        Some(n) => issues.range(None, "limits.maxRuntimeMs", n, MIN_RUNTIME_MS, MAX_RUNTIME_MS),
    }
    issues.range(None, "limits.maxFrameAgeMs", limits.max_frame_age_ms, MIN_FRAME_AGE_MS, MAX_FRAME_AGE_MS);
}

fn check_step(step: &Step, ids: &HashMap<&str, bool>, issues: &mut Issues) {
    let id = Some(step.id.as_str());
    if step.label.chars().count() > 80 {
        issues.error(id, "label", "longer than 80 characters");
    }
    issues.range(id, "pollMs", step.poll_ms, MIN_POLL_MS, MAX_POLL_MS);
    issues.range(id, "timeoutMs", step.timeout_ms, 0, MAX_TIMEOUT_MS);
    issues.range(id, "retries", u64::from(step.retries), 0, u64::from(MAX_RETRIES));
    issues.range(id, "backoffMs", step.backoff_ms, 0, MAX_BACKOFF_MS);
    issues.range(id, "delayMs", step.delay_ms, 0, MAX_DELAY_MS);

    match step.kind {
        StepKind::Act | StepKind::Assert => {
            check_target(step.target(), "", id, step.reads_all(), issues);
            if step.find == FindBy::TemplateMatch && matches!(step.action, Some(Action::SaveText { .. })) {
                issues.error(id, "action", "a picture has no text to save");
            }
            if step.kind == StepKind::Assert && step.action.as_ref().is_some_and(|a| *a != Action::None) {
                issues.error(id, "action", "an assert step only checks the screen");
            }
            if step.kind == StepKind::Act && step.expect.is_some() {
                issues.error(id, "expect", "only an assert step expects present or absent");
            }
        }
        StepKind::Action => {
            match &step.action {
                None => issues.error(id, "action", "choose what to do"),
                Some(action) if action.anchored() => issues.error(id, "action", "there is no matched text to touch: use an act step"),
                Some(action) if action.needs_match() => issues.error(id, "action", "an action step reads nothing to save: use an act step"),
                Some(_) => {}
            }
            if looks_for_something(step) || step.roi.is_some() || step.expect.is_some() {
                issues.error(id, "match", "an action step does not read the screen");
            }
        }
        StepKind::Branch => {
            if step.rules.is_empty() || step.rules.len() > MAX_RULES {
                issues.error(id, "rules", format!("a branch needs 1–{MAX_RULES} rules"));
            }
            if looks_for_something(step) || step.roi.is_some() || step.expect.is_some() || step.action.is_some() {
                issues.error(id, "rules", "a branch is made of its rules only");
            }
        }
    }
    if step.kind != StepKind::Branch && !step.rules.is_empty() {
        issues.error(id, "rules", "only a branch step has rules");
    }
    if let Some(roi) = &step.roi {
        check_roi(roi, "roi", id, issues);
    }
    if let Some(action) = &step.action {
        check_action(action, id, issues);
    }
    for (index, rule) in step.rules.iter().enumerate() {
        let field = format!("rules[{index}]");
        check_target(rule.target(), &format!("{field}."), id, false, issues);
        if let Some(roi) = &rule.roi {
            check_roi(roi, &format!("{field}.roi"), id, issues);
        }
        check_transition(&rule.then, &format!("{field}.then"), id, ids, issues);
    }
    for (field, transition) in [("onSuccess", &step.on_success), ("onTimeout", &step.on_timeout), ("onError", &step.on_error)] {
        check_transition(transition, field, id, ids, issues);
    }
}

fn check_transition(t: &Transition, field: &str, step: Option<&str>, ids: &HashMap<&str, bool>, issues: &mut Issues) {
    if t.go != Go::Step {
        return;
    }
    match t.step_id.as_deref().map(|id| ids.get(id)) {
        None => issues.error(step, field, "choose the step to go to"),
        Some(None) => issues.error(step, field, "goes to a step that does not exist"),
        Some(Some(false)) => issues.error(step, field, "goes to a step that is turned off"),
        Some(Some(true)) => {}
    }
}

fn check_roi(roi: &Roi, field: &str, step: Option<&str>, issues: &mut Issues) {
    let finite = [roi.x, roi.y, roi.width, roi.height].iter().all(|v| v.is_finite());
    if !finite || roi.width <= 0.0 || roi.height <= 0.0 {
        issues.error(step, field, "the area needs a width and a height above 0");
    } else if roi.x < 0.0 || roi.y < 0.0 || roi.x + roi.width > 1.0 + 1e-9 || roi.y + roi.height > 1.0 + 1e-9 {
        issues.error(step, field, "the area must stay on the screen (0–1)");
    }
}

fn looks_for_something(step: &Step) -> bool {
    step.matching.is_some() || step.template.is_some() || step.node.is_some() || step.find != FindBy::Ocr
}

/// Exactly what its `find` needs. `any_text`: no text has to be given.
fn check_target(target: Target<'_>, prefix: &str, step: Option<&str>, any_text: bool, issues: &mut Issues) {
    let field = |name: &str| format!("{prefix}{name}");
    let matching = target.matching.filter(|m| m.has_text() || !(any_text || target.find == FindBy::UiNode));
    match (target.find, matching) {
        (FindBy::Ocr, None) if any_text => {}
        (FindBy::Ocr, None) => issues.error(step, field("match"), "enter the text to look for"),
        (FindBy::TemplateMatch, Some(_)) => issues.error(step, field("match"), "a step that looks for a picture has no text"),
        (_, Some(spec)) => check_match(spec, &field("match"), step, issues),
        (_, None) => {}
    }
    match (target.find, target.template) {
        (FindBy::TemplateMatch, None) => issues.error(step, field("template"), "choose the picture to look for"),
        (FindBy::TemplateMatch, Some(spec)) => check_template(spec, &field("template"), step, issues),
        (_, Some(_)) => issues.error(step, field("template"), "only a step that looks for a picture has one"),
        (_, None) => {}
    }
    match (target.find, target.node) {
        (FindBy::UiNode, None) => issues.error(step, field("node"), "name the element to look for"),
        (FindBy::UiNode, Some(spec)) => check_node(spec, &field("node"), step, issues),
        (_, Some(_)) => issues.error(step, field("node"), "only a step that looks for an element has one"),
        (_, None) => {}
    }
}

fn check_template(spec: &TemplateSpec, field: &str, step: Option<&str>, issues: &mut Issues) {
    if let Err(error) = template::decode(spec) {
        issues.error(step, format!("{field}.image"), error);
    }
    if spec.screen_width == 0 || spec.screen_height == 0 || spec.screen_width > 20_000 || spec.screen_height > 20_000 {
        issues.error(step, format!("{field}.screenWidth"), "the size of the screen the picture was cut from is missing");
    }
    if !(0.5..=1.0).contains(&spec.min_similarity) {
        issues.error(step, format!("{field}.minSimilarity"), "between 0.5 and 1");
    } else if spec.min_similarity < 0.7 {
        issues.warn(step, format!("{field}.minSimilarity"), "below 0.7 other pictures are easily taken for this one");
    }
    if !(0.0..=0.5).contains(&spec.scale_tolerance) {
        issues.error(step, format!("{field}.scaleTolerance"), "between 0 and 0.5");
    }
}

fn check_node(spec: &NodeSpec, field: &str, step: Option<&str>, issues: &mut Issues) {
    if !nodes::names_something(spec) {
        issues.error(step, field, "name the element: its text, its description or its id");
    }
    let long = [&spec.text, &spec.content_desc, &spec.resource_id].into_iter().any(|t| t.chars().count() > MAX_TEXT_CHARS);
    if long {
        issues.error(step, field, format!("longer than {MAX_TEXT_CHARS} characters"));
    }
    match spec.mode {
        MatchMode::Fuzzy => issues.error(step, format!("{field}.mode"), "elements have exact texts: use contains, exact or regex"),
        MatchMode::Regex if !long => {
            if let Err(error) = compiles([&spec.text, &spec.content_desc].into_iter(), spec.case_sensitive) {
                issues.error(step, field, error);
            }
        }
        _ => {}
    }
}

/// The names `{name}` in a text stands for (not a pattern's repeat, like `{2,3}`).
pub fn variables_in(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('{').filter_map(|(at, _)| {
        let rest = &text[at + 1..];
        rest.find('}').map(|end| &rest[..end]).filter(|name| crate::ocr::valid_variable(name))
    })
}

/// Are these patterns valid once the values are filled in? `{name}` alone is not: a brace starts a repeat.
fn compiles<'a>(patterns: impl Iterator<Item = &'a String>, case_sensitive: bool) -> Result<(), String> {
    let filled = |pattern: &String| variables_in(pattern).fold(pattern.clone(), |out, name| out.replace(&format!("{{{name}}}"), "0"));
    let query = crate::ocr::TextQuery { texts: patterns.map(filled).collect(), mode: "regex".into(), case_sensitive };
    crate::ocr::compile(&query).map(|_| ())
}

/// Every text of a step a stored value is filled into, with its field and whether it is a pattern.
fn texts_of(step: &Step) -> Vec<(String, &str, bool)> {
    fn of<'a>(out: &mut Vec<(String, &'a str, bool)>, target: Target<'a>, prefix: &str) {
        if let Some(m) = target.matching {
            out.extend(m.texts.iter().map(|t| (format!("{prefix}match.texts"), t.as_str(), m.mode == MatchMode::Regex)));
        }
        if let Some(n) = target.node {
            let pattern = n.mode == MatchMode::Regex;
            out.extend([(&n.text, pattern), (&n.content_desc, pattern), (&n.resource_id, false)].map(|(t, p)| (format!("{prefix}node"), t.as_str(), p)));
        }
    }
    let mut out = Vec::new();
    of(&mut out, step.target(), "");
    for (i, rule) in step.rules.iter().enumerate() {
        of(&mut out, rule.target(), &format!("rules[{i}]."));
    }
    if let Some(Action::Text { value }) = &step.action {
        out.push(("action.value".into(), value, false));
    }
    if let Some(Action::Screenshot { tag, subfolder, discord_caption, .. }) = &step.action {
        out.extend([("action.tag", tag), ("action.subfolder", subfolder), ("action.discordCaption", discord_caption)].map(|(field, text)| (field.into(), text.as_str(), false)));
    }
    out
}

fn variables(flow: &Flow, issues: &mut Issues) {
    let mut stored: HashSet<&str> = HashSet::new();
    for step in &flow.steps {
        if let Some(Action::SaveText { variable }) = &step.action {
            if !crate::ocr::valid_variable(variable) {
                issues.error(Some(&step.id), "action.variable", "a name has letters, digits and _, at most 32, and does not start with a digit");
            } else if step.enabled {
                stored.insert(variable);
            }
        }
    }
    if stored.len() > MAX_VARIABLES {
        issues.error(None, "steps", format!("a flow keeps at most {MAX_VARIABLES} values"));
    }
    let shoots = |step: &Step| matches!(step.action, Some(Action::Screenshot { .. }));
    if flow.steps.iter().any(shoots) {
        for step in &flow.steps {
            if let Some(Action::SaveText { variable }) = step.action.as_ref().filter(|_| step.enabled) {
                if SHOT_WORDS.contains(&variable.as_str()) {
                    issues.warn(Some(&step.id), "action.variable", format!("in a screenshot step {{{variable}}} is ADBoard's own value, not this one: use another name"));
                }
            }
        }
    }
    for step in &flow.steps {
        for (field, text, pattern) in texts_of(step) {
            let given = |name: &str| stored.contains(name) || (shoots(step) && SHOT_WORDS.contains(&name));
            for name in variables_in(text).filter(|name| !given(name)) {
                if pattern {
                    issues.error(Some(&step.id), field.clone(), format!("no step saves a value as {name}, so {{{name}}} means nothing in this pattern"));
                } else {
                    issues.warn(Some(&step.id), field.clone(), format!("no step saves a value as {name}, so {{{name}}} stays as it is written"));
                }
            }
        }
        if let Some(Action::OpenApp { activity, .. }) = &step.action {
            if variables_in(activity).next().is_some() {
                issues.warn(Some(&step.id), "action.activity", "saved values are not filled in here");
            }
        }
    }
}

fn check_match(spec: &MatchSpec, field: &str, step: Option<&str>, issues: &mut Issues) {
    let texts = format!("{field}.texts");
    if spec.texts.len() > MAX_TEXTS {
        issues.error(step, texts.clone(), format!("more than {MAX_TEXTS} texts"));
    }
    if !spec.texts.iter().any(|t| !t.trim().is_empty()) {
        issues.error(step, texts.clone(), "enter the text to look for");
    }
    // The length cap also bounds regex patterns; the `regex` crate matches in
    // linear time, so no pattern can backtrack without end.
    if spec.texts.iter().any(|t| t.chars().count() > MAX_TEXT_CHARS) {
        issues.error(step, texts.clone(), format!("a text is longer than {MAX_TEXT_CHARS} characters"));
    } else if spec.mode == MatchMode::Regex {
        if let Err(error) = compiles(spec.texts.iter(), spec.case_sensitive) {
            issues.error(step, texts, error);
        }
    }
    for (name, value) in [("minConfidence", spec.min_confidence), ("minSimilarity", spec.min_similarity)] {
        if !(0.0..=1.0).contains(&value) {
            issues.error(step, format!("{field}.{name}"), "between 0 and 1");
        }
    }
    if spec.min_confidence > 0.0 && !crate::ocr::chosen().reports_confidence() {
        issues.warn(step, format!("{field}.minConfidence"), "the built-in text engine (ocrs) reports no confidence, so this has no effect with it. PaddleOCR does: Settings → Text reading");
    }
    if spec.mode == MatchMode::Fuzzy && spec.min_similarity < 0.6 {
        issues.warn(step, format!("{field}.minSimilarity"), "below 0.6 almost anything matches");
    }
}

fn check_action(action: &Action, step: Option<&str>, issues: &mut Issues) {
    let unit = |p: &Point| p.x.is_finite() && p.y.is_finite() && (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y);
    let offset = |p: &Point| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 1.0 && p.y.abs() <= 1.0;
    match action {
        Action::TapMatch { offset: o } => {
            if !offset(o) {
                issues.error(step, "action.offset", "an offset is between −1 and 1");
            }
        }
        Action::LongPressMatch { offset: o, duration_ms } => {
            if !offset(o) {
                issues.error(step, "action.offset", "an offset is between −1 and 1");
            }
            issues.range(step, "action.durationMs", *duration_ms, MIN_LONG_PRESS_MS, MAX_PRESS_MS);
        }
        Action::Tap { point, duration_ms } => {
            if !unit(point) {
                issues.error(step, "action.point", "a point is between 0 and 1");
            }
            issues.range(step, "action.durationMs", *duration_ms, MIN_TAP_MS, MAX_PRESS_MS);
        }
        Action::Swipe { from, to, duration_ms } => {
            if !unit(from) || !unit(to) {
                issues.error(step, "action.from", "a point is between 0 and 1");
            }
            issues.range(step, "action.durationMs", *duration_ms, MIN_SWIPE_MS, MAX_PRESS_MS);
        }
        Action::Text { value } => {
            if value.is_empty() {
                issues.error(step, "action.value", "enter the text to type");
            } else if value.len() > MAX_TYPED_BYTES {
                issues.error(step, "action.value", format!("longer than {MAX_TYPED_BYTES} bytes"));
            } else if value.chars().any(char::is_control) {
                issues.error(step, "action.value", "no line breaks or control characters: use a key step for ENTER or TAB");
            }
        }
        Action::Key { key } => {
            if key_code(key).is_none() {
                let names: Vec<&str> = KEYS.iter().map(|(k, _)| *k).collect();
                issues.error(step, "action.key", format!("“{key}” is not an allowed key ({})", names.join(", ")));
            }
        }
        Action::OpenApp { package_name, activity, .. } => {
            if !crate::device_ops::valid_package(package_name) {
                issues.error(step, "action.packageName", "not a package name");
            } else if !activity.trim().is_empty() {
                if let Err(error) = crate::device_ops::am_start_command(package_name, activity.trim()) {
                    issues.error(step, "action.activity", error);
                }
            }
        }
        Action::Wait { ms } => issues.range(step, "action.ms", *ms, 0, MAX_TIMEOUT_MS),
        Action::Screenshot { tag, subfolder, discord_caption, discord_cooldown_secs, .. } => {
            let texts = [("action.tag", tag, MAX_TAG_CHARS), ("action.subfolder", subfolder, MAX_SUBFOLDER_CHARS), ("action.discordCaption", discord_caption, MAX_CAPTION_CHARS)];
            for (field, text, most) in texts {
                if text.chars().count() > most {
                    issues.error(step, field, format!("longer than {most} characters"));
                }
                if text.chars().any(char::is_control) {
                    issues.error(step, field, "no line breaks or control characters");
                }
                // Anyone who can read the macro could post there.
                if text.to_ascii_lowercase().contains("/api/webhooks/") {
                    issues.error(step, field, "a webhook address does not belong in a macro: set Discord up in Settings, Notifications");
                }
            }
            if tag.contains(['/', '\\']) {
                issues.error(step, "action.tag", "a name has no slashes: use the subfolder for folders");
            }
            if let Err(why) = super::shots::check_subfolder(subfolder) {
                issues.error(step, "action.subfolder", why);
            }
            issues.range(step, "action.discordCooldownSecs", *discord_cooldown_secs, 0, MAX_DISCORD_COOLDOWN_SECS);
        }
        // Its name is checked with the others (`variables`).
        Action::SaveText { .. } | Action::None => {}
    }
}

/// Where a step can lead, as positions among the enabled steps.
fn leads_to(steps: &[&Step], at: usize, position: &HashMap<&str, usize>) -> Vec<usize> {
    let step = steps[at];
    let mut ways: Vec<&Transition> = match step.kind {
        StepKind::Act | StepKind::Assert => vec![&step.on_success, &step.on_timeout, &step.on_error],
        StepKind::Action => vec![&step.on_success, &step.on_error],
        StepKind::Branch => vec![&step.on_timeout, &step.on_error],
    };
    ways.extend(step.rules.iter().map(|r| &r.then));
    ways.into_iter()
        .filter_map(|t| match t.go {
            Go::Next => (at + 1 < steps.len()).then_some(at + 1),
            Go::Step => t.step_id.as_deref().and_then(|id| position.get(id).copied()),
            Go::End | Go::Fail => None,
        })
        .collect()
}

/// Unreachable steps and loops.
fn graph(flow: &Flow, issues: &mut Issues) {
    let steps: Vec<&Step> = flow.steps.iter().filter(|s| s.enabled).collect();
    let position: HashMap<&str, usize> = steps.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    let edges: Vec<Vec<usize>> = (0..steps.len()).map(|i| leads_to(&steps, i, &position)).collect();

    // Depth-first from the first step: what is reached, and whether any path comes back on itself.
    let mut seen = HashSet::new();
    let mut open = HashSet::new();
    let mut looping = None;
    let mut stack = vec![(0usize, 0usize)];
    seen.insert(0);
    open.insert(0);
    while let Some((node, next)) = stack.pop() {
        match edges[node].get(next) {
            Some(&to) => {
                stack.push((node, next + 1));
                if open.contains(&to) {
                    looping.get_or_insert(to);
                } else if seen.insert(to) {
                    open.insert(to);
                    stack.push((to, 0));
                }
            }
            None => {
                open.remove(&node);
            }
        }
    }
    for (i, step) in steps.iter().enumerate() {
        if !seen.contains(&i) {
            issues.warn(Some(&step.id), "id", "no path leads to this step");
        }
    }
    if let Some(at) = looping {
        let steps_cap = flow.limits.max_steps.unwrap_or_default();
        let seconds = flow.limits.max_runtime_ms.unwrap_or_default() / 1000;
        issues.warn(Some(&steps[at].id), "id", format!("the flow can loop here; a run stops after {steps_cap} steps or {seconds} s"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flow(steps: Value) -> Value {
        json!({ "schema": 2, "limits": { "maxSteps": 100, "maxRuntimeMs": 60000 }, "steps": steps })
    }

    fn act(id: &str) -> Value {
        json!({ "id": id, "kind": "act", "match": { "texts": ["OK"] }, "action": { "type": "tapMatch" } })
    }

    fn errors(value: Value) -> Vec<String> {
        parse(&value).expect_err("should be refused").into_iter().filter(|i| i.level == Level::Error).map(|i| format!("{}: {}", i.field, i.message)).collect()
    }

    fn has(list: &[String], needle: &str) -> bool {
        list.iter().any(|e| e.contains(needle))
    }

    #[test]
    fn a_full_flow_is_accepted_with_defaults_filled_in() {
        let value = flow(json!([
            { "id": "a", "kind": "act", "roi": { "x": 0, "y": 0.5, "width": 1, "height": 0.5 }, "match": { "texts": ["Sign in"], "mode": "fuzzy" }, "action": { "type": "tapMatch", "offset": { "x": 0, "y": 0.01 } } },
            { "id": "b", "kind": "assert", "expect": "absent", "match": { "texts": ["Sign in"], "mode": "substring" } },
            { "id": "c", "kind": "branch", "rules": [{ "match": { "texts": ["Update"] }, "then": { "go": "step", "stepId": "d" } }], "onTimeout": { "go": "end" } },
            { "id": "d", "kind": "action", "action": { "type": "key", "key": "BACK" } }
        ]));
        let (parsed, warnings) = parse(&value).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(parsed.limits.max_frame_age_ms, DEFAULT_FRAME_AGE_MS);
        assert_eq!((parsed.steps[0].poll_ms, parsed.steps[0].timeout_ms, parsed.steps[0].on_timeout.go), (500, 15_000, Go::Fail));
        assert_eq!(parsed.steps[1].matching.as_ref().unwrap().mode, MatchMode::Contains, "substring is contains");
        // What is written back reads the same.
        let again = serde_json::to_value(&parsed).unwrap();
        assert_eq!(parse(&again).unwrap().0, parsed);
    }

    #[test]
    fn caps_are_required() {
        let value = json!({ "schema": 2, "steps": [act("a")] });
        let list = errors(value);
        assert!(has(&list, "limits.maxSteps") && has(&list, "limits.maxRuntimeMs"), "{list:?}");
        let zero = json!({ "schema": 2, "limits": { "maxSteps": 0, "maxRuntimeMs": 10 }, "steps": [act("a")] });
        let list = errors(zero);
        assert!(has(&list, "0 is outside") && has(&list, "10 is outside"), "{list:?}");
    }

    #[test]
    fn bad_areas_and_points_are_refused() {
        for roi in [json!({"x":0,"y":0,"width":0,"height":1}), json!({"x":0.5,"y":0,"width":0.6,"height":1}), json!({"x":-0.1,"y":0,"width":0.2,"height":0.2})] {
            let mut step = act("a");
            step["roi"] = roi.clone();
            assert!(has(&errors(flow(json!([step]))), "roi"), "{roi}");
        }
        let tap = json!({ "id": "a", "kind": "action", "action": { "type": "tap", "point": { "x": 1.2, "y": 0 } } });
        assert!(has(&errors(flow(json!([tap]))), "action.point"));
    }

    #[test]
    fn dangling_disabled_and_duplicate_targets_are_refused() {
        let mut a = act("a");
        a["onSuccess"] = json!({ "go": "step", "stepId": "nowhere" });
        assert!(has(&errors(flow(json!([a]))), "does not exist"));
        let mut a = act("a");
        a["onTimeout"] = json!({ "go": "step", "stepId": "b" });
        let mut b = act("b");
        b["enabled"] = json!(false);
        assert!(has(&errors(flow(json!([a, b]))), "turned off"));
        assert!(has(&errors(flow(json!([act("a"), act("a")]))), "two steps have this id"));
    }

    #[test]
    fn unsafe_or_broken_patterns_are_refused() {
        let mut step = act("a");
        step["match"] = json!({ "texts": ["(unclosed"], "mode": "regex" });
        assert!(has(&errors(flow(json!([step.clone()]))), "not a valid pattern"));
        step["match"] = json!({ "texts": ["a".repeat(201)], "mode": "regex" });
        assert!(has(&errors(flow(json!([step.clone()]))), "longer than 200"));
        // Compiles to something far over the size cap.
        step["match"] = json!({ "texts": ["(a{1000}){1000}{1000}"], "mode": "regex" });
        assert!(has(&errors(flow(json!([step]))), "not a valid pattern"));
    }

    #[test]
    fn unknown_fields_and_kinds_are_refused_and_name_their_step() {
        let mut step = act("a");
        step["colour"] = json!("red");
        let issues = parse(&flow(json!([step]))).unwrap_err();
        assert_eq!(issues[0].step_id.as_deref(), Some("a"));
        assert!(issues[0].message.contains("colour"), "{issues:?}");
        let mut action = act("a");
        action["action"] = json!({ "type": "shell", "command": "reboot" });
        assert!(parse(&flow(json!([action]))).is_err());
        let mut extra = act("a");
        extra["action"] = json!({ "type": "tapMatch", "command": "reboot" });
        assert!(parse(&flow(json!([extra]))).is_err(), "unknown fields inside an action too");
    }

    #[test]
    fn text_keys_and_apps_are_allowlisted() {
        let action = |a: Value| flow(json!([{ "id": "a", "kind": "action", "action": a }]));
        assert!(has(&errors(action(json!({ "type": "key", "key": "POWER" }))), "not an allowed key"));
        assert!(has(&errors(action(json!({ "type": "text", "value": "a\nb" }))), "control characters"));
        assert!(has(&errors(action(json!({ "type": "text", "value": "é".repeat(151) }))), "300 bytes"));
        assert!(has(&errors(action(json!({ "type": "openApp", "packageName": "a.b; reboot" }))), "not a package name"));
        assert!(has(&errors(action(json!({ "type": "openApp", "packageName": "a.b", "activity": ".Main; reboot" }))), "action.activity"));
        assert!(parse(&action(json!({ "type": "text", "value": "it's $HOME `x`" }))).is_ok(), "typed over the control socket, not a shell");
    }

    #[test]
    fn a_step_only_takes_what_its_kind_uses() {
        let assert_with_action = json!([{ "id": "a", "kind": "assert", "match": { "texts": ["x"] }, "action": { "type": "key", "key": "BACK" } }]);
        assert!(has(&errors(flow(assert_with_action)), "only checks"));
        let anchored_action = json!([{ "id": "a", "kind": "action", "action": { "type": "tapMatch" } }]);
        assert!(has(&errors(flow(anchored_action)), "no matched text"));
        let empty_branch = json!([{ "id": "a", "kind": "branch" }]);
        assert!(has(&errors(flow(empty_branch)), "needs 1–10 rules"));
        let no_match = json!([{ "id": "a", "kind": "act" }]);
        assert!(has(&errors(flow(no_match)), "enter the text"));
    }

    #[test]
    fn each_way_of_looking_needs_its_own_settings() {
        let png = {
            let image = crate::ocr::RgbImage { width: 40, height: 40, pixels: (0..4800u32).map(|i| (i * 37 % 251) as u8).collect() };
            super::template::cut(&image, crate::ocr::Area::FULL).unwrap().0
        };
        let step = |change: Value| {
            let mut s = act("a");
            for (key, value) in change.as_object().unwrap() {
                s[key] = value.clone();
            }
            flow(json!([s]))
        };
        let template = json!({ "image": png, "screenWidth": 1080, "screenHeight": 2400 });
        assert!(parse(&step(json!({ "find": "templateMatch", "match": null, "template": template }))).is_ok());
        assert!(parse(&step(json!({ "find": "uiNode", "match": null, "node": { "resourceId": "login" } }))).is_ok());
        assert!(parse(&step(json!({ "find": "uiNode", "node": { "text": "Log in" } }))).is_ok(), "with a text as fallback");
        for (change, why) in [
            (json!({ "find": "templateMatch", "match": null }), "choose the picture"),
            (json!({ "find": "templateMatch", "template": template }), "has no text"),
            (json!({ "find": "templateMatch", "match": null, "template": { "image": "aGVsbG8=", "screenWidth": 1, "screenHeight": 1 } }), "not a PNG"),
            (json!({ "find": "templateMatch", "match": null, "template": { "image": png, "screenWidth": 0, "screenHeight": 1 } }), "size of the screen"),
            (json!({ "find": "templateMatch", "match": null, "template": { "image": png, "screenWidth": 1, "screenHeight": 1, "scaleTolerance": 3 } }), "between 0 and 0.5"),
            (json!({ "find": "templateMatch", "match": null, "template": template, "action": { "type": "saveText", "variable": "x" } }), "no text to save"),
            (json!({ "template": template }), "only a step that looks for a picture"),
            (json!({ "find": "uiNode", "match": null }), "name the element"),
            (json!({ "find": "uiNode", "match": null, "node": {} }), "name the element"),
            (json!({ "find": "uiNode", "match": null, "node": { "text": "(", "mode": "regex" } }), "not a valid pattern"),
            (json!({ "find": "uiNode", "match": null, "node": { "text": "a", "mode": "fuzzy" } }), "exact texts"),
            (json!({ "find": "smell" }), "unknown variant"),
            (json!({ "action": { "type": "saveText", "variable": "9 lives" } }), "a name has letters"),
        ] {
            let found = errors(step(change.clone()));
            assert!(has(&found, why), "{change}: {found:?}");
        }
        let branch = json!([{ "id": "b", "kind": "branch", "rules": [{ "find": "uiNode", "node": { "text": "a" }, "then": { "go": "end" } }, { "then": { "go": "next" } }] }]);
        let found = errors(flow(branch));
        assert!(found.len() == 1 && has(&found, "rules[1].match: enter the text"), "{found:?}");
        // Saving without a text reads the whole area; a flow of before is written as before.
        assert!(parse(&step(json!({ "match": null, "action": { "type": "saveText", "variable": "all" } }))).is_ok());
        let (old, _) = parse(&flow(json!([act("a")]))).unwrap();
        let written = serde_json::to_string(&old).unwrap();
        assert!(!written.contains("find") && !written.contains("template") && !written.contains("node"), "{written}");
    }

    #[test]
    fn a_name_nobody_saves_is_pointed_out() {
        let steps = json!([
            { "id": "a", "kind": "act", "match": { "texts": ["Code (\\d{2,4})"], "mode": "regex" }, "action": { "type": "saveText", "variable": "code" } },
            { "id": "b", "kind": "action", "action": { "type": "text", "value": "{code} {pin}" } },
            { "id": "c", "kind": "action", "action": { "type": "openApp", "packageName": "com.example.app", "activity": ".Main --es c {code}" } }
        ]);
        let (_, warnings) = parse(&flow(steps)).unwrap();
        let said: Vec<_> = warnings.iter().map(|w| (w.step_id.as_deref().unwrap(), w.message.as_str())).collect();
        assert_eq!(said.len(), 2, "{said:?}");
        let pattern = json!([{ "id": "a", "kind": "act", "match": { "texts": ["^{pin}$"], "mode": "regex" }, "action": { "type": "none" } }]);
        assert!(has(&errors(flow(pattern)), "no step saves a value as pin"));
        assert!(said[0].0 == "b" && said[0].1.contains("as pin") && said[1].0 == "c" && said[1].1.contains("not filled in"), "{said:?}");
    }

    #[test]
    fn loops_and_unreachable_steps_warn() {
        let mut a = act("a");
        a["onSuccess"] = json!({ "go": "end" });
        let (_, warnings) = parse(&flow(json!([a, act("b")]))).unwrap();
        assert!(warnings.iter().any(|w| w.step_id.as_deref() == Some("b") && w.message.contains("no path")), "{warnings:?}");
        let mut b = act("b");
        b["onTimeout"] = json!({ "go": "step", "stepId": "a" });
        let (_, warnings) = parse(&flow(json!([act("a"), b]))).unwrap();
        assert!(warnings.iter().any(|w| w.message.contains("can loop") && w.message.contains("100 steps")), "{warnings:?}");
        let mut c = act("a");
        c["match"]["minConfidence"] = json!(0.5);
        let (_, warnings) = parse(&flow(json!([c]))).unwrap();
        assert!(warnings.iter().any(|w| w.message.contains("no confidence")));
    }
}
