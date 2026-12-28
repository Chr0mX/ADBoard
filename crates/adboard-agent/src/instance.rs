//! The settings half of a full backup (Storage, *Full backup*): what makes this ADBoard this ADBoard, without anything
//! that lets somebody in.
//!
//! [`Settings`] names every field that may leave: nothing is copied from a file and then cleaned. So a new secret in a
//! config file is not in a backup until somebody adds a field for it here. Left out on purpose: accounts, passwords,
//! passkeys, two-step secrets, sessions, who has which level on what, notification addresses and tokens, saved
//! controllers, the MCP token, web addresses of schedules, and the commands typed in Developer.
//!
//! The library (macros, scripts, queue, schedules) is the web UI's part of the same file. Restoring is planned in memory
//! ([`plan`]), shown to the person, and only then written, after a local backup.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::access::{AccessStore, Group, PhoneMeta};
use crate::auto_rules::{self, Rule};
use crate::events::{now_ms, Retention};
use crate::health::Thresholds;
use crate::notify::{self, QuietHours};
use crate::virtual_display_store::{self, Kept};

pub const VERSION: u64 = 1;
/// Shared browser settings that stay here: what somebody typed into a phone's shell is not a setting.
const PRIVATE_KEYS: [&str; 1] = ["adboard-shell-history"];
const MAX_KEYS: usize = 100;
const MAX_VALUE: usize = 64 * 1024;
const MAX_PHONES: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

/// When notifications go out and when a phone's health becomes an event. Not where they go: that needs secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitoring {
    pub categories: BTreeMap<String, String>,
    pub detail: String,
    pub cooldown_secs: u64,
    pub offline_alert_mins: u64,
    pub quiet_hours: QuietHours,
    pub health: Thresholds,
    pub history: Retention,
}

impl Monitoring {
    fn of(s: &notify::Settings) -> Self {
        Self {
            categories: s.categories.clone(),
            detail: s.detail.clone(),
            cooldown_secs: s.cooldown_secs,
            offline_alert_mins: s.offline_alert_mins,
            quiet_hours: s.quiet_hours.clone(),
            health: s.health.clone(),
            history: s.history,
        }
    }

