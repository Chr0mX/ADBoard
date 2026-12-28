//! Moving macros, scripts, apps and phone groups between two controllers (Settings, *Controllers*, Compare).
//!
//! First both sides are read and compared ([`compare`]); nothing is written. Then the person chooses items and a
//! direction. Each choice carries the digests the list was made from, so an item that changed on either side meanwhile
//! is refused instead of overwritten ([`transfer`]), and so is one that is newer where it would go, unless that was
//! ticked for it. The library that is written to keeps its earlier version first.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::controllers::{self, Entry};
use crate::shared_store::{PutError, SharedStore};
use crate::users::sha256_hex;

/// As many macros as a library holds.
const MAX_MACROS: usize = 50;
const MAX_LIBRARY: u64 = 9 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Macro,
    Script,
    App,
    Group,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Macro, Kind::Script, Kind::App, Kind::Group];

    /// The list it is in.
    fn list(self) -> &'static str {
        match self {
            Kind::Macro => "tabs",
            Kind::Script => "macros",
            Kind::App => "apps",
            Kind::Group => "groups",
        }
    }
}

/// One controller's library.
#[derive(Debug, Clone, Default)]
pub struct Side {
    pub macros: Value,
    pub macros_rev: u64,
    pub desk: Value,
    pub desk_rev: u64,
    pub phones: HashSet<String>,
}

impl Side {
    fn library(&self, kind: Kind) -> &Value {
        if kind == Kind::Macro { &self.macros } else { &self.desk }
    }

    fn items(&self, kind: Kind) -> impl Iterator<Item = &Value> {
        self.library(kind).get(kind.list()).and_then(Value::as_array).into_iter().flatten().filter(|v| id_of(v).is_some())
    }

    fn item(&self, kind: Kind, id: &str) -> Option<&Value> {
        self.items(kind).find(|v| id_of(v) == Some(id))
    }
}

fn id_of(item: &Value) -> Option<&str> {
    item.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())
}

fn name_of(item: &Value) -> String {
    item.get("name").and_then(Value::as_str).unwrap_or("(no name)").chars().take(120).collect()
}

fn updated(item: &Value) -> Option<u64> {
    item.get("updatedAt").and_then(Value::as_f64).filter(|at| *at > 0.0).map(|at| at as u64)
}

/// What an item says, without what is only about one controller: when it was saved, how often, and which phones are
/// ticked there. The order of its fields does not count.
fn digest(kind: Kind, item: &Value) -> String {
    fn write(value: &Value, out: &mut String) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.iter().filter(|(_, v)| !v.is_null()).map(|(k, _)| k).collect();
                keys.sort_unstable();
                out.push('{');
                for key in keys {
                    out.push_str(&json!(key).to_string());
                    out.push(':');
                    write(&map[key], out);
                    out.push(',');
                }
                out.push('}');
            }
            Value::Array(list) => {
                out.push('[');
                for item in list {
                    write(item, out);
                    out.push(',');
                }
                out.push(']');
            }
            // 5 and 5.0 are the same number.
            Value::Number(n) => out.push_str(&n.as_f64().map_or_else(|| n.to_string(), |f| f.to_string())),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut bare = item.clone();
    if let (Kind::Macro, Some(map)) = (kind, bare.as_object_mut()) {
        for key in ["updatedAt", "createdAt", "targetIds"] {
            map.remove(key);
        }
        if let Some(flow) = map.get_mut("flow").and_then(Value::as_object_mut) {
            flow.remove("revision");
        }
    }
    let mut text = String::new();
    write(&bare, &mut text);
    sha256_hex(&text)[..24].to_string()
}

