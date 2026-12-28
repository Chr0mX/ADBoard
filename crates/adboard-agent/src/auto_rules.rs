//! Automatic actions: when something happens to a phone, do one thing about it.
//!
//! A Global Admin writes rules (`config/rules.json`): an event, optionally only for some phones or groups, and one
//! action. Everything is off until it is turned on. A rule cannot run in circles:
//!
//! * after it ran for a phone it leaves that phone alone for its cooldown (at least a minute);
//! * it runs at most so many times an hour for one phone, and says so in the history when that limit stops it;
//! * it never runs twice at once for the same phone, and its own events start nothing.
//!
//! What happened in the last hour is read back from the history at the start, so restarting ADBoard does not reset the
//! limits. [`Engine::decide`] holds these decisions and is pure; [`spawn`] feeds it events and carries out the actions.
//! Rules rest while this ADBoard is an agent: its controller gets the events and has its own.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use adboard_protocol::{DeviceCommandRequest, DeviceStatus, Role};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::device_manager::AppState;
use crate::events::{self, now_ms, Event, Severity};

pub const FILE_NAME: &str = "rules.json";
pub const MIN_COOLDOWN_SECS: u32 = 60;
pub const MAX_COOLDOWN_SECS: u32 = 86_400;
pub const MAX_PER_HOUR: u32 = 20;
pub const MAX_RULES: usize = 50;
const HOUR_MS: u64 = 3_600_000;
/// Events waiting to be looked at; more than this at once are dropped.
const QUEUE: usize = 256;

/// What can start a rule: event kinds that are about one phone.
pub const TRIGGERS: &[&str] = &[
    "app.crashed",
    "macro.failed",
    "scrcpy.failed",
    "health.stream_stalled",
    "health.fps_low",
    "health.battery_hot",
    "health.battery_low",
    "health.storage_low",
    "device.connected",
    "device.reconnected",
    "device.disconnected",
    "device.offline_long",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Trigger {
    pub kind: String,
    /// Only these phones, or phones in these groups; every phone when both are empty.
    pub devices: Vec<String>,
    pub groups: Vec<String>,
    /// `app.crashed`: only this app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Action {
    /// Close and open an app (the one that crashed when no package is given).
    Relaunch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        package: Option<String>,
    },
    /// Start the live screen again.
    RestartVideo,
    /// Ask ADB for a new connection to the phone.
    ReconnectAdb,
    /// Stop the macro that failed wherever it plays and turn its schedules off.
    PauseMacro,
    /// Play a saved Shell Automation script on the phone.
    RunScript { script_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub trigger: Trigger,
    pub action: Action,
    pub cooldown_secs: u32,
    pub max_per_hour: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Nothing runs until this is on.
    pub enabled: bool,
    pub rules: Vec<Rule>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Rule {
    pub fn check(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
            return Err("A rule needs a name of up to 60 characters".into());
        }
        let wrong = |why: &str| Err(format!("“{name}”: {why}"));
        if !valid_id(&self.id) {
            return wrong("the id is not valid");
        }
        if !TRIGGERS.contains(&self.trigger.kind.as_str()) {
            return wrong("choose what starts it");
        }
        if self.trigger.devices.len() > 500 || self.trigger.groups.len() > 100 {
            return wrong("too many phones or groups");
        }
        if self.trigger.package.as_deref().is_some_and(|p| !crate::device_ops::valid_package(p)) {
            return wrong("the app that crashed is not a package name");
        }
        if !(MIN_COOLDOWN_SECS..=MAX_COOLDOWN_SECS).contains(&self.cooldown_secs) {
            return wrong("the pause between two runs is 1 minute to 24 hours");
        }
        if !(1..=MAX_PER_HOUR).contains(&self.max_per_hour) {
            return wrong("the limit is 1 to 20 runs an hour");
        }
        match &self.action {
            Action::Relaunch { package: Some(package) } if !crate::device_ops::valid_package(package) => wrong("the app to open is not a package name"),
            Action::Relaunch { package: None } if self.trigger.kind != "app.crashed" => wrong("choose the app to open"),
            Action::PauseMacro if self.trigger.kind != "macro.failed" => wrong("only a failed macro can be paused"),
            Action::RunScript { script_id } if script_id.is_empty() || script_id.len() > 200 => wrong("choose a script"),
            _ => Ok(()),
        }
    }

    fn covers(&self, phone: &str, groups: &[String]) -> bool {
        let t = &self.trigger;
        (t.devices.is_empty() && t.groups.is_empty()) || t.devices.iter().any(|d| d == phone) || t.groups.iter().any(|g| groups.contains(g))
    }

    fn matches(&self, event: &Event, phone: &str, groups: &[String]) -> bool {
        self.enabled
            && self.trigger.kind == event.kind
            && self.covers(phone, groups)
            && self.trigger.package.as_deref().is_none_or(|p| event.meta.get("package").and_then(Value::as_str) == Some(p))
            // Another computer's macros are not in this library.
            && !(self.action == Action::PauseMacro && event.host.is_some())
    }
}

impl Config {
    pub fn check(&self) -> Result<(), String> {
        if self.rules.len() > MAX_RULES {
            return Err(format!("At most {MAX_RULES} rules"));
        }
        let mut ids = HashSet::new();
        for rule in &self.rules {
            rule.check()?;
            if !ids.insert(&rule.id) {
                return Err(format!("“{}” is in the list twice", rule.name.trim()));
            }
        }
        Ok(())
    }
}

/* ------------------------------ decisions ------------------------------ */

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Run(Rule),
    /// The hourly limit stopped it.
    Capped(Rule),
}

