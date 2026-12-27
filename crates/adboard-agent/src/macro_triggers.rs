//! Schedules that wait for something to happen instead of a time: a phone connects, an app crashes, or somebody calls a
//! web address (a webhook).
//!
//! They are entries of `macro-schedules` with `kind: "event"`, beside the timed ones, and play the same way. `at` is a
//! date far away, so an older ADBoard, which knows only times, waits for ever instead of starting the macro. One entry
//! starts at most once per cooldown (for a phone event: per phone), and a phone event plays only on the phone it is
//! about, after a pause in which the phone has to stay connected.
//!
//! A webhook address holds a random key. Only its hash is kept (`config/macro-hooks.json`), not in the schedules, which
//! every browser of a Global Admin has a copy of.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use adboard_protocol::{DeviceStatus, Role};
use serde::Deserialize;
use serde_json::Value;

use crate::device_manager::AppState;
use crate::events::{now_ms, Event};
use crate::macro_automation::{self, note_result};
use crate::{shared_store, users::sha256_hex};

pub const MIN_COOLDOWN_SECS: u64 = 10;
const DEFAULT_COOLDOWN_SECS: u64 = 300;
const MAX_COOLDOWN_SECS: u64 = 86_400;
const DEFAULT_DELAY_SECS: u64 = 10;
const MAX_DELAY_SECS: u64 = 600;
const QUEUE: usize = 256;
const HOOKS_FILE: &str = "macro-hooks.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum On {
    Connected,
    Crash,
    Webhook,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trigger {
    on: On,
    /// Phone events: how long the phone has to stay connected first.
    #[serde(default)]
    delay_secs: Option<u64>,
    #[serde(default)]
    cooldown_secs: Option<u64>,
    /// Crashes: only of this app.
    #[serde(default)]
    package: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    kind: String,
    #[serde(default)]
    tab_id: String,
}

/// An entry of `macro-schedules` that waits for an event.
#[derive(Debug, Clone, Deserialize)]
struct Entry {
    id: String,
    kind: String,
    #[serde(default = "yes")]
    enabled: bool,
    target: Target,
    event: Trigger,
}

fn yes() -> bool {
    true
}

impl Entry {
    fn delay(&self) -> u64 {
        self.event.delay_secs.unwrap_or(DEFAULT_DELAY_SECS).min(MAX_DELAY_SECS)
    }
    fn cooldown(&self) -> u64 {
        self.event.cooldown_secs.unwrap_or(DEFAULT_COOLDOWN_SECS).clamp(MIN_COOLDOWN_SECS, MAX_COOLDOWN_SECS)
    }
}

fn entries(list: &Value) -> Vec<Entry> {
    // Timed entries have no `event` and do not parse.
    list.as_array().into_iter().flatten().filter_map(|v| serde_json::from_value::<Entry>(v.clone()).ok()).filter(|e| e.kind == "event" && e.enabled).collect()
}

fn stored() -> Vec<Entry> {
    shared_store::store().get("macro-schedules").map(|s| entries(&s.value)).unwrap_or_default()
}

/// When each entry last started, per phone (empty for a webhook).
#[derive(Default)]
struct Fired(Mutex<HashMap<(String, String), u64>>);

impl Fired {
    /// May this start now? A yes counts as started.
    fn claim(&self, entry: &Entry, phone: &str, now: u64) -> bool {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Nothing waits longer than the longest cooldown.
        all.retain(|_, at| now.saturating_sub(*at) < MAX_COOLDOWN_SECS * 1000);
        let key = (entry.id.clone(), phone.to_string());
        if all.get(&key).is_some_and(|at| now < at + entry.cooldown() * 1000) {
            return false;
        }
        all.insert(key, now);
        true
    }
}

fn fired() -> &'static Fired {
    static FIRED: OnceLock<Fired> = OnceLock::new();
    FIRED.get_or_init(Default::default)
}

/// Is `event` what `entry` waits for? Another computer's phones count too: they are played on through its ADBoard.
fn waits_for(entry: &Entry, event: &Event) -> bool {
    match entry.event.on {
        On::Connected => matches!(event.kind.as_str(), "device.connected" | "device.reconnected"),
        On::Crash => {
            let wanted = entry.event.package.as_deref().map(str::trim).filter(|p| !p.is_empty());
            event.kind == "app.crashed" && wanted.is_none_or(|p| event.meta.get("package").and_then(Value::as_str) == Some(p))
        }
        On::Webhook => false,
    }
}

/* ------------------------------ phone events ------------------------------ */

fn queue() -> &'static OnceLock<tokio::sync::mpsc::Sender<Event>> {
    static QUEUE: OnceLock<tokio::sync::mpsc::Sender<Event>> = OnceLock::new();
    &QUEUE
}

