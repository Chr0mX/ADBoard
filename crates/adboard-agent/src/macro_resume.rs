//! Macros that start again by themselves after ADBoard was restarted.
//!
//! Off unless a macro has *Resume after a restart* turned on. While such a macro plays on a phone, that is written down
//! (`config/macro_resume.json`); a run that ends or is stopped is crossed out. What is still written down when ADBoard
//! starts was cut off by the restart, and starts again from its first step once its phone has been connected for a
//! moment. A macro that keeps taking ADBoard down with it is not resumed for ever: three times an hour at most.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use adboard_protocol::{DeviceStatus, Role};
use serde::{Deserialize, Serialize};

use crate::device_manager::AppState;
use crate::events::{self, now_ms, Event, Severity};
use crate::macro_automation;
use crate::macro_runner::MacroTab;

const FILE: &str = "macro_resume.json";
/// The phone has to stay connected this long first.
const STEADY: Duration = Duration::from_secs(10);
/// A phone that is not back by then is left alone.
const GIVE_UP_AFTER: Duration = Duration::from_secs(60 * 60);
const MOST_PER_HOUR: usize = 3;
const HOUR_MS: u64 = 3_600_000;

/// A run that should go on after a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Active {
    pub tab_id: String,
    #[serde(default)]
    pub name: String,
    pub since: u64,
    /// When it was resumed before.
    #[serde(default)]
    pub resumed: Vec<u64>,
}

/// By phone: one run each.
#[derive(Default)]
struct Book {
    runs: BTreeMap<String, Active>,
    /// Nothing is written before `init` (and in tests).
    path: Option<std::path::PathBuf>,
}

impl Book {
    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(error) = crate::private_file::write_json(path, &self.runs) {
            tracing::warn!(%error, "cannot note which macros to resume");
        }
    }

    fn started(&mut self, phone: &str, tab: &MacroTab, now: u64) {
        if tab.resume_on_restart {
            // The same macro again: it keeps what is known about earlier restarts.
            let resumed = self.runs.remove(phone).filter(|a| a.tab_id == tab.id).map(|a| a.resumed).unwrap_or_default();
            self.runs.insert(phone.to_string(), Active { tab_id: tab.id.clone(), name: tab.name.clone(), since: now, resumed });
            self.save();
        } else {
            self.ended(phone);
        }
    }

    fn ended(&mut self, phone: &str) {
        if self.runs.remove(phone).is_some() {
            self.save();
        }
    }

    /// Count one more resume. `false`: it was resumed too often lately.
    fn count(&mut self, phone: &str, now: u64) -> bool {
        let Some(active) = self.runs.get_mut(phone) else { return false };
        active.resumed.retain(|at| at + HOUR_MS > now);
        if active.resumed.len() >= MOST_PER_HOUR {
            return false;
        }
        active.resumed.push(now);
        self.save();
        true
    }
}

fn book() -> std::sync::MutexGuard<'static, Book> {
    static BOOK: Mutex<Book> = Mutex::new(Book { runs: BTreeMap::new(), path: None });
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

static CLOSING: AtomicBool = AtomicBool::new(false);

/// ADBoard stops now: runs that end from here on were cut off, not finished.
pub fn closing() {
    CLOSING.store(true, Ordering::SeqCst);
}

/// A run of `tab` began on a phone (not a dry run or a single step).
pub fn started(tab: &MacroTab, phone: &str) {
    book().started(phone, tab, now_ms());
}

pub fn ended(phone: &str) {
    if !CLOSING.load(Ordering::SeqCst) {
        book().ended(phone);
    }
}

/// Take up what a restart cut off.
pub fn spawn(state: AppState) {
    let path = crate::data_dir::config_dir().join(FILE);
    let cut_off: BTreeMap<String, Active> = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read {FILE}: no macro is resumed");
            BTreeMap::new()
        }),
        Err(_) => BTreeMap::new(),
    };
    {
        let mut book = book();
        book.path = Some(path);
        book.runs = cut_off.clone();
    }
    for (phone, active) in cut_off {
        tokio::spawn(resume(state.clone(), phone, active));
    }
}

fn say(kind: &str, severity: Severity, phone: &str, name: &str, active: &Active, summary: String, detail: &str) {
    events::record(Event::new("macro", kind, severity, summary).source("macros").device(phone, name).meta("macro", active.name.as_str()).meta("tabId", active.tab_id.as_str()).detail(detail));
}