/// Runs of one rule on one phone.
#[derive(Debug, Default)]
struct Track {
    /// When it ran in the last hour, oldest first.
    runs: VecDeque<u64>,
    /// The end of the last run; the cooldown counts from here.
    ended: u64,
    busy: bool,
}

/// What a rule did last, for the page.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Standing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_phone: Option<String>,
    /// Runs in the last hour, on all phones.
    pub runs_hour: usize,
    /// Times the hourly limit stopped it since ADBoard started.
    pub capped: u32,
}

#[derive(Default)]
pub struct Engine {
    config: RwLock<Config>,
    path: OnceLock<PathBuf>,
    tracks: Mutex<HashMap<(String, String), Track>>,
    standing: Mutex<HashMap<String, Standing>>,
    /// Counts changes to the rules, so an action that takes long notices them.
    version: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn config(&self) -> Config {
        self.config.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn put(&self, config: Config) {
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = config;
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    /// Is there a rule this event could start? Cheap: asked for every event.
    fn wants(&self, event: &Event) -> bool {
        event.device_id.is_some() && {
            let config = self.config.read().unwrap_or_else(|e| e.into_inner());
            config.enabled && config.rules.iter().any(|r| r.enabled && r.trigger.kind == event.kind)
        }
    }

    /// What to do about `event`. A rule that is told to run counts as running until [`Engine::ended`].
    pub fn decide(&self, event: &Event, groups: &[String], now: u64) -> Vec<Decision> {
        let Some(phone) = event.device_id.as_deref() else { return Vec::new() };
        let config = self.config.read().unwrap_or_else(|e| e.into_inner());
        if !config.enabled {
            return Vec::new();
        }
        let mut tracks = lock(&self.tracks);
        let mut out = Vec::new();
        for rule in config.rules.iter().filter(|r| r.matches(event, phone, groups)) {
            let track = tracks.entry((rule.id.clone(), phone.to_string())).or_default();
            while track.runs.front().is_some_and(|at| at + HOUR_MS <= now) {
                track.runs.pop_front();
            }
            if track.busy || now < track.ended.saturating_add(u64::from(rule.cooldown_secs) * 1000) {
                continue;
            }
            if track.runs.len() >= rule.max_per_hour as usize {
                out.push(Decision::Capped(rule.clone()));
                continue;
            }
            track.runs.push_back(now);
            track.busy = true;
            out.push(Decision::Run(rule.clone()));
        }
        out
    }

    pub fn ended(&self, rule: &str, phone: &str, now: u64) {
        if let Some(track) = lock(&self.tracks).get_mut(&(rule.to_string(), phone.to_string())) {
            track.busy = false;
            track.ended = now;
        }
    }

    /// Take the last hour's runs from the history, as they were before a restart.
    fn remember(&self, history: &[Event]) {
        let mut tracks = lock(&self.tracks);
        for event in history.iter().filter(|e| matches!(e.kind.as_str(), "rule.ran" | "rule.failed") && e.host.is_none()) {
            let (Some(phone), Some(rule)) = (event.device_id.clone(), event.meta.get("ruleId").and_then(Value::as_str)) else { continue };
            let track = tracks.entry((rule.to_string(), phone)).or_default();
            track.runs.push_back(event.at);
            track.ended = track.ended.max(event.at);
        }
    }

    pub fn standing(&self, now: u64) -> HashMap<String, Standing> {
        let mut out = lock(&self.standing).clone();
        for ((rule, _), track) in lock(&self.tracks).iter() {
            let runs = track.runs.iter().filter(|at| **at + HOUR_MS > now).count();
            if runs > 0 {
                out.entry(rule.clone()).or_default().runs_hour += runs;
            }
        }
        out
    }
}

fn engine() -> &'static Arc<Engine> {
    static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
    ENGINE.get_or_init(Default::default)
}

/// Load the rules. A file that cannot be read leaves everything off.
pub fn init() {
    let path = crate::data_dir::config_dir().join(FILE_NAME);
    let config = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Config>(&bytes).map_err(|e| e.to_string()).and_then(|c| c.check().map(|()| c)).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read {FILE_NAME}; automatic actions stay off");
            Config::default()
        }),
        Err(_) => Config::default(),
    };
    let _ = engine().path.set(path);
    engine().put(config);
    let (history, _) = events::log().after(0, 10_000, |e| e.at + HOUR_MS > now_ms() && e.kind.starts_with("rule."));
    engine().remember(&history);
}

