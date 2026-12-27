//! Accounts: who can sign in and with which server-wide role (docs/auth.md, "Users").
//!
//! Users live in `config/auth.users.json` (next to the legacy `auth.json`, which is only read once to migrate the single
//! account of an older install into a Global Admin and is never modified). The store keeps everything in memory behind a
//! lock and rewrites the file after each change. Rules that must hold whatever the caller does (a unique user name, the
//! last active Global Admin cannot be removed, disabled or demoted) are enforced here, not in the routes.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use ring::rand::SecureRandom;
use sha2::{Digest, Sha256};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub const MIN_PASSWORD_LEN: usize = 8;
const MAX_NAME_CHARS: usize = 64;
/// Argon2id, OWASP's minimum profile (19 MiB, 2 passes, 1 lane).
const ARGON2_MEMORY_KIB: u32 = 19 * 1024;
const ARGON2_PASSES: u32 = 2;
const ARGON2_LANES: u32 = 1;
/// A one-time setup link works for this long.
pub const SETUP_LINK_HOURS: i64 = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    GlobalAdmin,
    #[default]
    Standard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Active,
    Disabled,
}

/// A password as stored: an Argon2id PHC string, or (files from older versions) salted PBKDF2. Both empty means the
/// account has no password yet and is waiting for its one-time setup link.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PasswordRecord {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phc: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub salt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hash: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub iterations: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

pub(crate) fn argon2() -> Argon2<'static> {
    let params = Params::new(ARGON2_MEMORY_KIB, ARGON2_PASSES, ARGON2_LANES, None).expect("valid Argon2 parameters");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

pub(crate) fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    ring::rand::SystemRandom::new().fill(&mut buf).expect("system randomness");
    to_hex(&buf)
}

pub(crate) fn sha256_hex(text: &str) -> String {
    to_hex(&Sha256::digest(text.as_bytes()))
}

impl PasswordRecord {
    pub fn new(password: &str) -> Self {
        let mut salt = [0u8; 16];
        ring::rand::SystemRandom::new().fill(&mut salt).expect("system randomness");
        let salt = SaltString::encode_b64(&salt).expect("16 bytes is a valid salt");
        let phc = argon2().hash_password(password.as_bytes(), &salt).expect("Argon2 hashing").to_string();
        Self { phc, ..Self::default() }
    }

    pub fn has_password(&self) -> bool {
        !self.phc.is_empty() || (!self.hash.is_empty() && self.iterations > 0)
    }

    pub fn is_legacy(&self) -> bool {
        self.phc.is_empty() && self.has_password()
    }

    pub fn verify(&self, password: &str) -> bool {
        if !self.phc.is_empty() {
            return PasswordHash::new(&self.phc)
                .map(|parsed| argon2().verify_password(password.as_bytes(), &parsed).is_ok())
                .unwrap_or(false);
        }
        let (Some(salt), Some(hash), Some(iterations)) = (from_hex(&self.salt), from_hex(&self.hash), NonZeroU32::new(self.iterations)) else {
            return false;
        };
        ring::pbkdf2::verify(ring::pbkdf2::PBKDF2_HMAC_SHA256, iterations, &salt, password.as_bytes(), &hash).is_ok()
    }
}

/// Burn the same time as a real check when the user name is unknown, so timing does not reveal which names exist.
pub(crate) fn dummy_verify(password: &str) {
    static DUMMY: std::sync::OnceLock<PasswordRecord> = std::sync::OnceLock::new();
    let record = DUMMY.get_or_init(|| PasswordRecord::new("adboard-dummy-password"));
    let _ = record.verify(password);
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LastLogin {
    pub ts: String,
    pub ip: String,
}

/// A one-time link that lets a new user choose their own password. Only a hash is stored.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SetupToken {
    pub hash: String,
    /// ISO 8601 UTC.
    pub expires: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub notes: String,
    pub role: Role,
    pub status: Status,
    #[serde(default)]
    pub must_change_password: bool,
    #[serde(flatten)]
    pub password: PasswordRecord,
    pub created: String,
    #[serde(default)]
    pub last_login: Option<LastLogin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupToken>,
    /// Two-step sign-in is on. Kept here as well as in `auth.totp.json`, so losing that file never turns it off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub two_step: bool,
}