/* ------------------------------ comparing ------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Same,
    OnlyHere,
    OnlyThere,
    NewerHere,
    NewerThere,
    /// They differ and nothing says which is newer (scripts, apps and groups have no date).
    Different,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    pub digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
    /// Steps of a macro or script, phones of a group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    /// Its name on the other controller, when that is another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_there: Option<String>,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub here: Option<Copy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub there: Option<Copy>,
}

fn copy_of(kind: Kind, item: &Value) -> Copy {
    let steps = item.get("flow").filter(|f| f.is_object()).unwrap_or(item).get("steps");
    let size = if kind == Kind::Group { item.get("deviceIds") } else { steps }.and_then(Value::as_array).map(Vec::len);
    Copy { digest: digest(kind, item), updated_at: updated(item), size }
}

fn state_of(here: Option<&Copy>, there: Option<&Copy>) -> State {
    match (here, there) {
        (Some(_), None) => State::OnlyHere,
        (None, _) => State::OnlyThere,
        (Some(a), Some(b)) if a.digest == b.digest => State::Same,
        (Some(a), Some(b)) => match (a.updated_at, b.updated_at) {
            (Some(mine), Some(theirs)) if mine > theirs => State::NewerHere,
            (Some(mine), Some(theirs)) if mine < theirs => State::NewerThere,
            _ => State::Different,
        },
    }
}

/// Everything either side has, with how it compares.
pub fn compare(here: &Side, there: &Side) -> Vec<Item> {
    let mut out = Vec::new();
    for kind in Kind::ALL {
        for mine in here.items(kind) {
            let id = id_of(mine).unwrap_or_default();
            let theirs = there.item(kind, id);
            let (a, b) = (copy_of(kind, mine), theirs.map(|t| copy_of(kind, t)));
            let (name, name_there) = (name_of(mine), theirs.map(name_of));
            out.push(Item { kind, id: id.into(), state: state_of(Some(&a), b.as_ref()), name_there: name_there.filter(|n| *n != name), name, here: Some(a), there: b });
        }
        for theirs in there.items(kind).filter(|t| here.item(kind, id_of(t).unwrap_or_default()).is_none()) {
            out.push(Item { kind, id: id_of(theirs).unwrap_or_default().into(), name: name_of(theirs), name_there: None, state: State::OnlyThere, here: None, there: Some(copy_of(kind, theirs)) });
        }
    }
    out
}

/* ------------------------------ moving ------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// From the other controller to this one.
    Pull,
    /// From this one to the other.
    Push,
}

/// One ticked item, as the list showed it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wanted {
    pub kind: Kind,
    pub id: String,
    /// The digests of the list; missing where the item was not.
    #[serde(default)]
    pub here: Option<String>,
    #[serde(default)]
    pub there: Option<String>,
    /// Also when the copy that is replaced is newer, or nothing says which one is.
    #[serde(default)]
    pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    /// An older copy was replaced (and is kept in that controller's versions).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
    /// Why nothing was done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

fn free_name(name: &str, list: &[Value], id: &str) -> String {
    let taken = |wanted: &str| list.iter().filter(|v| id_of(v) != Some(id)).any(|v| name_of(v).trim().to_lowercase() == wanted.to_lowercase());
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|n| format!("{name} {n}")).find(|candidate| !taken(candidate)).expect("some number is free")
}

/// The library of `to` with the wanted items of `from` in it, and what became of each.
pub fn transfer(from: &Side, to: &Side, direction: Direction, wanted: &[Wanted]) -> (Side, Vec<Outcome>) {
    let mut next = to.clone();
    let mut outcomes = Vec::new();
    for want in wanted {
        let kind = want.kind;
        let (source, target) = (from.item(kind, &want.id), to.item(kind, &want.id));
        let mut outcome = Outcome { kind, id: want.id.clone(), name: source.or(target).map(name_of).unwrap_or_default(), replaced: false, why: None };
        let (listed_source, listed_target) = if direction == Direction::Pull { (&want.there, &want.here) } else { (&want.here, &want.there) };
        let as_listed = |item: Option<&Value>, listed: &Option<String>| item.map(|i| digest(kind, i)) == *listed;
        let result = (|| {
            let source = source.ok_or("It is no longer there.")?;
            if !as_listed(Some(source), listed_source) || !as_listed(target, listed_target) {
                return Err("It changed since the list was made. Compare again.");
            }
            if let Some(old) = target {
                let (a, b) = (copy_of(kind, source), copy_of(kind, old));
                match state_of(Some(&a), Some(&b)) {
                    State::Same => return Err("Both are the same already."),
                    State::NewerHere => {}
                    State::NewerThere if !want.overwrite => return Err("The copy it would replace is newer."),
                    _ if !want.overwrite => return Err("They differ, and nothing says which is newer."),
                    _ => {}
                }
            }
            let library = if kind == Kind::Macro { &mut next.macros } else { &mut next.desk };
            if !library.is_object() {
                *library = if kind == Kind::Macro { json!({ "version": 1 }) } else { json!({}) };
            }
            let list = library.as_object_mut().expect("an object").entry(kind.list()).or_insert_with(|| json!([]));
            let list = list.as_array_mut().ok_or("The library there cannot be read.")?;
            let mut item = source.clone();
            let name = free_name(&name_of(source), list, &want.id);
            let map: &mut Map<String, Value> = item.as_object_mut().ok_or("It cannot be read.")?;
            map.insert("name".into(), json!(name));
            if kind == Kind::Macro {
                // Which phones are ticked is each controller's own; a new macro keeps those that are there.
                let ticked = match target {
                    Some(old) => old.get("targetIds").cloned().unwrap_or_else(|| json!([])),
                    None => {
                        let ids = source.get("targetIds").and_then(Value::as_array).into_iter().flatten();
                        ids.filter(|id| id.as_str().is_some_and(|id| to.phones.contains(id))).cloned().collect()
                    }
                };
                map.insert("targetIds".into(), ticked);
            }
            match list.iter().position(|v| id_of(v) == Some(&want.id)) {
                Some(at) => {
                    list[at] = item;
                    outcome.replaced = true;
                }
                None if kind == Kind::Macro && list.len() >= MAX_MACROS => return Err("There are already 50 macros there."),
                None => list.push(item),
            }
            outcome.name = name;
            Ok(())
        })();
        outcome.why = result.err().map(str::to_string);
        outcomes.push(outcome);
    }
    (next, outcomes)
}

/* ------------------------------ the two sides ------------------------------ */