/* ------------------------------ settings ------------------------------ */

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub rules: Option<Vec<Rule>>,
}

pub fn config() -> Config {
    engine().config()
}

/// The rules, what they did, and what can be chosen.
pub fn public() -> Value {
    let config = engine().config();
    let scripts: Vec<Value> = crate::script_runner::list().into_iter().map(|(id, name)| serde_json::json!({ "id": id, "name": name })).collect();
    serde_json::json!({
        "enabled": config.enabled,
        "rules": config.rules,
        "status": engine().standing(now_ms()),
        "triggers": TRIGGERS,
        "scripts": scripts,
        "limits": { "minCooldownSecs": MIN_COOLDOWN_SECS, "maxCooldownSecs": MAX_COOLDOWN_SECS, "maxPerHour": MAX_PER_HOUR, "maxRules": MAX_RULES },
    })
}

pub fn update(change: Update) -> Result<Value, String> {
    static SAVING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = lock(&SAVING);
    let before = engine().config();
    let mut config = before.clone();
    if let Some(enabled) = change.enabled {
        config.enabled = enabled;
    }
    if let Some(rules) = change.rules {
        config.rules = rules;
        for rule in &mut config.rules {
            rule.name = rule.name.trim().to_string();
        }
    }
    config.check()?;
    if config != before {
        if let Some(path) = engine().path.get() {
            crate::private_file::write_json(path, &config).map_err(|e| format!("cannot save the rules: {e}"))?;
        }
        let kept: HashSet<&str> = config.rules.iter().map(|r| r.id.as_str()).collect();
        // A rule that is gone takes its last result with it. Its runs stay, for one put back under the same id.
        lock(&engine().standing).retain(|id, _| kept.contains(id.as_str()));
        let what = match (before.enabled, config.enabled) {
            (false, true) => "Automatic actions were turned on".to_string(),
            (true, false) => "Automatic actions were turned off".to_string(),
            _ => format!("The automatic actions were changed ({} of {} on)", config.rules.iter().filter(|r| r.enabled).count(), config.rules.len()),
        };
        engine().put(config);
        events::record(Event::new("system", "rule.changed", Severity::Info, what).source("settings"));
    }
    Ok(public())
}