/// Something happened. Called for every event; almost all are not looked at further.
pub fn offer(event: &Event) {
    if event.device_id.is_some() && matches!(event.kind.as_str(), "device.connected" | "device.reconnected" | "app.crashed") {
        if let Some(queue) = queue().get() {
            let _ = queue.try_send(event.clone());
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
            let Some(phone) = event.device_id.clone() else { continue };
            for entry in stored().into_iter().filter(|e| waits_for(e, &event)) {
                // A macro that is not for this phone does not use up a cooldown.
                let for_this_phone = macro_automation::shared_tab(&entry.target.tab_id).is_some_and(|tab| tab.target_ids.contains(&phone));
                if entry.target.kind == "tab" && for_this_phone && fired().claim(&entry, &phone, now_ms()) {
                    tokio::spawn(play_on(state.clone(), entry, phone.clone(), event.summary.clone()));
                }
            }
        }
    });
}

/// Wait until the phone has been connected for the whole pause, then play. A phone that goes away meanwhile is left
/// alone: its return is a new event.
async fn play_on(state: AppState, entry: Entry, phone: String, cause: String) {
    let online = || async { state.list_devices().await.iter().any(|d| d.id == phone && d.status == DeviceStatus::Online) };
    let until = tokio::time::Instant::now() + Duration::from_secs(entry.delay());
    loop {
        if !online().await {
            return note_result(&entry.id, now_ms(), &format!("Skipped: {cause}, but the phone went away again"));
        }
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        tokio::time::sleep(left.min(Duration::from_secs(1))).await;
    }
    // Changed or turned off during the pause.
    if !stored().iter().any(|e| e.id == entry.id && e.target.tab_id == entry.target.tab_id) {
        return;
    }
    let result = match macro_automation::shared_tab(&entry.target.tab_id) {
        None => "Skipped: tab was deleted".to_string(),
        Some(tab) => {
            let name = tab.name.clone();
            match macro_automation::start_tab(&state, tab, vec![phone], None).await {
                Ok(_) => format!("Started “{name}”: {cause}"),
                Err(error) => format!("Skipped: {error}"),
            }
        }
    };
    note_result(&entry.id, now_ms(), &result);
}

/* ------------------------------ webhooks ------------------------------ */

type Hooks = HashMap<String, String>;

fn hooks() -> &'static Mutex<Option<Hooks>> {
    static HOOKS: Mutex<Option<Hooks>> = Mutex::new(None);
    &HOOKS
}

fn hooks_path() -> std::path::PathBuf {
    crate::data_dir::config_dir().join(HOOKS_FILE)
}