impl User {
    /// Changes with the password and says nothing about it. A saved session or a waiting sign-in is good only while it fits.
    pub fn password_stamp(&self) -> String {
        sha256_hex(&format!("adboard-stamp:{}:{}:{}:{}", self.id, self.password.phc, self.password.salt, self.password.hash))[..32].to_string()
    }

    pub fn is_active(&self) -> bool {
        self.status == Status::Active
    }

    pub fn is_global_admin(&self) -> bool {
        self.role == Role::GlobalAdmin
    }

    /// The name people see: the display name, or the user name.
    pub fn label(&self) -> &str {
        if self.display_name.trim().is_empty() { &self.username } else { &self.display_name }
    }
}

fn now_text() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn clean_line(value: &str, max: usize) -> String {
    value.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(max).collect()
}

pub fn valid_username(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_CHARS || trimmed.chars().any(char::is_control) {
        return Err("Username must be 1–64 characters.".into());
    }
    Ok(trimmed.to_string())
}

pub fn valid_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(format!("Password must be at least {MIN_PASSWORD_LEN} characters."));
    }
    Ok(())
}

/// What an admin enters when creating an account.
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub notes: String,
    pub role: Role,
    pub status: Status,
    /// `None`: the account gets a one-time setup link instead.
    pub password: Option<String>,
    pub must_change_password: bool,
}

/// Fields an admin may change on an existing account. `None` leaves a field alone.
#[derive(Default)]
pub struct UserPatch {
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub notes: Option<String>,
    pub role: Option<Role>,
    pub status: Option<Status>,
    pub must_change_password: Option<bool>,
}

pub struct UserStore {
    file: Option<PathBuf>,
    users: RwLock<Vec<User>>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct UserFile {
    #[serde(default)]
    users: Vec<User>,
}

/// The single account older versions kept in `auth.json`.
#[derive(serde::Deserialize)]
struct LegacyAccount {
    username: String,
    #[serde(flatten)]
    password: PasswordRecord,
}

impl UserStore {
    #[cfg(test)]
    pub fn memory() -> Self {
        Self { file: None, users: RwLock::new(Vec::new()) }
    }

    /// Load `file`. When it does not exist yet and `legacy` (the old single-account file) does, the old account becomes a
    /// Global Admin and the new file is written; the old file is left exactly as it was.
    pub fn open(file: PathBuf, legacy: Option<&Path>) -> Self {
        let store = Self { file: Some(file.clone()), users: RwLock::new(Vec::new()) };
        if let Ok(text) = std::fs::read_to_string(&file) {
            match serde_json::from_str::<UserFile>(&text) {
                Ok(parsed) => *store.users.write().unwrap_or_else(|e| e.into_inner()) = parsed.users,
                Err(error) => tracing::warn!(path = %file.display(), %error, "ignoring unreadable user file"),
            }
            return store;
        }
        if let Some(account) = legacy.and_then(read_legacy) {
            let user = User {
                id: uuid::Uuid::new_v4().to_string(),
                username: account.username,
                display_name: String::new(),
                notes: "Migrated from the single account of an earlier version.".into(),
                role: Role::GlobalAdmin,
                status: Status::Active,
                must_change_password: false,
                password: account.password,
                created: now_text(),
                last_login: None,
                setup: None,
                two_step: false,
            };
            tracing::info!(username = %user.username, "migrated the existing account to a Global Admin");
            store.users.write().unwrap_or_else(|e| e.into_inner()).push(user);
            if let Err(error) = store.save() {
                tracing::warn!(%error, "could not write the user file; the migrated account lasts until restart");
            }
        }
        store
    }

    #[cfg(test)]
    pub fn path(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.file else { return Ok(()) };
        let users = self.users.read().unwrap_or_else(|e| e.into_inner()).clone();
        write_file(path, &UserFile { users })
    }

    fn persist(&self) -> Result<(), String> {
        self.save().map_err(|e| format!("Could not save the users: {e}"))
    }