/* ------------------------------ running ------------------------------ */

fn queue() -> &'static OnceLock<tokio::sync::mpsc::Sender<Event>> {
    static QUEUE: OnceLock<tokio::sync::mpsc::Sender<Event>> = OnceLock::new();
    &QUEUE
}

/// Something happened. Called for every event, also for one the history folds into an earlier line: an app that
/// crashes every minute is one line there, and still has to be opened again.
pub fn offer(event: &Event) {
    if let Some(queue) = queue().get() {
        if engine().wants(event) && queue.try_send(event.clone()).is_err() {
            tracing::warn!(kind = %event.kind, "too many events at once: an automatic action was left out");
        }
    }
}

pub fn spawn(state: AppState) {
    let (sender, mut events) = tokio::sync::mpsc::channel::<Event>(QUEUE);
    if queue().set(sender).is_err() {
        return;
    }
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if state.role() != Role::Controller {
                continue;
            }
            handle(&state, engine(), &event);
        }
    });
}

fn groups_of(phone: &str) -> Vec<String> {
    crate::web_auth::running().map(|auth| auth.access.snapshot().groups_of(phone).into_iter().map(|g| g.id).collect()).unwrap_or_default()
}

fn handle(state: &AppState, engine: &Arc<Engine>, event: &Event) {
    let Some(phone) = event.device_id.clone() else { return };
    let name = event.device_name.clone().unwrap_or_else(|| phone.clone());
    for decision in engine.decide(event, &groups_of(&phone), now_ms()) {
        match decision {
            Decision::Capped(rule) => {
                lock(&engine.standing).entry(rule.id.clone()).or_default().capped += 1;
                let times = if rule.max_per_hour == 1 { "once".to_string() } else { format!("{} times", rule.max_per_hour) };
                events::record(
                    rule_event("rule.capped", Severity::Warning, format!("“{}” did not run on {name}: it already ran {times} this hour", rule.name), &rule, event)
                        .detail(format!("Started by: {}", event.summary)),
                );
            }
            Decision::Run(rule) => {
                let (state, engine, event, phone, name) = (state.clone(), engine.clone(), event.clone(), phone.clone(), name.clone());
                tokio::spawn(async move {
                    let version = engine.version.load(Ordering::SeqCst);
                    let result = act(&state, &rule, &event, &phone, &|| engine.version.load(Ordering::SeqCst) == version).await;
                    let now = now_ms();
                    engine.ended(&rule.id, &phone, now);
                    {
                        let mut standing = lock(&engine.standing);
                        let entry = standing.entry(rule.id.clone()).or_default();
                        (entry.last_at, entry.last_ok, entry.last_phone) = (Some(now), Some(result.is_ok()), Some(name.clone()));
                    }
                    let (kind, severity, summary, detail) = match result {
                        Ok(done) => ("rule.ran", Severity::Info, format!("“{}” ran on {name}: {done}", rule.name), String::new()),
                        Err(error) => ("rule.failed", Severity::Warning, format!("“{}” failed on {name}", rule.name), format!("{error}\n")),
                    };
                    events::record(rule_event(kind, severity, summary, &rule, &event).detail(format!("{detail}Started by: {}", event.summary)));
                });
            }
        }
    }
}

fn rule_event(kind: &str, severity: Severity, summary: String, rule: &Rule, cause: &Event) -> Event {
    let mut event = Event::new("system", kind, severity, summary).source("rules").meta("ruleId", rule.id.as_str()).meta("rule", rule.name.as_str()).meta("trigger", cause.kind.as_str());
    event.device_id = cause.device_id.clone();
    event.device_name = cause.device_name.clone();
    event
}

