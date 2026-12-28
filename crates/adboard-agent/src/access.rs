//! Who may do what to which phone: groups, grants and per-phone details (docs/auth.md, "Users and groups").
//!
//! Four levels, lowest to highest: **No Access**, **View Only**, **Control**, **Full Admin**. A user gets a level on a
//! *phone* or on a *group* (a phone can be in many groups, so a group doubles as a tag). The level a user ends up with on a
//! phone is decided in one place, [`Snapshot::effective_user`]:
//!
//! 1. an explicit grant on the phone itself wins outright, including an explicit No Access;
//! 2. otherwise the highest level among the groups the phone is in;
//! 3. otherwise No Access.
//!
//! Global Admins, the local admin and the server token have full access to everything and are never looked up here.
//! The store keeps the data (`config/auth.access.json`) and an immutable [`Snapshot`] with every lookup table prebuilt;
//! request checks only read the snapshot (a few hash lookups, no disk, no locking beyond an `Arc` clone), and every change
//! swaps in a fresh one.

use crate::principal::Principal;
use crate::users::Role;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

pub const MAX_GROUPS: usize = 200;
const MAX_NAME_CHARS: usize = 48;
const MAX_NOTES_CHARS: usize = 500;
const MAX_TAG_CHARS: usize = 32;
const MAX_TAGS: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    None,
    View,
    Control,
    Admin,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::None => "No Access",
            Level::View => "View Only",
            Level::Control => "Control",
            Level::Admin => "Full Admin",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub enum Target {
    Phone(String),
    Group(String),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Grant {
    pub user_id: String,
    pub target: Target,
    pub level: Level,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    /// Phone ids.
    #[serde(default)]
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PhoneMeta {
    /// Shown instead of the phone's own name, for everyone. Empty = not renamed.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub notes: String,
    /// Free labels for finding phones. They give nobody any access.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl PhoneMeta {
    /// As the edit functions would have saved it.
    pub fn tidied(self) -> Self {
        let mut tags: Vec<String> = Vec::new();
        for tag in self.tags.iter().map(|t| tidy(t, MAX_TAG_CHARS)).filter(|t| !t.is_empty()) {
            if !tags.contains(&tag) && tags.len() < MAX_TAGS {
                tags.push(tag);
            }
        }
        Self { name: tidy(&self.name, MAX_NAME_CHARS), notes: tidy(&self.notes, MAX_NOTES_CHARS), tags }
    }

    /// With what `other` has where nothing was entered here, and its further tags.
    pub fn filled_from(&self, other: &PhoneMeta) -> Self {
        let first = |mine: &str, theirs: &str| if mine.is_empty() { theirs.to_string() } else { mine.to_string() };
        let tags = self.tags.iter().chain(&other.tags).cloned().collect();
        Self { name: first(&self.name, &other.name), notes: first(&self.notes, &other.notes), tags }.tidied()
    }
}

/// Groups from a file: names and colours as the edit functions allow them, no id or name twice.
pub fn checked_groups(groups: Vec<Group>) -> Result<Vec<Group>, String> {
    if groups.len() > MAX_GROUPS {
        return Err(format!("At most {MAX_GROUPS} groups."));
    }
    let mut out: Vec<Group> = Vec::new();
    for group in groups {
        let name = tidy(&group.name, MAX_NAME_CHARS);
        let good_id = !group.id.is_empty() && group.id.len() <= 64 && group.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if name.is_empty() || !good_id {
            return Err("A group has no usable name or id.".into());
        }
        if out.iter().any(|g| g.id == group.id || g.name.to_lowercase() == name.to_lowercase()) {
            return Err(format!("The group \"{name}\" is in the file twice."));
        }
        let color = valid_color(&group.color).unwrap_or_else(|| DEFAULT_COLORS[out.len() % DEFAULT_COLORS.len()].to_string());
        let mut members: Vec<String> = Vec::new();
        for phone in group.members {
            if !phone.is_empty() && phone.len() <= 200 && !members.contains(&phone) {
                members.push(phone);
            }
        }
        out.push(Group { id: group.id, name, color, members });
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct AccessData {
    #[serde(default)]
    groups: Vec<Group>,
    #[serde(default)]
    grants: Vec<Grant>,
    #[serde(default)]
    phones: HashMap<String, PhoneMeta>,
}

/// A group named in "where this level comes from".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GroupRef {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "groups", rename_all = "lowercase")]
pub enum Source {
    /// Global Admin, local admin or server: everything.
    Global,
    /// Set on this phone for this user.
    Phone,
    /// Inherited: the group(s) that give the highest level.
    Groups(Vec<GroupRef>),
    /// Nothing grants anything.
    Default,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Effective {
    pub level: Level,
    pub source: Source,
}

impl Effective {
    fn global() -> Self {
        Self { level: Level::Admin, source: Source::Global }
    }
}

/// Everything a request check needs, prebuilt. Immutable; replaced as a whole when anything changes.
#[derive(Debug, Default)]
pub struct Snapshot {
    groups: HashMap<String, Group>,
    /// phone id -> ids of the groups containing it
    phone_groups: HashMap<String, Vec<String>>,
    /// (user id, phone id) -> explicit level
    phone_grants: HashMap<(String, String), Level>,
    /// user id -> (group id, level)
    group_grants: HashMap<String, Vec<(String, Level)>>,
    phones: HashMap<String, PhoneMeta>,
}

impl Snapshot {
    fn build(data: &AccessData) -> Self {
        let mut snap = Snapshot { phones: data.phones.clone(), ..Snapshot::default() };
        for group in &data.groups {
            snap.groups.insert(group.id.clone(), group.clone());
            for phone in &group.members {
                snap.phone_groups.entry(phone.clone()).or_default().push(group.id.clone());
            }
        }
        for grant in &data.grants {
            match &grant.target {
                Target::Phone(phone) => {
                    snap.phone_grants.insert((grant.user_id.clone(), phone.clone()), grant.level);
                }
                Target::Group(group) if snap.groups.contains_key(group) && grant.level > Level::None => {
                    snap.group_grants.entry(grant.user_id.clone()).or_default().push((group.clone(), grant.level));
                }
                Target::Group(_) => {}
            }
        }
        snap
    }

    fn group_ref(&self, id: &str) -> Option<GroupRef> {
        self.groups.get(id).map(|g| GroupRef { id: g.id.clone(), name: g.name.clone(), color: g.color.clone() })
    }

    /// The level (and where it comes from) a standard user has on a phone.
    pub fn effective_user(&self, user_id: &str, phone: &str) -> Effective {
        if let Some(level) = self.phone_grants.get(&(user_id.to_string(), phone.to_string())) {
            return Effective { level: *level, source: Source::Phone };
        }
        let Some(in_groups) = self.phone_groups.get(phone) else {
            return Effective { level: Level::None, source: Source::Default };
        };
        let mut best = Level::None;
        let mut from: Vec<GroupRef> = Vec::new();
        for (group, level) in self.group_grants.get(user_id).into_iter().flatten() {
            if !in_groups.contains(group) {
                continue;
            }
            if *level > best {
                best = *level;
                from.clear();
            }
            if *level == best && best > Level::None {
                from.extend(self.group_ref(group));
            }
        }
        if best == Level::None {
            return Effective { level: Level::None, source: Source::Default };
        }
        from.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Effective { level: best, source: Source::Groups(from) }
    }

    pub fn effective(&self, principal: &Principal, phone: &str) -> Effective {
        match principal {
            Principal::User(user) if user.role == Role::Standard => self.effective_user(&user.id, phone),
            _ => Effective::global(),
        }
    }

    /// Just the level: the hot path for stream and control checks.
    pub fn level(&self, principal: &Principal, phone: &str) -> Level {
        match principal {
            Principal::User(user) if user.role == Role::Standard => self.level_user(&user.id, phone),
            _ => Level::Admin,
        }
    }

    pub fn level_user(&self, user_id: &str, phone: &str) -> Level {
        if let Some(level) = self.phone_grants.get(&(user_id.to_string(), phone.to_string())) {
            return *level;
        }
        let Some(in_groups) = self.phone_groups.get(phone) else { return Level::None };
        self.group_grants
            .get(user_id)
            .into_iter()
            .flatten()
            .filter(|(group, _)| in_groups.contains(group))
            .map(|(_, level)| *level)
            .max()
            .unwrap_or(Level::None)
    }

    /// May this principal manage the group (rename it, change its members and its access list)?
    pub fn manages_group(&self, principal: &Principal, group: &str) -> bool {
        match principal {
            Principal::User(user) if user.role == Role::Standard => {
                self.group_grants.get(&user.id).into_iter().flatten().any(|(g, level)| g == group && *level == Level::Admin)
            }
            _ => self.groups.contains_key(group) || matches!(principal, Principal::Server | Principal::LocalAdmin),
        }
    }

    /// The groups a phone is in.
    pub fn groups_of(&self, phone: &str) -> Vec<GroupRef> {
        let mut out: Vec<GroupRef> = self.phone_groups.get(phone).into_iter().flatten().filter_map(|id| self.group_ref(id)).collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }

    pub fn meta(&self, phone: &str) -> Option<&PhoneMeta> {
        self.phones.get(phone)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.get(id)
    }

    /// Full Admin on at least one phone or group (so they may stage uploads for the phones they administer).
    pub fn admins_any(&self, user_id: &str) -> bool {
        self.group_grants.get(user_id).into_iter().flatten().any(|(_, level)| *level == Level::Admin)
            || self.phone_grants.iter().any(|((user, _), level)| user == user_id && *level == Level::Admin)
    }

    /// Does this user have any grant at all (so the UI knows whether to show Groups to them)?
    pub fn manages_any_group(&self, user_id: &str) -> bool {
        self.group_grants.get(user_id).into_iter().flatten().any(|(_, level)| *level == Level::Admin)
    }
}

fn tidy(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

fn valid_color(color: &str) -> Option<String> {
    let c = color.trim();
    let hex = c.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit())).then(|| format!("#{}", hex.to_ascii_lowercase()))
}

pub const DEFAULT_COLORS: [&str; 8] = ["#3dcc8a", "#4aa3ff", "#ff9f43", "#ff6b81", "#b388ff", "#f6d365", "#26c6da", "#8d99ae"];

/// What changed, for the audit log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MemberChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

pub struct AccessStore {
    file: Option<PathBuf>,
    data: Mutex<AccessData>,
    snapshot: RwLock<Arc<Snapshot>>,
}

impl AccessStore {
    #[cfg(test)]
    pub fn memory() -> Self {
        Self { file: None, data: Mutex::new(AccessData::default()), snapshot: RwLock::new(Arc::new(Snapshot::default())) }
    }

    pub fn open(file: PathBuf) -> Self {
        let data = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str::<AccessData>(&text).unwrap_or_else(|error| {
                tracing::warn!(path = %file.display(), %error, "ignoring unreadable access file");
                AccessData::default()
            }),
            Err(_) => AccessData::default(),
        };
        let snapshot = Arc::new(Snapshot::build(&data));
        Self { file: Some(file), data: Mutex::new(data), snapshot: RwLock::new(snapshot) }
    }

    /// The current lookup tables. Cheap: an `Arc` clone.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&self.snapshot.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Apply a change to the data, save it, and publish a fresh snapshot. Nothing changes if the closure fails or the file
    /// cannot be written.
    fn change<T>(&self, apply: impl FnOnce(&mut AccessData) -> Result<T, String>) -> Result<T, String> {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = data.clone();
        let result = apply(&mut next)?;
        if let Some(path) = &self.file {
            write_file(path, &next).map_err(|e| format!("Could not save the access settings: {e}"))?;
        }
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(Snapshot::build(&next));
        *data = next;
        Ok(result)
    }

    pub fn groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = self.data.lock().unwrap_or_else(|e| e.into_inner()).groups.clone();
        groups.sort_by_key(|g| g.name.to_lowercase());
        groups
    }

    /// What describes phones and lets nobody in: the groups, and each phone's name, notes and tags.
    pub fn labels(&self) -> (Vec<Group>, std::collections::BTreeMap<String, PhoneMeta>) {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        (data.groups.clone(), data.phones.clone().into_iter().collect())
    }

    /// The groups that give somebody a level: who is in them decides who may do what.
    pub fn shared_groups(&self) -> std::collections::HashSet<String> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        data.grants.iter().filter_map(|g| if let Target::Group(id) = &g.target { Some(id.clone()) } else { None }).collect()
    }

    /// Put other labels in their place (a restored backup). Grants stay; refused when it would change what one of them
    /// covers.
    pub fn set_labels(&self, groups: Vec<Group>, phones: std::collections::BTreeMap<String, PhoneMeta>) -> Result<(), String> {
        let groups = checked_groups(groups)?;
        self.change(|data| {
            for grant in &data.grants {
                let Target::Group(id) = &grant.target else { continue };
                let members = |list: &[Group]| list.iter().find(|g| &g.id == id).map(|g| g.members.iter().cloned().collect::<std::collections::BTreeSet<_>>());
                if members(&data.groups) != members(&groups) {
                    return Err("a group that gives people access would change".into());
                }
            }
            data.groups = groups;
            data.phones = phones.into_iter().map(|(id, meta)| (id, meta.tidied())).filter(|(_, m)| *m != PhoneMeta::default()).collect();
            Ok(())
        })
    }

    pub fn grants(&self) -> Vec<Grant> {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).grants.clone()
    }

    #[cfg(test)]
    pub fn phones(&self) -> HashMap<String, PhoneMeta> {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).phones.clone()
    }

    pub fn create_group(&self, name: &str, color: Option<&str>) -> Result<Group, String> {
        let name = tidy(name, MAX_NAME_CHARS);
        if name.is_empty() {
            return Err("Give the group a name.".into());
        }
        let color = match color.filter(|c| !c.trim().is_empty()) {
            Some(c) => valid_color(c).ok_or("The colour must look like #3dcc8a.")?,
            None => String::new(),
        };
        self.change(|data| {
            if data.groups.len() >= MAX_GROUPS {
                return Err(format!("At most {MAX_GROUPS} groups can be created."));
            }
            if data.groups.iter().any(|g| g.name.to_lowercase() == name.to_lowercase()) {
                return Err(format!("There is already a group named \"{name}\"."));
            }
            let color = if color.is_empty() { DEFAULT_COLORS[data.groups.len() % DEFAULT_COLORS.len()].to_string() } else { color };
            let group = Group { id: format!("g_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]), name, color, members: Vec::new() };
            data.groups.push(group.clone());
            Ok(group)
        })
    }

    /// Rename and/or recolour. Returns the group as it is now and a short description of what changed.
    pub fn update_group(&self, id: &str, name: Option<&str>, color: Option<&str>) -> Result<(Group, Vec<String>), String> {
        let name = name.map(|n| tidy(n, MAX_NAME_CHARS));
        let color = match color {
            Some(c) => Some(valid_color(c).ok_or("The colour must look like #3dcc8a.")?),
            None => None,
        };
        self.change(|data| {
            let index = data.groups.iter().position(|g| g.id == id).ok_or("No such group.")?;
            let mut changes = Vec::new();
            if let Some(name) = name {
                if name.is_empty() {
                    return Err("Give the group a name.".into());
                }
                if data.groups.iter().any(|g| g.id != id && g.name.to_lowercase() == name.to_lowercase()) {
                    return Err(format!("There is already a group named \"{name}\"."));
                }
                if data.groups[index].name != name {
                    changes.push(format!("name: {} -> {name}", data.groups[index].name));
                    data.groups[index].name = name;
                }
            }
            if let Some(color) = color {
                if data.groups[index].color != color {
                    changes.push(format!("colour: {} -> {color}", data.groups[index].color));
                    data.groups[index].color = color;
                }
            }
            Ok((data.groups[index].clone(), changes))
        })
    }

    pub fn delete_group(&self, id: &str) -> Result<Group, String> {
        self.change(|data| {
            let index = data.groups.iter().position(|g| g.id == id).ok_or("No such group.")?;
            let removed = data.groups.remove(index);
            data.grants.retain(|g| g.target != Target::Group(id.to_string()));
            Ok(removed)
        })
    }

    /// Add and/or remove phones. Phones already in (or not in) the group are skipped; the real changes come back.
    pub fn change_members(&self, group: &str, add: &[String], remove: &[String]) -> Result<MemberChange, String> {
        self.change(|data| {
            let g = data.groups.iter_mut().find(|g| g.id == group).ok_or("No such group.")?;
            let mut change = MemberChange::default();
            for phone in add {
                if !g.members.contains(phone) {
                    g.members.push(phone.clone());
                    change.added.push(phone.clone());
                }
            }
            for phone in remove {
                if let Some(i) = g.members.iter().position(|m| m == phone) {
                    g.members.remove(i);
                    change.removed.push(phone.clone());
                }
            }
            Ok(change)
        })
    }

    /// Replace the set of groups a phone is in. Returns (groups added, groups removed).
    pub fn set_phone_groups(&self, phone: &str, groups: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
        self.change(|data| {
            for id in groups {
                if !data.groups.iter().any(|g| &g.id == id) {
                    return Err("No such group.".into());
                }
            }
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            for g in data.groups.iter_mut() {
                let wants = groups.contains(&g.id);
                let has = g.members.iter().any(|m| m == phone);
                if wants && !has {
                    g.members.push(phone.to_string());
                    added.push(g.id.clone());
                } else if !wants && has {
                    g.members.retain(|m| m != phone);
                    removed.push(g.id.clone());
                }
            }
            Ok((added, removed))
        })
    }

    /// Set (`Some`) or remove (`None`) a user's level on a phone or group. Returns the previous level.
    /// A group grant of No Access is meaningless (the highest level wins), so it is stored as no grant.
    pub fn set_grant(&self, user_id: &str, target: Target, level: Option<Level>) -> Result<Option<Level>, String> {
        self.change(|data| {
            if let Target::Group(id) = &target {
                if !data.groups.iter().any(|g| &g.id == id) {
                    return Err("No such group.".into());
                }
            }
            let previous = data.grants.iter().find(|g| g.user_id == user_id && g.target == target).map(|g| g.level);
            data.grants.retain(|g| !(g.user_id == user_id && g.target == target));
            let keep = match (&target, level) {
                (Target::Group(_), Some(Level::None)) => None,
                (_, other) => other,
            };
            if let Some(level) = keep {
                data.grants.push(Grant { user_id: user_id.to_string(), target, level });
            }
            Ok(previous)
        })
    }

    /// An account was deleted: its grants go with it.
    pub fn forget_user(&self, user_id: &str) {
        let _ = self.change(|data| {
            data.grants.retain(|g| g.user_id != user_id);
            Ok(())
        });
    }

    pub fn set_phone_tags(&self, phone: &str, tags: &[String]) -> Result<(PhoneMeta, Vec<String>), String> {
        self.change(|data| {
            let clean = PhoneMeta { tags: tags.to_vec(), ..PhoneMeta::default() }.tidied().tags;
            let entry = data.phones.entry(phone.to_string()).or_default();
            let changes = if entry.tags == clean { Vec::new() } else { vec!["tags changed".to_string()] };
            entry.tags = clean;
            let meta = entry.clone();
            if meta == PhoneMeta::default() {
                data.phones.remove(phone);
            }
            Ok((meta, changes))
        })
    }

    /// A phone's own name and notes. `None` leaves a field as it is; an empty name removes the rename.
    pub fn set_phone_meta(&self, phone: &str, name: Option<&str>, notes: Option<&str>) -> Result<(PhoneMeta, Vec<String>), String> {
        self.change(|data| {
            let entry = data.phones.entry(phone.to_string()).or_default();
            let mut changes = Vec::new();
            if let Some(name) = name {
                let name = tidy(name, MAX_NAME_CHARS);
                if entry.name != name {
                    changes.push(format!("name: {} -> {}", if entry.name.is_empty() { "(own name)" } else { &entry.name }, if name.is_empty() { "(own name)" } else { &name }));
                    entry.name = name;
                }
            }
            if let Some(notes) = notes {
                let notes = tidy(notes, MAX_NOTES_CHARS);
                if entry.notes != notes {
                    changes.push("notes changed".to_string());
                    entry.notes = notes;
                }
            }
            let meta = entry.clone();
            if meta == PhoneMeta::default() {
                data.phones.remove(phone);
            }
            Ok((meta, changes))
        })
    }
}

fn write_file(path: &Path, data: &AccessData) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(data).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::principal::UserRef;

    fn user(id: &str, role: Role) -> Principal {
        Principal::User(Arc::new(UserRef { id: id.into(), username: id.into(), display_name: String::new(), role }))
    }

    fn store_with_groups() -> (AccessStore, Group, Group) {
        let store = AccessStore::memory();
        let lab = store.create_group("Lab", Some("#4aa3ff")).unwrap();
        let office = store.create_group("Office", None).unwrap();
        store.change_members(&lab.id, &["s24".into(), "s23".into()], &[]).unwrap();
        store.change_members(&office.id, &["s24".into(), "pixel".into()], &[]).unwrap();
        (store, lab, office)
    }

    #[test]
    fn levels_are_ordered_and_labelled() {
        assert!(Level::None < Level::View && Level::View < Level::Control && Level::Control < Level::Admin);
        assert_eq!(Level::View.label(), "View Only");
        assert_eq!(serde_json::to_string(&Level::Admin).unwrap(), "\"admin\"");
    }

    #[test]
    fn nothing_is_visible_until_something_grants_it() {
        let (store, _, _) = store_with_groups();
        let snap = store.snapshot();
        for phone in ["s24", "s23", "pixel", "unlisted"] {
            let e = snap.effective_user("alice", phone);
            assert_eq!((e.level, e.source), (Level::None, Source::Default), "{phone}");
        }
    }

    #[test]
    fn a_group_grants_its_members_and_the_highest_group_wins() {
        let (store, lab, office) = store_with_groups();
        store.set_grant("alice", Target::Group(lab.id.clone()), Some(Level::View)).unwrap();
        store.set_grant("alice", Target::Group(office.id.clone()), Some(Level::Control)).unwrap();
        let snap = store.snapshot();
        // s23 is only in Lab, pixel only in Office, s24 in both: the higher grant wins there.
        assert_eq!(snap.effective_user("alice", "s23").level, Level::View);
        assert_eq!(snap.effective_user("alice", "pixel").level, Level::Control);
        let both = snap.effective_user("alice", "s24");
        assert_eq!(both.level, Level::Control);
        match both.source {
            Source::Groups(groups) => assert_eq!(groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Office"]),
            other => panic!("{other:?}"),
        }
        // Equal grants from two groups are both named, alphabetically.
        store.set_grant("alice", Target::Group(lab.id.clone()), Some(Level::Control)).unwrap();
        let tie = store.snapshot().effective_user("alice", "s24");
        match tie.source {
            Source::Groups(groups) => assert_eq!(groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Lab", "Office"]),
            other => panic!("{other:?}"),
        }
        // Someone else is unaffected.
        assert_eq!(store.snapshot().effective_user("bob", "s24").level, Level::None);
    }

    #[test]
    fn an_explicit_phone_grant_beats_groups_in_both_directions() {
        let (store, lab, _) = store_with_groups();
        store.set_grant("alice", Target::Group(lab.id.clone()), Some(Level::Control)).unwrap();
        // Upgrade on one phone.
        store.set_grant("alice", Target::Phone("s23".into()), Some(Level::Admin)).unwrap();
        // Explicit No Access on another phone the group would otherwise open.
        store.set_grant("alice", Target::Phone("s24".into()), Some(Level::None)).unwrap();
        // Downgrade below the group's level.
        store.set_grant("alice", Target::Phone("pixel".into()), Some(Level::View)).unwrap();
        let snap = store.snapshot();
        let s23 = snap.effective_user("alice", "s23");
        assert_eq!((s23.level, s23.source), (Level::Admin, Source::Phone));
        let s24 = snap.effective_user("alice", "s24");
        assert_eq!((s24.level, s24.source), (Level::None, Source::Phone), "explicit No Access hides it despite the group");
        assert_eq!(snap.effective_user("alice", "pixel").level, Level::View);
        // Removing the override puts inheritance back.
        store.set_grant("alice", Target::Phone("s24".into()), None).unwrap();
        assert_eq!(store.snapshot().effective_user("alice", "s24").level, Level::Control);
    }

    #[test]
    fn global_admins_local_admin_and_server_have_everything() {
        let (store, _, _) = store_with_groups();
        let snap = store.snapshot();
        for who in [Principal::Server, Principal::LocalAdmin, user("root", Role::GlobalAdmin)] {
            let e = snap.effective(&who, "anything");
            assert_eq!((e.level, e.source), (Level::Admin, Source::Global));
            assert_eq!(snap.level(&who, "anything"), Level::Admin);
        }
        // Even an explicit No Access grant on a Global Admin is ignored: the role decides.
        store.set_grant("root", Target::Phone("s24".into()), Some(Level::None)).unwrap();
        assert_eq!(store.snapshot().level(&user("root", Role::GlobalAdmin), "s24"), Level::Admin);
        assert_eq!(store.snapshot().level(&user("root", Role::Standard), "s24"), Level::None);
    }

    #[test]
    fn the_fast_level_agrees_with_the_full_answer() {
        let (store, lab, office) = store_with_groups();
        store.set_grant("a", Target::Group(lab.id.clone()), Some(Level::View)).unwrap();
        store.set_grant("a", Target::Group(office.id), Some(Level::Admin)).unwrap();
        store.set_grant("a", Target::Phone("s23".into()), Some(Level::None)).unwrap();
        let snap = store.snapshot();
        for phone in ["s24", "s23", "pixel", "x"] {
            assert_eq!(snap.level_user("a", phone), snap.effective_user("a", phone).level, "{phone}");
        }
    }

    #[test]
    fn group_admins_manage_their_group_only() {
        let (store, lab, office) = store_with_groups();
        store.set_grant("alice", Target::Group(lab.id.clone()), Some(Level::Admin)).unwrap();
        store.set_grant("alice", Target::Group(office.id.clone()), Some(Level::Control)).unwrap();
        store.set_grant("alice", Target::Phone("pixel".into()), Some(Level::Admin)).unwrap();
        let snap = store.snapshot();
        let alice = user("alice", Role::Standard);
        assert!(snap.manages_group(&alice, &lab.id));
        assert!(!snap.manages_group(&alice, &office.id), "Control on a group is not management");
        assert!(!snap.manages_group(&user("bob", Role::Standard), &lab.id));
        assert!(snap.manages_group(&user("root", Role::GlobalAdmin), &office.id));
        assert!(snap.manages_any_group("alice") && !snap.manages_any_group("bob"));
        // A phone-level Full Admin is not a group admin.
        let only_phone = AccessStore::memory();
        let g = only_phone.create_group("G", None).unwrap();
        only_phone.set_grant("carol", Target::Phone("p".into()), Some(Level::Admin)).unwrap();
        assert!(!only_phone.snapshot().manages_group(&user("carol", Role::Standard), &g.id));
    }

    #[test]
    fn groups_are_validated_renamed_recoloured_and_deleted_with_their_grants() {
        let store = AccessStore::memory();
        assert!(store.create_group("  ", None).is_err());
        assert!(store.create_group("Bad", Some("red")).is_err());
        let a = store.create_group("Alpha", None).unwrap();
        assert!(a.color.starts_with('#') && a.color.len() == 7, "a default colour is picked");
        assert!(store.create_group("alpha", None).is_err(), "names are unique ignoring case");
        let b = store.create_group("Beta", Some("#FF9F43")).unwrap();
        assert_eq!(b.color, "#ff9f43");
        assert!(store.update_group(&b.id, Some("ALPHA"), None).is_err());
        let (renamed, changes) = store.update_group(&b.id, Some("Gamma"), Some("#112233")).unwrap();
        assert_eq!((renamed.name.as_str(), changes.len()), ("Gamma", 2));
        assert!(store.update_group(&b.id, Some("Gamma"), None).unwrap().1.is_empty(), "no change, no log line");
        store.set_grant("u", Target::Group(b.id.clone()), Some(Level::Control)).unwrap();
        store.change_members(&b.id, &["p".into()], &[]).unwrap();
        assert_eq!(store.snapshot().level_user("u", "p"), Level::Control);
        store.delete_group(&b.id).unwrap();
        assert_eq!(store.snapshot().level_user("u", "p"), Level::None);
        assert!(store.grants().is_empty(), "the group's grants are removed with it");
        assert!(store.delete_group(&b.id).is_err());
        assert!(store.set_grant("u", Target::Group("g_nope".into()), Some(Level::View)).is_err());
    }

    #[test]
    fn members_are_added_removed_and_replaced_with_exact_change_reports() {
        let store = AccessStore::memory();
        let g = store.create_group("G", None).unwrap();
        let h = store.create_group("H", None).unwrap();
        let change = store.change_members(&g.id, &["a".into(), "b".into(), "a".into()], &["zzz".into()]).unwrap();
        assert_eq!((change.added.as_slice(), change.removed.len()), (&["a".to_string(), "b".to_string()][..], 0));
        let change = store.change_members(&g.id, &["b".into()], &["a".into()]).unwrap();
        assert_eq!((change.added.len(), change.removed.as_slice()), (0, &["a".to_string()][..]));
        let (added, removed) = store.set_phone_groups("b", &[h.id.clone()]).unwrap();
        assert_eq!((added, removed), (vec![h.id.clone()], vec![g.id.clone()]));
        assert_eq!(store.snapshot().groups_of("b").iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["H"]);
        assert!(store.set_phone_groups("b", &["g_nope".into()]).is_err());
        assert_eq!(store.snapshot().groups_of("b").len(), 1, "a failed change changes nothing");
    }

    #[test]
    fn a_group_grant_of_no_access_is_stored_as_no_grant() {
        let store = AccessStore::memory();
        let g = store.create_group("G", None).unwrap();
        store.set_grant("u", Target::Group(g.id.clone()), Some(Level::View)).unwrap();
        assert_eq!(store.set_grant("u", Target::Group(g.id.clone()), Some(Level::None)).unwrap(), Some(Level::View));
        assert!(store.grants().is_empty());
        // The previous level is reported for the audit log.
        assert_eq!(store.set_grant("u", Target::Phone("p".into()), Some(Level::Control)).unwrap(), None);
        assert_eq!(store.set_grant("u", Target::Phone("p".into()), Some(Level::Admin)).unwrap(), Some(Level::Control));
    }

    #[test]
    fn phone_names_and_notes_are_kept_and_cleared() {
        let store = AccessStore::memory();
        let (meta, changes) = store.set_phone_meta("s24", Some("  Front desk "), Some("shelf 2")).unwrap();
        assert_eq!((meta.name.as_str(), meta.notes.as_str(), changes.len()), ("Front desk", "shelf 2", 2));
        assert_eq!(store.snapshot().meta("s24").unwrap().name, "Front desk");
        assert!(store.set_phone_meta("s24", Some("Front desk"), None).unwrap().1.is_empty());
        store.set_phone_meta("s24", Some(""), Some("")).unwrap();
        assert!(store.snapshot().meta("s24").is_none(), "an empty record is dropped");
    }

    #[test]
    fn everything_survives_a_restart_and_a_user_can_be_forgotten() {
        let dir = std::env::temp_dir().join(format!("adboard-access-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("auth.access.json");
        let store = AccessStore::open(path.clone());
        let g = store.create_group("Lab", Some("#4aa3ff")).unwrap();
        store.change_members(&g.id, &["s24".into()], &[]).unwrap();
        store.set_grant("alice", Target::Group(g.id.clone()), Some(Level::Control)).unwrap();
        store.set_grant("alice", Target::Phone("s23".into()), Some(Level::Admin)).unwrap();
        store.set_phone_meta("s24", Some("Desk"), None).unwrap();
        let again = AccessStore::open(path.clone());
        let snap = again.snapshot();
        assert_eq!(snap.level_user("alice", "s24"), Level::Control);
        assert_eq!(snap.level_user("alice", "s23"), Level::Admin);
        assert_eq!(snap.meta("s24").unwrap().name, "Desk");
        assert_eq!(again.groups()[0].color, "#4aa3ff");
        again.forget_user("alice");
        assert_eq!(again.snapshot().level_user("alice", "s24"), Level::None);
        assert_eq!(AccessStore::open(path.clone()).grants().len(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&path, "{ broken").unwrap();
        assert!(AccessStore::open(path).groups().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_save_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("adboard-access-ro-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        // The target path is a directory, so the final rename fails.
        let path = dir.join("blocked.json");
        std::fs::create_dir_all(&path).unwrap();
        let store = AccessStore::open(path);
        assert!(store.create_group("Nope", None).is_err());
        assert!(store.groups().is_empty() && store.snapshot().group("x").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lookups_are_fast_enough_for_every_stream_and_control_request() {
        // 200 groups, 300 phones, 500 users' grants: a single level lookup must stay in the microsecond range.
        let store = AccessStore::memory();
        let mut ids = Vec::new();
        for n in 0..200 {
            let g = store.create_group(&format!("group {n}"), None).unwrap();
            let members: Vec<String> = (0..30).map(|m| format!("phone-{}", (n * 7 + m) % 300)).collect();
            store.change_members(&g.id, &members, &[]).unwrap();
            ids.push(g.id);
        }
        for u in 0..500 {
            store.set_grant(&format!("u{u}"), Target::Group(ids[u % 200].clone()), Some(Level::Control)).unwrap();
        }
        let snap = store.snapshot();
        let start = std::time::Instant::now();
        let mut hits = 0u64;
        for i in 0..200_000u64 {
            if snap.level_user(&format!("u{}", i % 500), &format!("phone-{}", i % 300)) > Level::None {
                hits += 1;
            }
        }
        let per_lookup_ns = start.elapsed().as_nanos() as u64 / 200_000;
        assert!(hits > 0);
        assert!(per_lookup_ns < 20_000, "a level lookup took {per_lookup_ns} ns");
    }
}