    pub fn is_empty(&self) -> bool {
        self.users.read().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    pub fn list(&self) -> Vec<User> {
        let mut users = self.users.read().unwrap_or_else(|e| e.into_inner()).clone();
        users.sort_by_key(|u| u.username.to_lowercase());
        users
    }

    pub fn get(&self, id: &str) -> Option<User> {
        self.users.read().unwrap_or_else(|e| e.into_inner()).iter().find(|u| u.id == id).cloned()
    }

    pub fn find(&self, username: &str) -> Option<User> {
        let wanted = username.trim().to_lowercase();
        self.users.read().unwrap_or_else(|e| e.into_inner()).iter().find(|u| u.username.to_lowercase() == wanted).cloned()
    }

    /// The oldest active Global Admin (what the single-account API calls "the account").
    pub fn primary_admin(&self) -> Option<User> {
        self.users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|u| u.is_global_admin() && u.is_active())
            .min_by(|a, b| a.created.cmp(&b.created))
            .cloned()
    }

    #[cfg(test)]
    pub fn active_admin_count(&self) -> usize {
        self.users.read().unwrap_or_else(|e| e.into_inner()).iter().filter(|u| u.is_global_admin() && u.is_active()).count()
    }

    fn unique(users: &[User], name: &str, except: Option<&str>) -> Result<(), String> {
        let lowered = name.to_lowercase();
        if users.iter().any(|u| u.username.to_lowercase() == lowered && Some(u.id.as_str()) != except) {
            return Err(format!("There is already a user named \"{name}\"."));
        }
        Ok(())
    }