async fn resume(state: AppState, phone: String, active: Active) {
    let until = tokio::time::Instant::now() + GIVE_UP_AFTER;
    let mut steady_since = None;
    let mut name = phone.clone();
    let macro_name = active.name.clone();
    loop {
        // Somebody started something on it meanwhile, or stopped it: theirs counts.
        if book().runs.get(&phone) != Some(&active) || crate::macro_runner::runs().device_busy(&phone) {
            return;
        }
        let device = state.list_devices().await.into_iter().find(|d| d.id == phone);
        if let Some(device) = &device {
            name.clone_from(&device.name);
        }
        let now = tokio::time::Instant::now();
        if state.role() == Role::Controller && device.is_some_and(|d| d.status == DeviceStatus::Online) {
            if now.duration_since(*steady_since.get_or_insert(now)) >= STEADY {
                break;
            }
        } else {
            steady_since = None;
        }
        if now >= until {
            book().ended(&phone);
            return say("macro.resume_skipped", Severity::Warning, &phone, &name, &active, format!("{macro_name} was not resumed on {name}"), "The phone did not connect within an hour after the restart.");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let not = |why: &str| {
        book().ended(&phone);
        say("macro.resume_skipped", Severity::Warning, &phone, &name, &active, format!("{macro_name} was not resumed on {name}"), why);
    };
    let Some(tab) = macro_automation::shared_tab(&active.tab_id) else { return not("The macro was deleted.") };
    if !tab.resume_on_restart {
        book().ended(&phone);
        return;
    }
    if !book().count(&phone, now_ms()) {
        return not("It was already resumed three times in the last hour.");
    }
    match macro_automation::start_tab(&state, tab, vec![phone.clone()], None).await {
        Ok(_) => say("macro.resumed", Severity::Info, &phone, &name, &active, format!("{macro_name} was started again on {name}"), "ADBoard was restarted while it played. It plays from its first step."),
        Err(error) => not(&error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tab(id: &str, resume: bool) -> MacroTab {
        serde_json::from_value(json!({ "id": id, "name": id, "reference": { "width": 1, "height": 1 }, "stop": { "mode": "cycles" }, "resumeOnRestart": resume })).unwrap()
    }

    #[test]
    fn only_a_macro_that_asks_for_it_is_written_down() {
        let old: MacroTab = serde_json::from_value(json!({ "id": "a", "reference": { "width": 1, "height": 1 }, "stop": {} })).unwrap();
        assert!(!old.resume_on_restart, "off for every macro saved before");
        let mut book = Book::default();
        book.started("s24", &tab("farm", false), 1);
        assert!(book.runs.is_empty());
        book.started("s24", &tab("farm", true), 1);
        book.started("s23", &tab("farm", true), 1);
        assert_eq!(book.runs.len(), 2);
        // Finished or stopped: nothing to resume. Another macro takes its place.
        book.ended("s23");
        book.started("s24", &tab("login", false), 2);
        assert!(book.runs.is_empty());
    }

    #[test]
    fn a_macro_that_takes_adboard_down_is_not_resumed_for_ever() {
        let mut book = Book::default();
        book.started("s24", &tab("farm", true), 1);
        let start = 10 * HOUR_MS;
        let mut resumed = 0;
        // Resumed, starts, ADBoard dies: every two minutes.
        for n in 0..10 {
            if book.count("s24", start + n * 120_000) {
                resumed += 1;
                book.started("s24", &tab("farm", true), start + n * 120_000);
            }
        }
        assert_eq!(resumed, MOST_PER_HOUR);
        assert!(book.count("s24", start + 2 * HOUR_MS), "later it may again");
        assert!(!book.count("s23", start), "nothing is known about this phone");
        // Another macro on the phone begins with a clean slate.
        book.started("s24", &tab("login", true), start);
        assert!(book.runs["s24"].resumed.is_empty());
    }

    #[test]
    fn the_book_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("adboard-resume-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join(FILE);
        let mut book = Book { path: Some(path.clone()), ..Default::default() };
        book.started("s24", &tab("farm", true), 7);
        let read = || serde_json::from_slice::<BTreeMap<String, Active>>(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(read()["s24"], Active { tab_id: "farm".into(), name: "farm".into(), since: 7, resumed: vec![] });
        book.ended("s24");
        assert!(read().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