    fn update(self) -> notify::Update {
        notify::Update {
            categories: Some(self.categories),
            detail: Some(self.detail),
            cooldown_secs: Some(self.cooldown_secs),
            offline_alert_mins: Some(self.offline_alert_mins),
            quiet_hours: Some(self.quiet_hours),
            health: Some(self.health),
            history: Some(self.history),
            ..notify::Update::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Actions {
    pub enabled: bool,
    pub rules: Vec<Rule>,
}

/// Everything that is exported. A part an older or newer ADBoard did not write is `None` or empty and changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u64,
    /// Settings shared by every browser: key → `{value, at}`.
    pub user_config: Option<Map<String, Value>>,
    pub phones: Option<BTreeMap<String, PhoneMeta>>,
    pub groups: Option<Vec<Group>>,
    pub wireless: Option<Vec<Endpoint>>,
    /// Virtual displays allowed per phone; 0 when it was never set here.
    pub virtual_displays_per_phone: Option<u32>,
    /// Virtual displays that open again by themselves.
    pub kept_displays: Option<Vec<Kept>>,
    pub monitoring: Option<Monitoring>,
    pub automatic_actions: Option<Actions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Add what is missing; what is here stays as it is.
    Merge,
    /// Make it like the backup.
    Replace,
}

/// What a restore does to one part.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub id: &'static str,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    /// In the backup too, but left as they are here.
    pub kept: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/* ------------------------------ export ------------------------------ */

fn user_values(stored: &Value) -> Map<String, Value> {
    let known = |key: &str| key.starts_with("adboard-") && key.len() <= 80 && !PRIVATE_KEYS.contains(&key);
    let entry = |value: &Value| -> Option<Value> {
        let text = match value.get("value")? {
            Value::Null => Value::Null,
            Value::String(s) if s.len() <= MAX_VALUE => json!(s),
            _ => return None,
        };
        Some(json!({ "value": text, "at": value.get("at").and_then(Value::as_f64).unwrap_or(0.0) }))
    };
    let values = stored.get("values").and_then(Value::as_object);
    values.into_iter().flatten().filter(|(k, _)| known(k)).filter_map(|(k, v)| Some((k.clone(), entry(v)?))).take(MAX_KEYS).collect()
}

/// Where the current settings are read from.
pub struct Sources<'a> {
    pub user_config: Value,
    pub access: &'a AccessStore,
    pub wireless: Vec<Endpoint>,
    pub displays: Option<u32>,
    pub kept_displays: Vec<Kept>,
    pub notify: notify::Settings,
    pub actions: auto_rules::Config,
}

impl<'a> Sources<'a> {
    pub fn here(access: &'a AccessStore) -> Self {
        Self {
            user_config: crate::shared_store::store().get("user-config").map(|s| s.value).unwrap_or(Value::Null),
            access,
            wireless: crate::adb::load_wireless().into_iter().map(|e| Endpoint { host: e.host, port: e.port }).collect(),
            displays: crate::virtual_display::limit_override(),
            kept_displays: virtual_display_store::kept(),
            notify: notify::settings(),
            actions: auto_rules::config(),
        }
    }
}

pub fn collect(from: &Sources<'_>) -> Settings {
    let (groups, phones) = from.access.labels();
    Settings {
        version: VERSION,
        user_config: Some(user_values(&from.user_config)),
        phones: Some(phones),
        groups: Some(groups),
        wireless: Some(from.wireless.clone()),
        virtual_displays_per_phone: Some(from.displays.unwrap_or(0)),
        kept_displays: Some(from.kept_displays.clone()),
        monitoring: Some(Monitoring::of(&from.notify)),
        automatic_actions: Some(Actions { enabled: from.actions.enabled, rules: from.actions.rules.clone() }),
    }
}

/* ------------------------------ checking ------------------------------ */

/// Refuse a backup with something in it that cannot be used, before anything is planned.
pub fn check(settings: &mut Settings) -> Result<(), String> {
    if settings.version != VERSION {
        return Err(match settings.version {
            0 => "The file has no settings part this ADBoard can read.".into(),
            v if v > VERSION => format!("The backup is from a newer ADBoard (settings version {v}). Update this one first."),
            v => format!("The backup has settings version {v}, which is not known."),
        });
    }
    if let Some(values) = settings.user_config.take() {
        settings.user_config = Some(user_values(&json!({ "values": values })));
    }
    if let Some(phones) = settings.phones.take() {
        if phones.len() > MAX_PHONES {
            return Err(format!("The backup names more than {MAX_PHONES} phones."));
        }
        settings.phones = Some(phones.into_iter().filter(|(id, _)| !id.is_empty() && id.len() <= 200).map(|(id, meta)| (id, meta.tidied())).filter(|(_, m)| *m != PhoneMeta::default()).collect());
    }
    if let Some(groups) = settings.groups.take() {
        settings.groups = Some(crate::access::checked_groups(groups)?);
    }
    if let Some(list) = settings.wireless.take() {
        let mut seen = HashSet::new();
        let mut clean = Vec::new();
        for item in list {
            let good = crate::adb::parse_wireless_endpoint(&item.host, Some(item.port)).map_err(|e| format!("Wi-Fi phone {}: {e}", item.host.chars().take(60).collect::<String>()))?;
            let endpoint = Endpoint { host: good.host, port: good.port };
            if seen.insert(endpoint.clone()) {
                clean.push(endpoint);
            }
        }
        settings.wireless = Some(clean);
    }
    settings.kept_displays = settings.kept_displays.take().map(virtual_display_store::checked);
    if let Some(monitoring) = &settings.monitoring {
        notify::Settings::default().apply(monitoring.clone().update()).map_err(|e| format!("Notification rules: {e}"))?;
    }
    if let Some(actions) = &settings.automatic_actions {
        auto_rules::Config { enabled: actions.enabled, rules: actions.rules.clone() }.check().map_err(|e| format!("Automatic actions: {e}"))?;
    }
    Ok(())
}

/* ------------------------------ planning ------------------------------ */

/// The settings after a restore, and what that changes. `shared` are the groups that give somebody access here: which
/// phones are in them decides who may do what, so a file never changes that.
pub fn plan(now: &Settings, backup: &Settings, mode: Mode, shared: &HashSet<String>) -> (Settings, Vec<Part>) {
    let mut next = now.clone();
    let replace = mode == Mode::Replace;
    let mut parts = Vec::new();

    if let Some(incoming) = &backup.user_config {
        let mut part = Part { id: "browserSettings", ..Part::default() };
        let mine = next.user_config.get_or_insert_with(Map::new);
        for (key, entry) in incoming {
            match mine.get(key) {
                Some(old) if old.get("value") == entry.get("value") => {}
                Some(_) if !replace => part.kept += 1,
                old => {
                    if old.is_some() { part.changed += 1 } else { part.added += 1 }
                    // As changed now, or every browser would answer with its own, newer value.
                    mine.insert(key.clone(), json!({ "value": entry.get("value"), "at": now_ms() }));
                }
            }
        }
        parts.push(part);
    }

    if let Some(incoming) = &backup.phones {
        let mut part = Part { id: "phones", ..Part::default() };
        let mine = next.phones.get_or_insert_with(BTreeMap::new);
        for (id, meta) in incoming {
            let old = mine.get(id).cloned().unwrap_or_default();
            let new = if replace { meta.clone() } else { old.filled_from(meta) };
            if new != old {
                if old == PhoneMeta::default() { part.added += 1 } else { part.changed += 1 }
                mine.insert(id.clone(), new);
            } else if old != *meta {
                part.kept += 1;
            }
        }
        if replace {
            let before = mine.len();
            mine.retain(|id, _| incoming.contains_key(id));
            part.removed = before - mine.len();
        }
        parts.push(part);
    }

    if let Some(incoming) = &backup.groups {
        let mut part = Part { id: "groups", ..Part::default() };
        let mine = next.groups.get_or_insert_with(Vec::new);
        let same = |a: &Group, b: &Group| a.id == b.id || a.name.to_lowercase() == b.name.to_lowercase();
        for group in incoming {
            let Some(old) = mine.iter_mut().find(|g| same(g, group)) else {
                mine.push(group.clone());
                part.added += 1;
                continue;
            };
            let mut wanted = if replace { Group { id: old.id.clone(), ..group.clone() } } else { old.clone() };
            if !replace {
                wanted.members.extend(group.members.iter().filter(|m| !old.members.contains(m)).cloned());
            }
            let moved = wanted.members.iter().collect::<HashSet<_>>() != old.members.iter().collect::<HashSet<_>>();
            if moved && shared.contains(&old.id) {
                part.kept += 1;
                part.notes.push(format!("“{}” gives people access here, so its phones stay as they are.", old.name));
            } else if moved || (wanted.name != old.name || wanted.color != old.color) {
                *old = wanted;
                part.changed += 1;
            }
        }
        if replace {
            let before = mine.len();
            mine.retain(|g| shared.contains(&g.id) || incoming.iter().any(|i| same(i, g)));
            part.removed = before - mine.len();
        }
        if mine.len() > crate::access::MAX_GROUPS {
            part.notes.push(format!("Only the first {} groups fit.", crate::access::MAX_GROUPS));
            mine.truncate(crate::access::MAX_GROUPS);
        }
        parts.push(part);
    }

    if let Some(incoming) = &backup.wireless {
        let mut part = Part { id: "wireless", ..Part::default() };
        let mine = next.wireless.get_or_insert_with(Vec::new);
        for endpoint in incoming {
            if !mine.contains(endpoint) {
                mine.push(endpoint.clone());
                part.added += 1;
            }
        }
        if replace {
            let before = mine.len();
            mine.retain(|e| incoming.contains(e));
            part.removed = before - mine.len();
        }
        parts.push(part);
    }

    if let Some(incoming) = &backup.kept_displays {
        let mut part = Part { id: "keptDisplays", ..Part::default() };
        let mine = next.kept_displays.get_or_insert_with(Vec::new);
        for display in incoming {
            match mine.iter_mut().find(|k| k.key() == display.key()) {
                Some(old) if old == display => {}
                Some(old) if replace => {
                    *old = display.clone();
                    part.changed += 1;
                }
                Some(_) => part.kept += 1,
                None => {
                    mine.push(display.clone());
                    part.added += 1;
                }
            }
        }
        if replace {
            let before = mine.len();
            mine.retain(|k| incoming.iter().any(|i| i.key() == k.key()));
            part.removed = before - mine.len();
        }
        parts.push(part);
    }

    // Single values: adding to them is only possible where nothing was chosen yet.
    let mut single = |id: &'static str, differs: bool, untouched: bool, take: &mut dyn FnMut()| {
        let mut part = Part { id, ..Part::default() };
        if differs && (replace || untouched) {
            take();
            part.changed = 1;
        } else if differs {
            part.kept = 1;
        }
        parts.push(part);
    };
    if let Some(limit) = backup.virtual_displays_per_phone {
        let mine = now.virtual_displays_per_phone.unwrap_or(0);
        single("virtualDisplays", limit != mine, mine == 0, &mut || next.virtual_displays_per_phone = Some(limit));
    }
    if let Some(monitoring) = &backup.monitoring {
        let untouched = now.monitoring.as_ref() == Some(&Monitoring::of(&notify::Settings::default()));
        single("monitoring", now.monitoring.as_ref() != Some(monitoring), untouched, &mut || next.monitoring = Some(monitoring.clone()));
    }