    /// Creates the account. With no password the account gets a one-time setup token; the plain token is returned once.
    pub fn create(&self, new: NewUser) -> Result<(User, Option<String>), String> {
        let username = valid_username(&new.username)?;
        let mut password = PasswordRecord::default();
        let mut setup = None;
        let mut token = None;
        match &new.password {
            Some(pw) => {
                valid_password(pw)?;
                password = PasswordRecord::new(pw);
            }
            None => {
                let plain = random_hex(24);
                setup = Some(SetupToken {
                    hash: sha256_hex(&plain),
                    expires: (chrono::Utc::now() + chrono::Duration::hours(SETUP_LINK_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                });
                token = Some(plain);
            }
        }
        let user = User {
            id: uuid::Uuid::new_v4().to_string(),
            username: username.clone(),
            display_name: clean_line(&new.display_name, MAX_NAME_CHARS),
            notes: clean_line(&new.notes, 500),
            role: new.role,
            status: new.status,
            must_change_password: new.must_change_password && new.password.is_some(),
            password,
            created: now_text(),
            last_login: None,
            setup,
            two_step: false,
        };
        {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            Self::unique(&users, &username, None)?;
            // Creating the first account turns sign-in on for everyone: it must be able to sign in and to manage the rest.
            if users.is_empty() && !(user.is_global_admin() && user.is_active()) {
                return Err("The first account must be an active Global Admin.".into());
            }
            users.push(user.clone());
        }
        self.persist()?;
        Ok((user, token))
    }

    /// Would removing, disabling or demoting this user leave no active Global Admin?
    fn last_admin(users: &[User], id: &str) -> bool {
        users.iter().filter(|u| u.is_global_admin() && u.is_active() && u.id != id).count() == 0
    }

    pub fn update(&self, id: &str, patch: UserPatch) -> Result<User, String> {
        let updated = {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let index = users.iter().position(|u| u.id == id).ok_or("No such user.")?;
            let current = users[index].clone();
            let demoting = patch.role == Some(Role::Standard) && current.is_global_admin();
            let disabling = patch.status == Some(Status::Disabled) && current.is_active();
            if (demoting || disabling) && current.is_global_admin() && current.is_active() && Self::last_admin(&users, id) {
                return Err("This is the last active Global Admin. Make another Global Admin first.".into());
            }
            let mut next = current;
            if let Some(name) = patch.username {
                let name = valid_username(&name)?;
                Self::unique(&users, &name, Some(id))?;
                next.username = name;
            }
            if let Some(v) = patch.display_name {
                next.display_name = clean_line(&v, MAX_NAME_CHARS);
            }
            if let Some(v) = patch.notes {
                next.notes = clean_line(&v, 500);
            }
            if let Some(v) = patch.role {
                next.role = v;
            }
            if let Some(v) = patch.status {
                next.status = v;
            }
            if let Some(v) = patch.must_change_password {
                next.must_change_password = v;
            }
            users[index] = next.clone();
            next
        };
        self.persist()?;
        Ok(updated)
    }

    pub fn delete(&self, id: &str) -> Result<User, String> {
        let removed = {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let index = users.iter().position(|u| u.id == id).ok_or("No such user.")?;
            if users[index].is_global_admin() && users[index].is_active() && Self::last_admin(&users, id) {
                return Err("This is the last active Global Admin and cannot be deleted.".into());
            }
            users.remove(index)
        };
        self.persist()?;
        Ok(removed)
    }

    /// Replace the password. `must_change` makes the person choose their own at the next sign-in.
    pub fn set_password(&self, id: &str, password: &str, must_change: bool) -> Result<User, String> {
        valid_password(password)?;
        let record = PasswordRecord::new(password);
        let updated = {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let user = users.iter_mut().find(|u| u.id == id).ok_or("No such user.")?;
            user.password = record;
            user.must_change_password = must_change;
            user.setup = None;
            user.clone()
        };
        self.persist()?;
        Ok(updated)
    }

    pub fn set_two_step(&self, id: &str, on: bool) -> Result<User, String> {
        let updated = {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let user = users.iter_mut().find(|u| u.id == id).ok_or("No such user.")?;
            user.two_step = on;
            user.clone()
        };
        self.persist()?;
        Ok(updated)
    }

    /// A good sign-in with an old PBKDF2 hash: store it again as Argon2id (no other change).
    pub fn upgrade_hash(&self, id: &str, password: &str) {
        let record = PasswordRecord::new(password);
        {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let Some(user) = users.iter_mut().find(|u| u.id == id && u.password.is_legacy()) else { return };
            user.password = record;
        }
        if let Err(error) = self.persist() {
            tracing::warn!(%error, "could not store the upgraded password hash; it stays as it was");
        } else {
            tracing::info!("password hash upgraded to Argon2id");
        }
    }

    pub fn record_login(&self, id: &str, ip: &str) {
        {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let Some(user) = users.iter_mut().find(|u| u.id == id) else { return };
            user.last_login = Some(LastLogin { ts: now_text(), ip: clean_line(ip, 64) });
        }
        if let Err(error) = self.persist() {
            tracing::warn!(%error, "could not save the last-login time");
        }
    }

    /// A new one-time setup token for a user (replaces any earlier one). Returned in plain once.
    pub fn issue_setup_token(&self, id: &str) -> Result<String, String> {
        let plain = random_hex(24);
        {
            let mut users = self.users.write().unwrap_or_else(|e| e.into_inner());
            let user = users.iter_mut().find(|u| u.id == id).ok_or("No such user.")?;
            user.setup = Some(SetupToken {
                hash: sha256_hex(&plain),
                expires: (chrono::Utc::now() + chrono::Duration::hours(SETUP_LINK_HOURS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            });
        }
        self.persist()?;
        Ok(plain)
    }

    /// The user a still-valid setup token belongs to.
    pub fn find_by_setup_token(&self, plain: &str) -> Option<User> {
        let hash = sha256_hex(plain);
        let now = chrono::Utc::now();
        self.users
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|u| {
                u.is_active()
                    && u.setup.as_ref().is_some_and(|s| {
                        s.hash == hash && chrono::DateTime::parse_from_rfc3339(&s.expires).is_ok_and(|t| t.with_timezone(&chrono::Utc) > now)
                    })
            })
            .cloned()
    }

    /// Test and first-run helper: make sure a Global Admin with this name and password exists and is usable.
    pub fn ensure_admin(&self, username: &str, password: &str) -> Result<User, String> {
        let username = valid_username(username)?;
        valid_password(password)?;
        if let Some(existing) = self.find(&username) {
            let user = self.set_password(&existing.id, password, false)?;
            return self.update(&user.id, UserPatch { role: Some(Role::GlobalAdmin), status: Some(Status::Active), ..UserPatch::default() });
        }
        self.create(NewUser {
            username,
            display_name: String::new(),
            notes: String::new(),
            role: Role::GlobalAdmin,
            status: Status::Active,
            password: Some(password.to_string()),
            must_change_password: false,
        })
        .map(|(user, _)| user)
    }
}

/// A readable single-account file of an older version (used by the startup migration to verify its copy).
pub(crate) fn legacy_file_ok(path: &Path) -> bool {
    read_legacy(path).is_some()
}

fn read_legacy(path: &Path) -> Option<LegacyAccount> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<LegacyAccount>(&text) {
        Ok(account) if account.password.has_password() => Some(account),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "ignoring unreadable ADBoard account file");
            None
        }
    }
}

fn write_file(path: &Path, data: &UserFile) -> std::io::Result<()> {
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

    fn new_user(name: &str, role: Role) -> NewUser {
        NewUser {
            username: name.into(),
            display_name: String::new(),
            notes: String::new(),
            role,
            status: Status::Active,
            password: Some("correct horse".into()),
            must_change_password: false,
        }
    }

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("adboard-users-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn usernames_are_unique_ignoring_case_and_tidy() {
        let store = UserStore::memory();
        store.create(new_user("boss", Role::GlobalAdmin)).unwrap(); // sign-in needs an admin before anyone else
        let (alice, _) = store.create(new_user("  Alice ", Role::Standard)).unwrap();
        assert_eq!(alice.username, "Alice");
        assert!(store.create(new_user("alice", Role::Standard)).is_err());
        assert!(store.create(new_user("", Role::Standard)).is_err());
        assert!(store.create(new_user("bad\nname", Role::Standard)).is_err());
        assert_eq!(store.find("ALICE").unwrap().id, alice.id);
        let (bob, _) = store.create(new_user("bob", Role::Standard)).unwrap();
        assert!(store.update(&bob.id, UserPatch { username: Some("alice".into()), ..UserPatch::default() }).is_err());
        assert!(store.update(&bob.id, UserPatch { username: Some("Robert".into()), ..UserPatch::default() }).is_ok());
    }

    #[test]
    fn passwords_are_checked_for_length_and_stored_as_argon2id() {
        let store = UserStore::memory();
        store.create(new_user("boss", Role::GlobalAdmin)).unwrap(); // sign-in needs an admin before anyone else
        let mut short = new_user("short", Role::Standard);
        short.password = Some("abc".into());
        assert!(store.create(short).is_err());
        let (user, token) = store.create(new_user("alice", Role::Standard)).unwrap();
        assert!(token.is_none());
        assert!(user.password.phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(user.password.verify("correct horse") && !user.password.verify("wrong"));
    }

    #[test]
    fn the_last_active_global_admin_cannot_be_removed_disabled_or_demoted() {
        let store = UserStore::memory();
        let (admin, _) = store.create(new_user("root", Role::GlobalAdmin)).unwrap();
        let (other, _) = store.create(new_user("other", Role::GlobalAdmin)).unwrap();
        let (std_user, _) = store.create(new_user("plain", Role::Standard)).unwrap();
        // Two admins: one may go.
        assert!(store.update(&other.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).is_ok());
        // Now `root` is the only active one.
        for patch in [
            UserPatch { status: Some(Status::Disabled), ..UserPatch::default() },
            UserPatch { role: Some(Role::Standard), ..UserPatch::default() },
        ] {
            let error = store.update(&admin.id, patch).unwrap_err();
            assert!(error.contains("last active Global Admin"), "{error}");
        }
        assert!(store.delete(&admin.id).unwrap_err().contains("last active Global Admin"));
        // A disabled admin does not count, and a standard user can always be changed.
        assert!(store.delete(&other.id).is_ok());
        assert!(store.update(&std_user.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).is_ok());
        assert!(store.delete(&std_user.id).is_ok());
        // Promote someone, then the first admin may step down.
        let (next, _) = store.create(new_user("next", Role::Standard)).unwrap();
        store.update(&next.id, UserPatch { role: Some(Role::GlobalAdmin), ..UserPatch::default() }).unwrap();
        assert!(store.update(&admin.id, UserPatch { role: Some(Role::Standard), ..UserPatch::default() }).is_ok());
        assert_eq!(store.active_admin_count(), 1);
    }

    #[test]
    fn a_setup_link_is_single_use_and_stored_hashed() {
        let store = UserStore::memory();
        store.create(new_user("boss", Role::GlobalAdmin)).unwrap(); // sign-in needs an admin before anyone else
        let mut invited = new_user("invited", Role::Standard);
        invited.password = None;
        let (user, token) = store.create(invited).unwrap();
        let token = token.expect("a setup token");
        assert!(!user.password.has_password());
        assert!(!user.setup.as_ref().unwrap().hash.contains(&token), "only a hash is kept");
        assert_eq!(store.find_by_setup_token(&token).unwrap().id, user.id);
        assert!(store.find_by_setup_token("nope").is_none());
        // Choosing a password uses the link up.
        store.set_password(&user.id, "my own password", false).unwrap();
        assert!(store.find_by_setup_token(&token).is_none());
        // A new link replaces an older one.
        let first = store.issue_setup_token(&user.id).unwrap();
        let second = store.issue_setup_token(&user.id).unwrap();
        assert!(store.find_by_setup_token(&first).is_none() && store.find_by_setup_token(&second).is_some());
        // A disabled account's link does not work.
        store.update(&user.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        assert!(store.find_by_setup_token(&second).is_none());
    }

    #[test]
    fn the_old_single_account_becomes_a_global_admin_and_the_old_file_is_untouched() {
        let dir = temp_dir();
        let legacy = dir.join("auth.json");
        let salt = [7u8; 16];
        let mut hash = [0u8; 32];
        ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(210_000).unwrap(), &salt, b"old-password", &mut hash);
        let text = format!(r#"{{"username":"ops","salt":"{}","hash":"{}","iterations":210000}}"#, to_hex(&salt), to_hex(&hash));
        std::fs::write(&legacy, &text).unwrap();

        let users = dir.join("auth.users.json");
        let store = UserStore::open(users.clone(), Some(&legacy));
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].username.as_str(), list[0].role, list[0].status), ("ops", Role::GlobalAdmin, Status::Active));
        assert!(list[0].password.is_legacy() && list[0].password.verify("old-password"));
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), text, "the old file is not modified");
        assert!(users.exists());

        // A later start reads the new file and ignores the old one.
        std::fs::write(&legacy, "{}").unwrap();
        let again = UserStore::open(users.clone(), Some(&legacy));
        assert_eq!(again.list().len(), 1);
        assert_eq!(again.list()[0].id, list[0].id);
        // The hash is upgraded on the next good sign-in.
        again.upgrade_hash(&list[0].id, "old-password");
        assert!(!again.get(&list[0].id).unwrap().password.is_legacy());
        assert!(UserStore::open(users, None).find("ops").unwrap().password.verify("old-password"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn last_login_and_edits_survive_a_restart() {
        let dir = temp_dir();
        let path = dir.join("auth.users.json");
        let store = UserStore::open(path.clone(), None);
        store.create(new_user("boss", Role::GlobalAdmin)).unwrap(); // sign-in needs an admin before anyone else
        let (alice, _) = store.create(new_user("alice", Role::Standard)).unwrap();
        store.record_login(&alice.id, "203.0.113.9");
        store
            .update(&alice.id, UserPatch { display_name: Some("Alice A.".into()), notes: Some("night shift".into()), must_change_password: Some(true), ..UserPatch::default() })
            .unwrap();
        let reopened = UserStore::open(path.clone(), None).get(&alice.id).unwrap();
        assert_eq!(reopened.last_login.as_ref().unwrap().ip, "203.0.113.9");
        assert_eq!((reopened.label(), reopened.notes.as_str(), reopened.must_change_password), ("Alice A.", "night shift", true));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("correct horse"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ensure_admin_recovers_a_locked_out_install() {
        let store = UserStore::memory();
        let (root, _) = store.create(new_user("root", Role::GlobalAdmin)).unwrap();
        store.create(new_user("second", Role::GlobalAdmin)).unwrap();
        store.update(&root.id, UserPatch { role: Some(Role::Standard), status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        let healed = store.ensure_admin("root", "a brand new password").unwrap();
        assert_eq!((healed.role, healed.status), (Role::GlobalAdmin, Status::Active));
        assert!(healed.password.verify("a brand new password"));
        let created = store.ensure_admin("fresh", "another password").unwrap();
        assert!(created.is_global_admin());
    }
}
