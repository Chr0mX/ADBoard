//! Events of other ADBoard computers in the controller's history.
//!
//! An agent says in its hello that it can send events; the controller answers with the last one it has from that host,
//! and the agent sends what came after, then each new one as it happens. A break in the connection therefore loses
//! nothing (up to [`BACKLOG`] events), and nothing arrives twice: the controller keeps a cursor per host, the newest
//! event's id and time. An older controller never asks, so an agent sends it nothing it does not know; an older agent
//! says nothing in its hello and is not asked.
//!
//! The controller already sees phones come and go, live screens fail and the commands it sent itself, so those stay on
//! the agent: only what the agent alone knows is sent ([`worth_sending`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::{self, now_ms, Event, Severity};

/// After a long break only the newest this many are sent.
pub const BACKLOG: usize = 500;
/// Events per frame.
pub const PER_FRAME: usize = 50;
/// Older events are filed, but no longer announced or acted on.
const FRESH_MS: u64 = 10 * 60_000;
/// Only what happened just now starts an automatic rule.
const ACT_MS: u64 = 2 * 60_000;
const CURSORS: &str = ".remote-events.json";

/// Does the controller not know this already?
pub fn worth_sending(event: &Event) -> bool {
    // Never passed on a second time.
    event.host.is_none()
        && matches!(event.category.as_str(), "macro" | "app" | "adb" | "health" | "system")
        // Commands and installs are recorded by the ADBoard they were given to.
        && !matches!(event.source.as_str(), "commands" | "install" | "settings")
}

/// Frames for everything after `after`, oldest first, with the id of the last event looked at.
pub fn frames_after(after: u64) -> (Vec<Vec<Value>>, u64) {
    let log = events::log();
    let (events, latest) = log.after(after, BACKLOG, worth_sending);
    let values: Vec<Value> = events.iter().filter_map(|e| serde_json::to_value(e).ok()).collect();
    (values.chunks(PER_FRAME).map(<[Value]>::to_vec).collect(), latest)
}

/* ------------------------------ controller ------------------------------ */

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Cursor {
    id: u64,
    at: u64,
}

impl Cursor {
    /// Is this event new? An agent whose history was deleted counts from 1 again; its time still moves on.
    fn accepts(&self, id: u64, at: u64) -> bool {
        id > self.id || at > self.at
    }
}

struct Cursors {
    path: Option<PathBuf>,
    map: Mutex<HashMap<String, Cursor>>,
}

fn cursors() -> &'static Cursors {
    static CELL: OnceLock<Cursors> = OnceLock::new();
    CELL.get_or_init(|| {
        let path = (!cfg!(test)).then(|| crate::data_dir::logs_dir().join(CURSORS));
        let map = path.as_deref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Cursors { path, map: Mutex::new(map) }
    })
}

/// What to ask an agent for, whose newest event has the id `latest`.
pub fn ask_after(host_id: &str, latest: u64) -> u64 {
    let cursor = cursors().map.lock().unwrap_or_else(|e| e.into_inner()).get(host_id).copied().unwrap_or_default();
    if latest < cursor.id { 0 } else { cursor.id }
}

/// Make an agent's event safe to keep: known category, bounded text (as every event is cleaned), a time that is not in
/// the future, and marked with where it comes from. `None` for what an agent has no business sending.
fn adopt(value: Value, host_id: &str, host_name: &str, now: u64) -> Option<Event> {
    let mut event: Event = serde_json::from_value(value).ok()?;
    if !worth_sending(&event) || event.kind.len() > 80 || !event.kind.starts_with(&format!("{}.", event.category)) || event.meta.len() > 40 {
        return None;
    }
    // Numbers and short lists only: nothing nested that could be large.
    event.meta.retain(|key, value| key.len() <= 60 && value.to_string().len() <= 2000);
    event.at = event.at.min(now);
    event.last_at = event.last_at.map(|at| at.min(now));
    event.host = Some(host_id.to_string());
    event.host_name = Some(host_name.to_string());
    Some(event)
}

/// File an agent's events. New ones are announced and acted on like local ones, unless they are old by now.
pub fn receive(host_id: &str, host_name: &str, values: Vec<Value>) -> usize {
    let now = now_ms();
    let mut stored = Vec::new();
    {
        let mut map = cursors().map.lock().unwrap_or_else(|e| e.into_inner());
        let cursor = map.entry(host_id.to_string()).or_default();
        for value in values.into_iter().take(PER_FRAME * 4) {
            let Some(event) = adopt(value, host_id, host_name, now) else { continue };
            let (id, at) = (event.id, event.at);
            if !cursor.accepts(id, at) {
                continue;
            }
            *cursor = Cursor { id, at: at.max(cursor.at) };
            stored.push(events::log().file(event));
        }
        if let Some(path) = cursors().path.as_deref().filter(|_| !stored.is_empty()) {
            if let Err(error) = crate::private_file::write_json(path, &*map) {
                tracing::warn!(%error, "could not note how far an agent's events were read; some may be asked for again");
            }
        }
    }
    let count = stored.len();
    for event in stored {
        if now.saturating_sub(event.at) <= FRESH_MS {
            events::announce(&event);
            if now.saturating_sub(event.at) <= ACT_MS {
                crate::auto_rules::offer(&event);
                crate::macro_triggers::offer(&event);
            }
        }
    }
    count
}