    if let Some(incoming) = &backup.automatic_actions {
        let mut part = Part { id: "automaticActions", ..Part::default() };
        let mine = next.automatic_actions.get_or_insert_with(Actions::default);
        for rule in &incoming.rules {
            let full = mine.rules.len() >= auto_rules::MAX_RULES;
            match mine.rules.iter_mut().find(|r| r.id == rule.id) {
                Some(old) if old == rule => {}
                Some(_) if !replace => part.kept += 1,
                Some(old) => {
                    *old = rule.clone();
                    part.changed += 1;
                }
                None if full => part.kept += 1,
                None => {
                    mine.rules.push(rule.clone());
                    part.added += 1;
                }
            }
        }
        if replace {
            let before = mine.rules.len();
            mine.rules.retain(|r| incoming.rules.iter().any(|i| i.id == r.id));
            part.removed = before - mine.rules.len();
            mine.enabled = incoming.enabled;
        } else if part.added > 0 && !mine.enabled {
            part.notes.push("Automatic actions are off here and stay off.".into());
        }
        parts.push(part);
    }
    (next, parts)
}

/* ------------------------------ writing ------------------------------ */

/// Write what differs. Each part goes through the same function as its own page; one that fails is named and the
/// others are still written (the backup made before has everything as it was).
pub fn write(now: &Settings, next: Settings, access: &AccessStore) -> Vec<String> {
    let mut failed = Vec::new();
    let mut note = |what: &str, result: Result<(), String>| {
        if let Err(error) = result {
            failed.push(format!("{what}: {error}"));
        }
    };
    if next.user_config != now.user_config {
        if let Some(values) = next.user_config {
            note("Browser settings", save_user_config(crate::shared_store::store(), values));
        }
    }
    if next.phones != now.phones || next.groups != now.groups {
        note("Phone names and groups", access.set_labels(next.groups.unwrap_or_default(), next.phones.unwrap_or_default()));
    }
    if next.wireless != now.wireless {
        let list: Vec<crate::adb::WirelessEndpoint> = next.wireless.unwrap_or_default().into_iter().map(|e| crate::adb::WirelessEndpoint { host: e.host, port: e.port }).collect();
        note("Wi-Fi phones", crate::adb::replace_wireless(&list));
    }
    if next.virtual_displays_per_phone != now.virtual_displays_per_phone {
        note("Virtual displays", crate::virtual_display_store::save_limit(next.virtual_displays_per_phone.filter(|n| *n > 0)));
    }
    if next.kept_displays != now.kept_displays {
        note("Displays that open again", virtual_display_store::replace_kept(next.kept_displays.unwrap_or_default()));
    }
    if next.monitoring != now.monitoring {
        if let Some(monitoring) = next.monitoring {
            note("Notification rules", notify::update(monitoring.update()).map(|_| ()));
        }
    }
    if next.automatic_actions != now.automatic_actions {
        if let Some(actions) = next.automatic_actions {
            note("Automatic actions", auto_rules::update(auto_rules::Update { enabled: Some(actions.enabled), rules: Some(actions.rules) }).map(|_| ()));
        }
    }
    failed
}

