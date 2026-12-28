//! What is saved about virtual displays, in `config/virtual-display.json` in the ADBoard data folder: how many a phone
//! may have (without it the limit comes from `ADBOARD_MAX_VIRTUAL_DISPLAYS`, default 1), and the displays that were
//! added with *Open it again after a reconnect*.
//!
//! A display ends when its phone disconnects or ADBoard stops, because it lives in a program on the phone that ADBoard
//! started. One that is kept here is opened again with the same settings once the phone has been connected for a moment
//! ([`spawn`]). Closing a display forgets it.

use crate::device_manager::AppState;
use crate::events::{self, Event, Severity};
use crate::virtual_display::{display_key, parse_display_key, set_limit_override, VirtualDisplaySpec, CEILING_PER_PHONE};
use adboard_protocol::{Device, DeviceStatus, Platform};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

const FILE_NAME: &str = "virtual-display.json";
/// The phone has to stay connected this long before its displays come back.
const STEADY: Duration = Duration::from_secs(10);
const BETWEEN_TRIES: Duration = Duration::from_secs(15);
/// Tries per connection; then it waits for the next one.
const TRIES: u32 = 3;
const MAX_KEPT: usize = 200;

/// A display to open again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub serial: String,
    pub index: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_app: Option<String>,
    #[serde(default)]
    pub keep_content: bool,
}

impl Kept {
    fn of(serial: &str, index: u32, spec: &VirtualDisplaySpec) -> Self {
        Self { serial: serial.into(), index, width: spec.width, height: spec.height, dpi: spec.dpi, start_app: spec.start_app.clone(), keep_content: spec.keep_content }
    }

    pub fn spec(&self) -> VirtualDisplaySpec {
        VirtualDisplaySpec { width: self.width, height: self.height, dpi: self.dpi, start_app: self.start_app.clone(), keep_content: self.keep_content }
    }

    pub fn key(&self) -> String {
        display_key(&self.serial, self.index)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(default)]
    max_per_phone: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recreate: Vec<Kept>,
}

/// The saved file in memory. Without a path (before `load`, and in tests) nothing is written.
#[derive(Default)]
struct Store {
    path: Option<PathBuf>,
    saved: Saved,
}

fn store() -> std::sync::MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

impl Store {
    fn change(&mut self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut next = self.saved.clone();
        change(&mut next);
        if let Some(path) = &self.path {
            write(path, &next)?;
        }
        self.saved = next;
        Ok(())
    }
}

fn write(path: &Path, saved: &Saved) -> Result<(), String> {
    let mut body = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?;
    body.push(b'\n');
    crate::shared_store::write_atomic(path, &body)
}

/// Kept displays that can be used, no key twice.
pub fn checked(kept: Vec<Kept>) -> Vec<Kept> {
    let mut seen = HashSet::new();
    kept.into_iter()
        .filter(|k| !k.serial.is_empty() && k.serial.len() <= 200 && parse_display_key(&k.serial).is_none() && (1..=CEILING_PER_PHONE).contains(&k.index) && k.spec().validate().is_ok())
        .filter(|k| seen.insert(k.key()))
        .take(MAX_KEPT)
        .collect()
}

/// Read the file at startup. A missing or unreadable one means the environment decides and nothing is kept.
pub fn load() {
    let path = crate::data_dir::config_dir().join(FILE_NAME);
    let saved = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read {FILE_NAME}; using the default limit");
            Saved::default()
        }),
        Err(_) => Saved::default(),
    };
    set_limit_override(saved.max_per_phone);
    *store() = Store { path: Some(path), saved: Saved { recreate: checked(saved.recreate), ..saved } };
}

/// Save the limit (`None` goes back to the environment's) and apply it now.
pub fn save_limit(limit: Option<u32>) -> Result<(), String> {
    let limit = limit.map(|n| n.clamp(1, CEILING_PER_PHONE));
    store().change(|saved| saved.max_per_phone = limit)?;
    set_limit_override(limit);
    Ok(())
}