/// The link to a host changed: worth a line in the history, once per outage.
pub fn host_event(kind: &str, host_id: &str, host_name: &str, detail: String) {
    let (severity, summary) = match kind {
        "system.host_silent" => (Severity::Warning, format!("{host_name} does not answer")),
        "system.host_lost" => (Severity::Warning, format!("The connection to {host_name} was lost")),
        _ => (Severity::Info, format!("{host_name} is connected again")),
    };
    events::record(Event::new("system", kind, severity, summary).detail(detail).source("hosts").meta("hostId", host_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(id: u64, at: u64, kind: &str) -> Value {
        let category = kind.split('.').next().unwrap();
        serde_json::to_value(Event { id, at, ..Event::new(category, kind, Severity::Error, format!("{kind} {id}")).device("p1", "P1") }).unwrap()
    }

    fn from(host: &str) -> Vec<Event> {
        let query = events::Query { host: Some(host.into()), limit: Some(200), ..Default::default() };
        events::log().query(&query).events
    }

    #[test]
    fn events_of_an_agent_are_filed_once_with_their_host() {
        let host = "agent-once";
        let t = now_ms() - 5000;
        assert_eq!(receive(host, "Garage", vec![value(3, t, "macro.failed"), value(4, t + 1, "health.battery_hot")]), 2);
        assert_eq!(ask_after(host, 9), 4);
        // The same again (a reconnect that crossed), then one more.
        assert_eq!(receive(host, "Garage", vec![value(3, t, "macro.failed"), value(4, t + 1, "health.battery_hot"), value(5, t + 2, "app.crashed")]), 1);
        let filed = from(host);
        assert_eq!(filed.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["app.crashed", "health.battery_hot", "macro.failed"]);
        assert_eq!((filed[0].host.as_deref(), filed[0].host_name.as_deref(), filed[0].at), (Some(host), Some("Garage"), t + 2));
        assert!(filed.windows(2).all(|w| w[0].id > w[1].id), "numbered by this history, so paging works");
        assert_eq!(receive("agent-other", "Attic", vec![value(3, t, "macro.failed")]), 1, "another host counts for itself");
    }

    #[test]
    fn an_agent_with_a_new_history_is_read_from_the_start_again_without_doubles() {
        let host = "agent-reset";
        let t = now_ms() - 60_000;
        receive(host, "x", vec![value(100, t, "macro.failed")]);
        assert_eq!(ask_after(host, 2), 0, "its newest id is lower than ours: ask for everything");
        assert_eq!(receive(host, "x", vec![value(1, t - 500, "macro.failed"), value(2, t + 500, "macro.failed")]), 1, "only what is newer");
        assert_eq!(ask_after(host, 7), 2);
    }

    #[test]
    fn an_agent_cannot_file_just_anything() {
        let host = "agent-odd";
        let now = now_ms();
        let mut nested = value(7, now, "macro.failed");
        nested["meta"] = serde_json::json!({ "big": "x".repeat(5000), "step": 3 });
        let mut foreign = value(8, now, "macro.failed");
        foreign["host"] = serde_json::json!("somebody-else");
        let mut commands = value(9, now, "app.uninstall");
        commands["source"] = serde_json::json!("commands");
        let bad = vec![value(1, now, "notification.failed"), value(2, now, "device.disconnected"), value(3, now, "scrcpy.failed"), serde_json::json!({ "id": 4 }), {
            let mut v = value(5, now, "macro.failed");
            v["kind"] = serde_json::json!("system.panic");
            v
        }, foreign, commands];
        assert_eq!(receive(host, "x", bad), 0);
        assert_eq!(receive(host, "x", vec![nested, value(10, now + 86_400_000, "macro.failed")]), 2);
        let filed = from(host);
        assert!(filed[0].at <= now_ms(), "a clock that runs ahead does not put events in the future");
        assert_eq!((filed[1].meta.contains_key("big"), filed[1].meta["step"].as_u64()), (false, Some(3)));
    }

    #[test]
    fn what_the_controller_sees_itself_is_not_sent() {
        for (kind, source, sent) in [
            ("macro.failed", "macros", true), ("app.crashed", "crash-watch", true), ("adb.notice", "agent", true), ("health.storage_low", "health", true), ("system.unclean_shutdown", "system", true),
            ("device.disconnected", "devices", false), ("scrcpy.failed", "sessions", false), ("app.uninstall", "commands", false), ("app.installed", "install", false), ("notification.failed", "discord", false),
        ] {
            let category = kind.split('.').next().unwrap();
            assert_eq!(worth_sending(&Event::new(category, kind, Severity::Info, "x").source(source)), sent, "{kind}");
        }
    }
}