pub fn read_here(store: &SharedStore, phones: HashSet<String>) -> Side {
    let get = |name: &str| store.get(name).map(|s| (s.value, s.rev)).unwrap_or_default();
    let ((macros, macros_rev), (desk, desk_rev)) = (get("macros"), get("desk"));
    Side { macros, macros_rev, desk, desk_rev, phones }
}

async fn fetch(entry: &Entry, path: &str) -> Result<Value, String> {
    let reply = controllers::call(entry, "GET", path, None, MAX_LIBRARY).await?;
    match reply.status {
        200 => serde_json::from_str(&reply.body).map_err(|_| format!("{} sent an unreadable answer", entry.name)),
        401 | 403 => Err(format!("{} does not accept the saved token.", entry.name)),
        status => Err(format!("{} answered HTTP {status} for {path}", entry.name)),
    }
}

/// The other controller's library.
pub async fn read_there(entry: &Entry) -> Result<Side, String> {
    if entry.token.is_empty() {
        return Err(format!("Save {}'s token first: its library is only for its Global Admins.", entry.name));
    }
    let health = fetch(entry, "/api/health").await?;
    if health["agent"] != "adboard-agent" {
        return Err(format!("There is no ADBoard at {}'s address.", entry.name));
    }
    if health["role"] == "agent" {
        return Err(format!("{} is in Agent mode: it keeps no macros of its own.", entry.name));
    }
    let (macros, desk, devices) = tokio::join!(fetch(entry, "/api/store/macros"), fetch(entry, "/api/store/desk"), fetch(entry, "/api/devices"));
    let (macros, desk, devices) = (macros?, desk?, devices?);
    let rev = |stored: &Value| stored["rev"].as_u64().unwrap_or(0);
    let phones = devices.as_array().into_iter().flatten().filter_map(|d| d["id"].as_str().map(str::to_string)).collect();
    Ok(Side { macros_rev: rev(&macros), desk_rev: rev(&desk), macros: macros["value"].clone(), desk: desk["value"].clone(), phones })
}

const CHANGED: &str = "The library there was changed at the same moment. Compare again.";

/// Save what differs between `old` and `next` here. The earlier version is kept first, or nothing is saved.
pub fn write_here(store: &SharedStore, old: &Side, next: &Side) -> Result<(), String> {
    for (name, before, value, rev) in [("macros", &old.macros, &next.macros, old.macros_rev), ("desk", &old.desk, &next.desk, old.desk_rev)] {
        if before == value {
            continue;
        }
        store.put_reversible(name, value.clone(), rev).map_err(|error| match error {
            PutError::Conflict(_) => CHANGED.to_string(),
            PutError::TooLarge => "The library would get too large.".to_string(),
            PutError::Io(why) => why,
            PutError::UnknownName => "no such library".to_string(),
        })?;
    }
    Ok(())
}