pub fn kept() -> Vec<Kept> {
    store().saved.recreate.clone()
}

/// Is the display with this key opened again after a reconnect?
pub fn is_kept(key: &str) -> bool {
    store().saved.recreate.iter().any(|k| k.key() == key)
}

/// Another list in its place (a restored backup).
pub fn replace_kept(list: Vec<Kept>) -> Result<(), String> {
    let list = checked(list);
    store().change(|saved| saved.recreate = list)
}

/// Remember a display (`Some`), or forget it.
pub fn keep(serial: &str, index: u32, spec: Option<&VirtualDisplaySpec>) -> Result<(), String> {
    let key = display_key(serial, index);
    let mut store = store();
    if spec.is_none() && !store.saved.recreate.iter().any(|k| k.key() == key) {
        return Ok(());
    }
    if spec.is_some() && store.saved.recreate.len() >= MAX_KEPT {
        return Err(format!("At most {MAX_KEPT} displays are opened again by themselves."));
    }
    store.change(|saved| {
        saved.recreate.retain(|k| k.key() != key);
        saved.recreate.extend(spec.map(|spec| Kept::of(serial, index, spec)));
        saved.recreate.sort_by_key(|k| (k.serial.clone(), k.index));
    })
}

/* ------------------------------ opening them again ------------------------------ */

/// What is known about a phone's present connection.
struct Connection {
    since: Instant,
    tries: u32,
    next: Instant,
}

/// Decides when a kept display is due. No clock and no phone of its own, so it can be tested.
#[derive(Default)]
struct Keeper {
    connections: HashMap<String, Connection>,
}

impl Keeper {
    /// The kept displays to open now. `online` are the serials of the connected phones, `open` the keys of the displays
    /// there are.
    fn due(&mut self, now: Instant, kept: &[Kept], online: &HashSet<String>, open: &HashSet<String>) -> Vec<Kept> {
        self.connections.retain(|serial, _| online.contains(serial));
        for serial in online {
            self.connections.entry(serial.clone()).or_insert(Connection { since: now, tries: 0, next: now });
        }
        kept.iter()
            .filter(|k| !open.contains(&k.key()))
            .filter(|k| self.connections.get(&k.serial).is_some_and(|c| now.duration_since(c.since) >= STEADY && c.tries < TRIES && now >= c.next))
            .cloned()
            .collect()
    }

    /// A display could not be opened. Says whether it is given up for this connection.
    fn failed(&mut self, now: Instant, serial: &str) -> bool {
        let Some(connection) = self.connections.get_mut(serial) else { return false };
        connection.tries += 1;
        connection.next = now + BETWEEN_TRIES;
        connection.tries >= TRIES
    }
}