/// Work on the saved hashes; `change` says whether they have to be written.
fn with_hooks<T>(change: impl FnOnce(&mut Hooks) -> (T, bool)) -> Result<T, String> {
    let mut slot = hooks().lock().unwrap_or_else(|e| e.into_inner());
    let current = slot.get_or_insert_with(|| std::fs::read(hooks_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
    let mut next = current.clone();
    let (out, changed) = change(&mut next);
    if changed {
        crate::private_file::write_json(&hooks_path(), &next).map_err(|e| format!("cannot save the webhook: {e}"))?;
        *current = next;
    }
    Ok(out)
}

fn all_ids() -> HashSet<String> {
    let list = shared_store::store().get("macro-schedules").map(|s| s.value).unwrap_or(Value::Null);
    list.as_array().into_iter().flatten().filter_map(|s| s.get("id").and_then(Value::as_str).map(str::to_string)).collect()
}

/// The schedules that have a key.
pub fn hook_ids() -> Vec<String> {
    with_hooks(|hooks| (hooks.keys().cloned().collect(), false)).unwrap_or_default()
}

/// A new key for a schedule; an older one stops working. The key is returned once and never again.
pub fn new_hook(schedule: &str) -> Result<String, String> {
    if schedule.is_empty() || schedule.len() > 64 || !schedule.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("not a schedule".into());
    }
    let key = crate::users::random_hex(24);
    let hash = sha256_hex(&key);
    with_hooks(|hooks| {
        // Keys of deleted schedules go now. This one may not have been synced yet, so it is not required to be there.
        let known = all_ids();
        hooks.retain(|id, _| known.contains(id));
        hooks.insert(schedule.to_string(), hash);
        ((), true)
    })?;
    Ok(key)
}

pub fn remove_hook(schedule: &str) -> Result<(), String> {
    with_hooks(|hooks| {
        let had = hooks.remove(schedule).is_some();
        ((), had)
    })
}

fn key_fits(schedule: &str, key: &str) -> bool {
    let hash = with_hooks(|hooks| (hooks.get(schedule).cloned(), false)).ok().flatten();
    // Compared also when there is no such hook, so the time taken does not tell.
    let expected = hash.clone().unwrap_or_else(|| sha256_hex(""));
    crate::api::tokens_match(&sha256_hex(key), &expected) && hash.is_some()
}

#[derive(Debug, PartialEq)]
pub enum Called {
    Started(String),
    /// Right key, but nothing was started, and why.
    Skipped(String),
    /// Unknown schedule or wrong key: the caller is not told which.
    Refused,
}

/// Somebody called a webhook address.
pub async fn call(state: &AppState, schedule: &str, key: &str) -> Called {
    if !key_fits(schedule, key) {
        return Called::Refused;
    }
    let Some(entry) = stored().into_iter().find(|e| e.id == schedule && e.event.on == On::Webhook) else {
        return Called::Skipped("This schedule is turned off or was deleted.".into());
    };
    if state.role() != Role::Controller {
        return Called::Skipped("This ADBoard is in Agent mode and plays no macros.".into());
    }
    let now = now_ms();
    if !fired().claim(&entry, "", now) {
        return Called::Skipped(format!("It started less than {} s ago.", entry.cooldown()));
    }
    let started = if entry.target.kind == "queue" {
        macro_automation::run_queue(state.clone()).map(|()| "Started the queue".to_string())
    } else {
        match macro_automation::shared_tab(&entry.target.tab_id) {
            None => Err("tab was deleted".to_string()),
            Some(tab) => {
                let name = tab.name.clone();
                macro_automation::start_tab(state, tab, Vec::new(), None).await.map(|report| format!("Started “{name}” on {} phone{}", report.started.len(), if report.started.len() == 1 { "" } else { "s" }))
            }
        }
    };
    let (result, called) = match started {
        Ok(done) => (format!("{done} (webhook)"), Called::Started(done)),
        Err(why) => (format!("Skipped: {why} (webhook)"), Called::Skipped(why)),
    };
    note_result(&entry.id, now, &result);
    called
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Severity;
    use serde_json::json;

    fn entry(id: &str, event: Value) -> Value {
        json!({ "id": id, "kind": "event", "at": 8.64e15, "everyMinutes": 60, "enabled": true, "target": { "kind": "tab", "tabId": "farm" }, "event": event })
    }

    fn event(kind: &str) -> Event {
        Event::new(kind.split('.').next().unwrap(), kind, Severity::Info, "S24 is back online").device("s24", "S24")
    }

    #[test]
    fn timed_and_damaged_entries_are_not_events() {
        let mut off = entry("off", json!({ "on": "connected" }));
        off["enabled"] = json!(false);
        let list = json!([
            { "id": "t", "kind": "every", "at": 1, "everyMinutes": 5, "enabled": true, "target": { "kind": "tab", "tabId": "farm" } },
            entry("a", json!({ "on": "connected" })),
            entry("b", json!({ "on": "full moon" })),
            off,
            "junk",
        ]);
        assert_eq!(entries(&list).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(entries(&Value::Null).is_empty());
        // The timed scheduler of this and of older versions never starts one.
        for far in [1u64, 1_900_000_000_000] {
            assert!(macro_automation::next_run_at(&list[1], far).is_none_or(|at| at > far + 1_000_000_000_000));
        }
    }

    #[test]
    fn an_entry_waits_for_its_event_only() {
        let one = |event: Value| entries(&json!([entry("a", event)])).remove(0);
        let crash = event("app.crashed").meta("package", "com.game");
        let connected = one(json!({ "on": "connected" }));
        assert!(waits_for(&connected, &event("device.connected")) && waits_for(&connected, &event("device.reconnected")));
        assert!(!waits_for(&connected, &event("device.disconnected")) && !waits_for(&connected, &crash));
        assert!(waits_for(&one(json!({ "on": "crash" })), &crash));
        assert!(waits_for(&one(json!({ "on": "crash", "package": " " })), &crash));
        assert!(!waits_for(&one(json!({ "on": "crash", "package": "com.other" })), &crash));
        assert!(!waits_for(&one(json!({ "on": "webhook" })), &crash));
    }

    #[test]
    fn a_flapping_phone_starts_it_once_per_cooldown() {
        let fired = Fired::default();
        let one = |id: &str, event: Value| entries(&json!([entry(id, event)])).remove(0);
        let a = one("a", json!({ "on": "connected", "cooldownSecs": 60 }));
        let start = 1_000_000_000;
        // Every five seconds for five minutes.
        let started = (0..60).filter(|n| fired.claim(&a, "s24", start + n * 5_000)).count();
        assert_eq!(started, 5);
        assert!(fired.claim(&a, "s23", start), "each phone has its own");
        assert!(fired.claim(&one("b", json!({ "on": "connected" })), "s24", start), "and each entry");
        // Without a cooldown there is the usual one, and never none at all.
        assert_eq!(one("c", json!({ "on": "crash" })).cooldown(), DEFAULT_COOLDOWN_SECS);
        assert_eq!(one("c", json!({ "on": "crash", "cooldownSecs": 0 })).cooldown(), MIN_COOLDOWN_SECS);
        assert_eq!(one("c", json!({ "on": "crash", "delaySecs": 9999 })).delay(), MAX_DELAY_SECS);
    }
}