async fn command(state: &AppState, phone: &str, op: &str, arg: Option<&str>) -> Result<String, String> {
    let request = DeviceCommandRequest { target_ids: vec![phone.into()], op: op.into(), arg: arg.map(str::to_string), arg2: None };
    let result = state.handle_command(request).await?.results.into_iter().next().ok_or("no answer from the phone")?;
    if result.ok {
        Ok(result.output.unwrap_or_default())
    } else {
        Err(result.error.unwrap_or_else(|| "failed".into()))
    }
}

async fn act(state: &AppState, rule: &Rule, event: &Event, phone: &str, keep_going: &(dyn Fn() -> bool + Send + Sync)) -> Result<String, String> {
    if matches!(rule.action, Action::Relaunch { .. } | Action::RestartVideo) && !state.list_devices().await.iter().any(|d| d.id == phone && d.status == DeviceStatus::Online) {
        return Err("the phone is not connected".into());
    }
    match &rule.action {
        Action::Relaunch { package } => {
            let package = package.as_deref().or_else(|| event.meta.get("package").and_then(Value::as_str)).ok_or("the event does not name an app")?;
            command(state, phone, "forceStop", Some(package)).await?;
            command(state, phone, "launch", Some(package)).await?;
            Ok(format!("{package} was closed and opened"))
        }
        Action::RestartVideo => command(state, phone, "reconnect", None).await.map(|_| "the live screen was started again".into()),
        Action::ReconnectAdb => command(state, phone, "restartAdb", None).await.map(|_| "ADB was asked for a new connection".into()),
        Action::PauseMacro => {
            let tab = event.meta.get("tabId").and_then(Value::as_str).ok_or("the event does not name a macro")?;
            let name = event.meta.get("macro").and_then(Value::as_str).unwrap_or("the macro");
            let (stopped, schedules) = crate::macro_automation::pause_macro(tab, &format!("Turned off by the rule “{}”", rule.name))?;
            Ok(match (stopped, schedules) {
                (false, 0) => format!("{name} plays on no other phone and has no schedule"),
                (true, 0) => format!("{name} was stopped"),
                (false, n) => format!("{n} schedule{} of {name} turned off", if n == 1 { "" } else { "s" }),
                (true, n) => format!("{name} was stopped and {n} schedule{} turned off", if n == 1 { "" } else { "s" }),
            })
        }
        Action::RunScript { script_id } => {
            let script = crate::script_runner::load(script_id)?;
            let done = crate::script_runner::play(state, &script, phone, keep_going).await.map_err(|e| format!("{}: {e}", script.name))?;
            Ok(format!("{}, {done}", script.name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(id: &str, kind: &str, action: Action) -> Rule {
        Rule {
            id: id.into(),
            name: format!("Rule {id}"),
            enabled: true,
            trigger: Trigger { kind: kind.into(), ..Default::default() },
            action,
            cooldown_secs: 60,
            max_per_hour: 3,
        }
    }

    fn engine_with(rules: Vec<Rule>) -> Engine {
        let engine = Engine::default();
        engine.put(Config { enabled: true, rules });
        engine
    }

    fn crash(phone: &str, package: &str) -> Event {
        Event::new("app", "app.crashed", Severity::Error, format!("{package} crashed on {phone}")).device(phone, phone).meta("package", package)
    }

    const MIN: u64 = 60_000;

    #[test]
    fn nothing_runs_until_the_rules_and_the_rule_are_on() {
        assert_eq!(Config::default(), Config { enabled: false, rules: vec![] });
        let written: Rule = serde_json::from_value(json!({ "id": "a", "name": "A", "trigger": { "kind": "app.crashed" }, "action": { "type": "relaunch" }, "cooldownSecs": 60, "maxPerHour": 1 })).unwrap();
        assert!(!written.enabled, "a rule without `enabled` is off");
        let engine = engine_with(vec![written]);
        assert!(!engine.wants(&crash("p1", "com.game")));
        assert!(engine.decide(&crash("p1", "com.game"), &[], MIN).is_empty());

        let engine = engine_with(vec![rule("a", "app.crashed", Action::Relaunch { package: None })]);
        engine.put(Config { enabled: false, ..engine.config() });
        assert!(!engine.wants(&crash("p1", "com.game")));
        assert!(engine.decide(&crash("p1", "com.game"), &[], MIN).is_empty());
    }

    #[test]
    fn a_crash_loop_stops_at_the_hourly_limit() {
        let engine = engine_with(vec![rule("a", "app.crashed", Action::Relaunch { package: None })]);
        let (mut ran, mut capped) = (0, 0);
        // An app that crashes every ten seconds for three hours, each action done at once.
        let start = 10 * HOUR_MS;
        for n in 0..(3 * 360) {
            let now = start + n * 10_000;
            for decision in engine.decide(&crash("p1", "com.game"), &[], now) {
                match decision {
                    Decision::Run(_) => {
                        ran += 1;
                        engine.ended("a", "p1", now);
                    }
                    Decision::Capped(_) => capped += 1,
                }
            }
        }
        assert_eq!(ran, 9, "three an hour");
        assert!(capped > 100);
        // Another phone has its own count.
        assert!(matches!(engine.decide(&crash("p2", "com.game"), &[], start + 3 * HOUR_MS)[..], [Decision::Run(_)]));
    }

    #[test]
    fn the_cooldown_counts_from_the_end_and_a_running_rule_waits() {
        let engine = engine_with(vec![rule("a", "app.crashed", Action::Relaunch { package: None })]);
        let now = 10 * HOUR_MS;
        assert_eq!(engine.decide(&crash("p1", "x"), &[], now).len(), 1);
        assert!(engine.decide(&crash("p1", "x"), &[], now + 10 * MIN).is_empty(), "it still runs");
        engine.ended("a", "p1", now + 10 * MIN);
        assert!(engine.decide(&crash("p1", "x"), &[], now + 11 * MIN - 1).is_empty());
        assert_eq!(engine.decide(&crash("p1", "x"), &[], now + 11 * MIN).len(), 1);
    }

    #[test]
    fn a_restart_does_not_reset_the_limits() {
        let engine = engine_with(vec![rule("a", "app.crashed", Action::Relaunch { package: None })]);
        let now = 10 * HOUR_MS;
        let old = |kind: &str, at: u64| Event { at, ..rule_event(kind, Severity::Info, "x".into(), &engine.config().rules[0], &crash("p1", "x")) };
        engine.remember(&[old("rule.ran", now - 30 * MIN), old("rule.failed", now - 20 * MIN), old("rule.capped", now - 15 * MIN), old("rule.ran", now - 10 * MIN)]);
        assert!(matches!(engine.decide(&crash("p1", "x"), &[], now)[..], [Decision::Capped(_)]));
        assert_eq!(engine.standing(now)["a"].runs_hour, 3);
        assert!(matches!(engine.decide(&crash("p1", "x"), &[], now + 31 * MIN)[..], [Decision::Run(_)]), "the oldest run is over an hour ago");
    }

    #[test]
    fn a_rule_looks_only_at_its_phones_groups_and_app() {
        let mut scoped = rule("a", "app.crashed", Action::Relaunch { package: None });
        scoped.trigger = Trigger { kind: "app.crashed".into(), devices: vec!["p1".into()], groups: vec!["g1".into()], package: Some("com.game".into()) };
        let engine = engine_with(vec![scoped]);
        let now = 10 * HOUR_MS;
        assert!(engine.decide(&crash("p1", "com.other"), &[], now).is_empty());
        assert!(engine.decide(&crash("p3", "com.game"), &["g2".into()], now).is_empty());
        assert_eq!(engine.decide(&crash("p1", "com.game"), &[], now).len(), 1);
        assert_eq!(engine.decide(&crash("p2", "com.game"), &["g1".into()], now).len(), 1);
        // An event without a phone, and what the rules say themselves, start nothing.
        assert!(!engine.wants(&Event::new("app", "app.crashed", Severity::Error, "x")));
        assert!(!TRIGGERS.iter().any(|t| t.starts_with("rule.") || t.starts_with("system.")));
        // A macro of another computer is not in this library.
        let engine = engine_with(vec![rule("m", "macro.failed", Action::PauseMacro)]);
        let failed = Event::new("macro", "macro.failed", Severity::Error, "Farm failed").device("p1", "S24").meta("tabId", "t");
        assert!(engine.decide(&Event { host: Some("pc2".into()), ..failed.clone() }, &[], now).is_empty());
        assert_eq!(engine.decide(&failed, &[], now).len(), 1);
    }

    #[test]
    fn a_rule_without_limits_or_with_a_wrong_action_is_refused() {
        let good = rule("a", "app.crashed", Action::Relaunch { package: None });
        assert_eq!(good.check(), Ok(()));
        for (bad, why) in [
            (Rule { cooldown_secs: 0, ..good.clone() }, "pause between two runs"),
            (Rule { cooldown_secs: 59, ..good.clone() }, "pause between two runs"),
            (Rule { max_per_hour: 0, ..good.clone() }, "runs an hour"),
            (Rule { max_per_hour: 21, ..good.clone() }, "runs an hour"),
            (Rule { name: " ".into(), ..good.clone() }, "needs a name"),
            (Rule { id: "../x".into(), ..good.clone() }, "id is not valid"),
            (rule("a", "rule.ran", Action::RestartVideo), "what starts it"),
            (rule("a", "scrcpy.failed", Action::Relaunch { package: None }), "app to open"),
            (rule("a", "scrcpy.failed", Action::Relaunch { package: Some("a;reboot".into()) }), "package name"),
            (rule("a", "scrcpy.failed", Action::PauseMacro), "failed macro"),
            (rule("a", "scrcpy.failed", Action::RunScript { script_id: "".into() }), "choose a script"),
        ] {
            let error = bad.check().unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        assert!(Config { enabled: true, rules: vec![good.clone(), good.clone()] }.check().unwrap_err().contains("twice"));
        // The limits cannot be left out of a saved rule.
        assert!(serde_json::from_value::<Rule>(json!({ "id": "a", "name": "A", "trigger": { "kind": "app.crashed" }, "action": { "type": "restartVideo" }, "maxPerHour": 1 })).is_err());
        assert_eq!(serde_json::to_value(&rule("s", "app.crashed", Action::RunScript { script_id: "m1".into() }).action).unwrap(), json!({ "type": "runScript", "scriptId": "m1" }));
    }

    #[tokio::test]
    async fn an_action_is_carried_out_and_written_down() {
        let state = AppState::new(Role::Controller, "rules-test".into(), "rules-test".into(), 0, None);
        let phone = state.list_devices().await.into_iter().find(|d| d.status == DeviceStatus::Online && !crate::device_manager::is_iphone(d)).expect("a mock phone");
        let unique = format!("rule-{}", uuid::Uuid::new_v4().simple());
        let engine = Arc::new(engine_with(vec![Rule { max_per_hour: 1, ..rule(&unique, "app.crashed", Action::Relaunch { package: None }) }]));
        let event = Event::new("app", "app.crashed", Severity::Error, "com.game crashed").device(&phone.id, &phone.name).meta("package", "com.game");
        let written = |kind: &'static str| {
            let unique = unique.clone();
            move || events::log().after(0, 100, |e| e.kind == kind && e.meta.get("ruleId").and_then(Value::as_str) == Some(unique.as_str())).0
        };
        let (ran, capped) = (written("rule.ran"), written("rule.capped"));
        handle(&state, &engine, &event);
        for _ in 0..100 {
            if !ran().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let line = ran().remove(0);
        assert!(line.summary.contains("com.game was closed and opened"), "{}", line.summary);
        assert_eq!((line.source.as_str(), line.device_id.as_deref()), ("rules", Some(phone.id.as_str())));
        // Over the limit once the cooldown is over: written down, not run.
        lock(&engine.tracks).values_mut().for_each(|t| t.ended = 0);
        handle(&state, &engine, &event);
        assert_eq!((capped().len(), ran().len()), (1, 1));
        assert_eq!(engine.standing(now_ms())[&unique].capped, 1);
    }
}