/// Watch for phones that came back, for as long as ADBoard runs. Each computer does this for its own phones.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut keeper = Keeper::default();
        let mut tick = tokio::time::interval(Duration::from_secs(3));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let list = kept();
            if list.is_empty() {
                keeper.connections.clear();
                continue;
            }
            let phones: Vec<Device> = state.inner.devices.read().await.iter().filter(|d| d.status == DeviceStatus::Online && d.platform != Platform::Ios).cloned().collect();
            let online: HashSet<String> = phones.iter().map(|d| d.serial.clone()).collect();
            let mut open = HashSet::new();
            for serial in list.iter().map(|k| &k.serial).collect::<HashSet<_>>() {
                open.extend(state.inner.sessions.virtual_displays_of(serial).await.into_iter().map(|(index, _, _)| display_key(serial, index)));
            }
            for wanted in keeper.due(Instant::now(), &list, &online, &open) {
                let Some(phone) = phones.iter().find(|p| p.serial == wanted.serial) else { continue };
                match state.create_virtual_display(&wanted.serial, wanted.spec(), true).await {
                    Ok((device, _)) => {
                        // Another number, when somebody added one meanwhile: the old entry is not for a display that is there.
                        if device.serial != wanted.key() {
                            let _ = keep(&wanted.serial, wanted.index, None);
                        }
                        events::record(Event::new("device", "device.display_reopened", Severity::Info, format!("{} was opened again", device.name)).about(phone).source("devices"));
                    }
                    Err(why) => {
                        tracing::info!(serial = %wanted.serial, %why, "a virtual display was not opened again");
                        if keeper.failed(Instant::now(), &wanted.serial) {
                            events::record(
                                Event::new("device", "device.display_not_reopened", Severity::Warning, format!("The virtual display of {} could not be opened again", phone.name)).about(phone).source("devices").detail(why),
                            );
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(serial: &str, index: u32) -> Kept {
        Kept::of(serial, index, &VirtualDisplaySpec::default())
    }

    fn set(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_display_comes_back_once_its_phone_is_steady() {
        let (mut keeper, start) = (Keeper::default(), Instant::now());
        let at = |secs: u64| start + Duration::from_secs(secs);
        let list = [kept("R5", 1), kept("R5", 2), kept("R6", 1)];
        assert!(keeper.due(at(0), &list, &set(&["R5"]), &set(&[])).is_empty(), "not at once");
        // A loose cable starts the wait again.
        assert!(keeper.due(at(8), &list, &set(&[]), &set(&[])).is_empty());
        assert!(keeper.due(at(9), &list, &set(&["R5"]), &set(&[])).is_empty());
        assert!(keeper.due(at(15), &list, &set(&["R5"]), &set(&[])).is_empty());
        assert_eq!(keeper.due(at(19), &list, &set(&["R5"]), &set(&["R5#vd2"])), [kept("R5", 1)], "only what is missing, only on that phone");
        assert!(keeper.due(at(22), &list, &set(&["R5"]), &set(&["R5#vd1", "R5#vd2"])).is_empty());
    }

    #[test]
    fn a_phone_that_refuses_is_not_asked_for_ever() {
        let (mut keeper, start) = (Keeper::default(), Instant::now());
        let list = [kept("R5", 1)];
        let mut tried = 0;
        let mut gave_up = 0;
        for secs in (0..600).step_by(3) {
            let now = start + Duration::from_secs(secs);
            for display in keeper.due(now, &list, &set(&["R5"]), &set(&[])) {
                tried += 1;
                gave_up += usize::from(keeper.failed(now, &display.serial));
            }
        }
        assert_eq!((tried, gave_up), (TRIES, 1));
        // The next connection is a new chance.
        let later = start + Duration::from_secs(700);
        keeper.due(later, &list, &set(&[]), &set(&[]));
        keeper.due(later, &list, &set(&["R5"]), &set(&[]));
        assert_eq!(keeper.due(later + STEADY, &list, &set(&["R5"]), &set(&[])).len(), 1);
    }

    #[test]
    fn the_file_keeps_the_limit_and_the_displays() {
        let path = std::env::temp_dir().join(format!("adboard-vd-{}.json", uuid::Uuid::new_v4().simple()));
        let mut store = Store { path: Some(path.clone()), saved: Saved::default() };
        store.change(|s| s.max_per_phone = Some(2)).unwrap();
        store.change(|s| s.recreate = vec![kept("R5", 1)]).unwrap();
        let read: Saved = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((read.max_per_phone, read.recreate), (Some(2), vec![kept("R5", 1)]));
        // A file from before has only the limit.
        let old: Saved = serde_json::from_str(r#"{ "maxPerPhone": 3 }"#).unwrap();
        assert_eq!((old.max_per_phone, old.recreate.len()), (Some(3), 0));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn only_displays_that_could_be_added_are_taken_from_a_file() {
        let bad_app = Kept { start_app: Some("x; reboot".into()), ..kept("R5", 3) };
        let huge = Kept { width: 99_999, ..kept("R5", 4) };
        let list = checked(vec![kept("R5", 1), kept("R5", 1), kept("R5", 0), kept("R5", 99), kept("R5#vd1", 1), kept("", 1), bad_app, huge, kept("R6", 1)]);
        assert_eq!(list, [kept("R5", 1), kept("R6", 1)]);
    }
}