/// Keys the plan does not know (such as the private ones) stay as they are stored.
fn save_user_config(store: &crate::shared_store::SharedStore, values: Map<String, Value>) -> Result<(), String> {
    for _ in 0..3 {
        let stored = store.get("user-config").ok_or("no such store")?;
        let mut all = stored.value.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        all.extend(values.clone());
        match store.put("user-config", json!({ "version": 1, "values": all }), stored.rev) {
            Ok(_) => return Ok(()),
            Err(crate::shared_store::PutError::Conflict(_)) => continue,
            Err(error) => return Err(format!("{error:?}")),
        }
    }
    Err("another browser keeps changing them".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Level, Target};
    use crate::auto_rules::{Action, Trigger};

    fn group(id: &str, name: &str, members: &[&str]) -> Group {
        Group { id: id.into(), name: name.into(), color: "#3dcc8a".into(), members: members.iter().map(|m| m.to_string()).collect() }
    }

    fn rule(id: &str, name: &str) -> Rule {
        Rule { id: id.into(), name: name.into(), enabled: true, trigger: Trigger { kind: "app.crashed".into(), ..Trigger::default() }, action: Action::RestartVideo, cooldown_secs: 300, max_per_hour: 4 }
    }

    fn sources(access: &AccessStore) -> Sources<'_> {
        Sources { user_config: Value::Null, access, wireless: vec![], displays: None, kept_displays: vec![], notify: notify::Settings::default(), actions: auto_rules::Config::default() }
    }

    fn part<'a>(parts: &'a [Part], id: &str) -> &'a Part {
        parts.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no part {id}"))
    }

    /// An ADBoard with something in every part, and a secret in every place that has one.
    fn full(access: &AccessStore) -> Sources<'_> {
        let lab = access.create_group("Lab", None).unwrap();
        access.change_members(&lab.id, &["s24".into()], &[]).unwrap();
        access.set_grant("SECRET-user-id", Target::Group(lab.id), Some(Level::Control)).unwrap();
        access.set_phone_meta("s24", Some("Desk phone"), Some("left shelf")).unwrap();
        let mut settings = notify::Settings { webhook_url: "https://discord.com/api/webhooks/1/SECRET-discord".into(), cooldown_secs: 600, ..notify::Settings::default() };
        settings.channels = serde_json::from_value(json!({
            "webhook": { "enabled": true, "url": "https://x.example/?k=SECRET-hook", "secret": "SECRET-sign", "headers": [{ "name": "X", "value": "SECRET-header" }] },
            "ntfy": { "enabled": true, "server": "https://ntfy.sh", "topic": "SECRET-topic", "token": "SECRET-ntfy" },
            "telegram": { "enabled": true, "botToken": "1:SECRET-bot", "chatId": "SECRET-chat" },
        }))
        .unwrap();
        Sources {
            user_config: json!({ "version": 1, "values": {
                "adboard-theme-mode": { "value": "dark", "at": 5 },
                "adboard-shell-history": { "value": "curl -H 'token: SECRET-typed'", "at": 6 },
                "strange": { "value": "SECRET-other", "at": 7 },
            } }),
            wireless: vec![Endpoint { host: "192.168.1.9".into(), port: 5555 }],
            displays: Some(2),
            kept_displays: vec![Kept { serial: "R5".into(), index: 1, width: 720, height: 1280, dpi: 240, start_app: Some("com.game".into()), keep_content: true }],
            notify: settings,
            actions: auto_rules::Config { enabled: true, rules: vec![rule("r1", "Again")] },
            access,
        }
    }

    #[test]
    fn nothing_secret_is_exported() {
        let access = AccessStore::memory();
        let from = full(&access);
        // The secrets really are where they are read from.
        let raw = serde_json::to_string(&from.notify).unwrap() + &from.user_config.to_string() + &format!("{:?}", access.grants());
        assert_eq!(raw.matches("SECRET-").count(), 11, "{raw}");
        let text = serde_json::to_string(&collect(&from)).unwrap();
        assert!(!text.contains("SECRET-") && !text.contains("discord.com") && !text.contains("ntfy.sh"), "{text}");
        for there in ["Desk phone", "left shelf", "Lab", "192.168.1.9", "adboard-theme-mode", "Again", "\"cooldownSecs\":600", "\"virtualDisplaysPerPhone\":2"] {
            assert!(text.contains(there), "{there}: {text}");
        }
        // Every field that leaves is one somebody decided on.
        let value: Value = serde_json::from_str(&text).unwrap();
        let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["automaticActions", "groups", "keptDisplays", "monitoring", "phones", "userConfig", "version", "virtualDisplaysPerPhone", "wireless"]);
        let mut keys: Vec<&str> = value["monitoring"].as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["categories", "cooldownSecs", "detail", "health", "history", "offlineAlertMins", "quietHours"]);
    }

    #[test]
    fn a_backup_makes_an_empty_adboard_the_same() {
        let old = AccessStore::memory();
        let text = serde_json::to_string(&collect(&full(&old))).unwrap();
        for mode in [Mode::Merge, Mode::Replace] {
            let mut backup: Settings = serde_json::from_str(&text).unwrap();
            check(&mut backup).unwrap();
            let empty = AccessStore::memory();
            let now = collect(&sources(&empty));
            let (mut next, parts) = plan(&now, &backup, mode, &empty.shared_groups());
            assert!(parts.iter().all(|p| p.kept == 0 && p.removed == 0), "{parts:?}");
            // The times are new, and on an empty ADBoard adding does not switch actions on.
            assert_eq!(next.automatic_actions.as_ref().unwrap().enabled, mode == Mode::Replace);
            next.automatic_actions.as_mut().unwrap().enabled = true;
            next.user_config = backup.user_config.clone();
            assert_eq!(next, backup, "{mode:?}");
            // Names and groups are written, and nobody has access through them.
            empty.set_labels(next.groups.unwrap(), next.phones.unwrap()).unwrap();
            assert_eq!(empty.labels(), old.labels());
            assert!(empty.grants().is_empty());
        }
    }

    #[test]
    fn adding_keeps_what_is_here_and_replacing_does_not() {
        let access = AccessStore::memory();
        let base = Settings {
            version: VERSION,
            user_config: Some(user_values(&json!({ "values": { "adboard-a": { "value": "mine", "at": 1 } } }))),
            phones: Some([("s24".to_string(), PhoneMeta { name: "Mine".into(), notes: String::new(), tags: vec!["a".into()] }), ("old".to_string(), PhoneMeta { name: "Old".into(), ..PhoneMeta::default() })].into()),
            groups: Some(vec![group("g1", "Lab", &["s24"]), group("g2", "Mine", &["x"])]),
            wireless: Some(vec![Endpoint { host: "10.0.0.1".into(), port: 5555 }]),
            virtual_displays_per_phone: Some(1),
            kept_displays: Some(vec![]),
            monitoring: Some(Monitoring { cooldown_secs: 60, ..Monitoring::of(&notify::Settings::default()) }),
            automatic_actions: Some(Actions { enabled: false, rules: vec![rule("r1", "Mine")] }),
        };
        let mut backup = Settings {
            user_config: Some(user_values(&json!({ "values": { "adboard-a": { "value": "theirs", "at": 1 }, "adboard-b": { "value": "new", "at": 1 } } }))),
            phones: Some([("s24".to_string(), PhoneMeta { name: "Theirs".into(), notes: "note".into(), tags: vec!["b".into()] })].into()),
            groups: Some(vec![group("other-id", "LAB", &["s23"]), group("g3", "New", &["s23"])]),
            wireless: Some(vec![Endpoint { host: "10.0.0.2".into(), port: 5555 }]),
            virtual_displays_per_phone: Some(3),
            monitoring: Some(Monitoring::of(&notify::Settings::default())),
            automatic_actions: Some(Actions { enabled: true, rules: vec![rule("r1", "Theirs"), rule("r2", "New")] }),
            ..base.clone()
        };
        check(&mut backup).unwrap();

        let (merged, parts) = plan(&base, &backup, Mode::Merge, &access.shared_groups());
        assert_eq!(merged.phones.as_ref().unwrap()["s24"], PhoneMeta { name: "Mine".into(), notes: "note".into(), tags: vec!["a".into(), "b".into()] });
        assert_eq!(merged.groups.as_ref().unwrap().iter().map(|g| (g.id.as_str(), g.members.len())).collect::<Vec<_>>(), [("g1", 2), ("g2", 1), ("g3", 1)], "the same name is the same group");
        assert_eq!(merged.wireless.as_ref().unwrap().len(), 2);
        assert_eq!((merged.virtual_displays_per_phone, merged.monitoring.as_ref().unwrap().cooldown_secs), (Some(1), 60), "chosen here: kept");
        let actions = merged.automatic_actions.as_ref().unwrap();
        assert_eq!((actions.enabled, actions.rules[0].name.as_str(), actions.rules.len()), (false, "Mine", 2));
        assert_eq!(merged.user_config.as_ref().unwrap()["adboard-a"]["value"], "mine");
        assert_eq!((part(&parts, "browserSettings").added, part(&parts, "browserSettings").kept), (1, 1));
        assert_eq!((part(&parts, "monitoring").kept, part(&parts, "automaticActions").notes.len()), (1, 1));

        let (replaced, parts) = plan(&base, &backup, Mode::Replace, &access.shared_groups());
        assert_eq!(replaced.phones, backup.phones);
        assert_eq!(replaced.groups.as_ref().unwrap().iter().map(|g| (g.id.as_str(), g.name.as_str(), g.members.len())).collect::<Vec<_>>(), [("g1", "LAB", 1), ("g3", "New", 1)]);
        assert_eq!((&replaced.wireless, replaced.virtual_displays_per_phone, &replaced.monitoring, &replaced.automatic_actions), (&backup.wireless, Some(3), &backup.monitoring, &backup.automatic_actions));
        assert!(replaced.user_config.as_ref().unwrap()["adboard-a"]["at"].as_u64().unwrap() > 1_000_000_000_000, "newer than what browsers have");
        assert_eq!((part(&parts, "phones").removed, part(&parts, "groups").removed, part(&parts, "wireless").removed), (1, 1, 1));
        // A part that is not in the file stays.
        let (nothing, parts) = plan(&base, &Settings { version: VERSION, ..Settings::default() }, Mode::Replace, &access.shared_groups());
        assert!(nothing == base && parts.is_empty());
    }

    #[test]
    fn a_file_never_changes_who_may_use_which_phone() {
        let access = AccessStore::memory();
        let lab = access.create_group("Lab", None).unwrap();
        access.change_members(&lab.id, &["s24".into()], &[]).unwrap();
        access.set_grant("alice", Target::Group(lab.id.clone()), Some(Level::Admin)).unwrap();
        let now = collect(&sources(&access));
        for (mode, groups) in [(Mode::Merge, vec![group(&lab.id, "Lab", &["s24", "s23"])]), (Mode::Replace, vec![group(&lab.id, "Lab", &["s23"])]), (Mode::Replace, vec![])] {
            let backup = Settings { version: VERSION, groups: Some(groups), ..Settings::default() };
            let (next, parts) = plan(&now, &backup, mode, &access.shared_groups());
            assert_eq!(next.groups, now.groups, "{mode:?}");
            assert_eq!(part(&parts, "groups").removed, 0);
            assert!(write(&now, next, &access).is_empty());
            assert_eq!(access.snapshot().level_user("alice", "s23"), Level::None);
        }
        // And the store refuses it, whoever asks.
        assert!(access.set_labels(vec![], Default::default()).is_err());
        assert_eq!(access.snapshot().level_user("alice", "s24"), Level::Admin);
    }

    #[test]
    fn a_damaged_or_newer_backup_is_refused_before_anything_changes() {
        let with = |change: Value| {
            let mut value = json!({ "version": 1 });
            value.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            let mut settings: Settings = serde_json::from_value(value).map_err(|e| e.to_string())?;
            check(&mut settings).map(|()| settings)
        };
        assert!(with(json!({ "version": 2 })).unwrap_err().contains("newer ADBoard"));
        assert!(with(json!({ "version": 0 })).is_err());
        assert!(with(json!({ "wireless": [{ "host": "10.0.0.1; reboot", "port": 5555 }] })).is_err());
        assert!(with(json!({ "groups": [{ "id": "a", "name": "A", "color": "#000000" }, { "id": "b", "name": "a", "color": "#000000" }] })).is_err());
        assert!(with(json!({ "automaticActions": { "enabled": true, "rules": [{ "id": "a", "name": "A", "trigger": { "kind": "full moon" }, "action": { "type": "restartVideo" }, "cooldownSecs": 60, "maxPerHour": 1 }] } })).is_err());
        let mut wrong = serde_json::to_value(Monitoring::of(&notify::Settings::default())).unwrap();
        wrong["categories"]["device"] = json!("shout");
        assert!(with(json!({ "monitoring": wrong })).unwrap_err().contains("Notification rules"));
        // Unknown things are left out, known ones are tidied.
        let good = with(json!({ "later": true, "phones": { "s24": { "name": "  A\nB  " }, "s23": {} }, "userConfig": { "adboard-x": { "value": 7 }, "adboard-y": { "value": "ok" }, "adboard-shell-history": { "value": "x" } } })).unwrap();
        assert_eq!(good.phones.unwrap().into_iter().map(|(id, m)| (id, m.name)).collect::<Vec<_>>(), [("s24".to_string(), "AB".to_string())]);
        assert_eq!(good.user_config.unwrap().keys().collect::<Vec<_>>(), ["adboard-y"]);
    }
}