/// The same on the other controller, which keeps its earlier version as it does for every save.
pub async fn write_there(entry: &Entry, old: &Side, next: &Side) -> Result<(), String> {
    for (name, before, value, rev) in [("macros", &old.macros, &next.macros, old.macros_rev), ("desk", &old.desk, &next.desk, old.desk_rev)] {
        if before == value {
            continue;
        }
        let body = json!({ "value": value, "baseRev": rev }).to_string();
        let reply = controllers::call(entry, "PUT", &format!("/api/store/{name}"), Some(&body), MAX_LIBRARY).await?;
        match reply.status {
            200..=299 => {}
            409 => return Err(CHANGED.into()),
            413 => return Err("The library there would get too large.".into()),
            401 | 403 => return Err(format!("{} does not accept the saved token.", entry.name)),
            status => return Err(format!("{} answered HTTP {status}", entry.name)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str, name: &str, at: u64, step: &str) -> Value {
        json!({ "id": id, "name": name, "steps": [], "targetIds": ["s24", "far"], "updatedAt": at, "createdAt": 1, "flow": { "schema": 2, "revision": at, "steps": [{ "id": step }] } })
    }

    fn side(tabs: Vec<Value>, scripts: Vec<Value>, phones: &[&str]) -> Side {
        Side { macros: json!({ "version": 1, "tabs": tabs, "activeId": null }), macros_rev: 3, desk: json!({ "macros": scripts, "variables": { "pin": "keep me" } }), desk_rev: 4, phones: phones.iter().map(|p| p.to_string()).collect() }
    }

    fn state(items: &[Item], id: &str) -> State {
        items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id}")).state
    }

    /// The choice the page sends for an item of the list.
    fn want(items: &[Item], id: &str, overwrite: bool) -> Wanted {
        let item = items.iter().find(|i| i.id == id).unwrap();
        Wanted { kind: item.kind, id: id.into(), here: item.here.as_ref().map(|c| c.digest.clone()), there: item.there.as_ref().map(|c| c.digest.clone()), overwrite }
    }

    fn two() -> (Side, Side) {
        let here = side(
            vec![tab("same", "Same", 5, "a"), tab("mine", "Mine", 5, "a"), tab("newer-here", "N", 9, "a"), tab("newer-there", "T", 5, "a")],
            vec![json!({ "id": "s1", "name": "Script", "steps": [1] })],
            &["s24"],
        );
        // The same macro saved at another time, with other phones and its fields in another order.
        let mut same = json!({ "createdAt": 7, "flow": { "steps": [{ "id": "a" }], "schema": 2.0, "revision": 40 }, "steps": [], "updatedAt": 99, "name": "Same", "id": "same" });
        same["targetIds"] = json!([]);
        let there = side(
            vec![same, tab("newer-here", "N", 5, "b"), tab("newer-there", "T", 9, "b"), tab("theirs", "Mine", 5, "b")],
            vec![json!({ "id": "s1", "name": "Script", "steps": [2] }), json!({ "id": "s2", "name": "Other", "steps": [] })],
            &["far"],
        );
        (here, there)
    }

    #[test]
    fn the_list_says_what_is_new_changed_and_newer() {
        let (here, there) = two();
        let items = compare(&here, &there);
        for (id, expected) in [("same", State::Same), ("mine", State::OnlyHere), ("theirs", State::OnlyThere), ("newer-here", State::NewerHere), ("newer-there", State::NewerThere), ("s1", State::Different), ("s2", State::OnlyThere)] {
            assert_eq!(state(&items, id), expected, "{id}");
        }
        assert_eq!(items.len(), 7);
        let empty = compare(&Side::default(), &there);
        assert!(empty.iter().all(|i| i.state == State::OnlyThere) && empty.len() == 6);
    }

    #[test]
    fn a_newer_edit_is_never_overwritten_silently() {
        let (here, there) = two();
        let items = compare(&here, &there);
        let ids = ["same", "theirs", "newer-here", "newer-there", "s1", "s2"];
        let careful: Vec<Wanted> = ids.iter().map(|id| want(&items, id, false)).collect();
        let (next, done) = transfer(&there, &here, Direction::Pull, &careful);
        let why = |id: &str| done.iter().find(|o| o.id == id).unwrap().why.clone();
        assert!(why("same").unwrap().contains("same already"));
        assert!(why("newer-here").unwrap().contains("newer"));
        assert!(why("s1").unwrap().contains("nothing says"));
        assert_eq!((why("theirs"), why("newer-there"), why("s2")), (None, None, None));
        // What was not taken is as it was, and so is everything around it.
        assert_eq!(next.item(Kind::Macro, "newer-here"), here.item(Kind::Macro, "newer-here"));
        assert_eq!(next.item(Kind::Script, "s1"), here.item(Kind::Script, "s1"));
        assert_eq!(next.desk["variables"], here.desk["variables"]);
        let taken = next.item(Kind::Macro, "newer-there").unwrap();
        assert_eq!((&taken["flow"]["steps"][0]["id"], &taken["updatedAt"]), (&json!("b"), &json!(9)));
        assert_eq!(taken["targetIds"], json!(["s24", "far"]), "the phones ticked here stay");
        let new = next.item(Kind::Macro, "theirs").unwrap();
        assert_eq!((&new["name"], &new["targetIds"]), (&json!("Mine 2"), &json!(["s24"])), "a free name, and only phones that are here");

        // Asked for by name, it is.
        let (next, done) = transfer(&there, &here, Direction::Pull, &[want(&items, "newer-here", true), want(&items, "s1", true)]);
        assert!(done.iter().all(|o| o.why.is_none() && o.replaced), "{done:?}");
        assert_eq!(next.item(Kind::Script, "s1").unwrap()["steps"], json!([2]));
        // The other way round the same rules hold.
        let (_, done) = transfer(&here, &there, Direction::Push, &[want(&items, "newer-there", false), want(&items, "newer-here", false), want(&items, "mine", false)]);
        assert_eq!(done.iter().map(|o| o.why.is_none()).collect::<Vec<_>>(), [false, true, true]);
    }

    #[test]
    fn a_change_after_the_list_was_made_is_noticed() {
        let (here, there) = two();
        let items = compare(&here, &there);
        for (mut a, mut b, id) in [(here.clone(), there.clone(), "newer-there"), (here.clone(), there.clone(), "theirs")] {
            // Changed at the source …
            b.macros["tabs"].as_array_mut().unwrap().iter_mut().for_each(|t| t["notes"] = json!("just now"));
            let (next, done) = transfer(&b, &a, Direction::Pull, &[want(&items, id, true)]);
            assert!(done[0].why.as_ref().unwrap().contains("Compare again") && next.macros == a.macros);
            // … or where it goes, even with overwriting allowed.
            b = there.clone();
            a.macros["tabs"].as_array_mut().unwrap().push(tab("theirs", "Mine", 50, "c"));
            a.macros["tabs"][3]["notes"] = json!("just now");
            let (next, done) = transfer(&b, &a, Direction::Pull, &[want(&items, id, true)]);
            assert!(done[0].why.as_ref().unwrap().contains("Compare again") && next.macros == a.macros, "{id}");
        }
        let (_, done) = transfer(&Side::default(), &here, Direction::Pull, &[want(&items, "theirs", true)]);
        assert!(done[0].why.as_ref().unwrap().contains("no longer"));
    }

    #[test]
    fn the_earlier_library_is_kept_before_it_is_changed() {
        let dir = std::env::temp_dir().join(format!("adboard-sync-{}", uuid::Uuid::new_v4().simple()));
        let store = SharedStore::new(dir.clone());
        let (here, there) = two();
        store.put("macros", here.macros.clone(), 0).unwrap();
        store.put("desk", here.desk.clone(), 0).unwrap();
        let now = read_here(&store, here.phones.clone());
        let items = compare(&now, &there);
        let (next, _) = transfer(&there, &now, Direction::Pull, &[want(&items, "theirs", false)]);
        write_here(&store, &now, &next).unwrap();
        assert_eq!(store.history("macros").unwrap().len(), 1);
        assert!(store.history("desk").unwrap().is_empty(), "nothing changed there, so nothing was written");
        // A save in between wins.
        assert!(write_here(&store, &now, &Side { macros: json!({ "tabs": [] }), ..now.clone() }).unwrap_err().contains("Compare again"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
