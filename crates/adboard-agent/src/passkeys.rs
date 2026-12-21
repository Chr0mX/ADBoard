//! Passkeys (WebAuthn) for the ADBoard account.
//!
//! The protocol work (challenge, origin and RP ID checks, signature and counter verification) is
//! done by `webauthn-rs`; this file stores the registered passkeys (`config/passkeys.json`, 0600)
//! and keeps the in-flight ceremonies in memory (five minutes, single use). Ceremonies are tied
//! to the address the browser used, which the caller resolves (see `proxy.rs`) into the RP ID and
//! the expected origin, so the same install works on a LAN address and behind an HTTPS domain.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use webauthn_rs::prelude::*;

const PENDING_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_PENDING: usize = 64;
pub const MAX_PASSKEYS: usize = 20;
pub const MAX_NAME_CHARS: usize = 64;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct StoredPasskey {
    id: String,
    name: String,
    created: String,
    #[serde(default)]
    last_used: Option<String>,
    passkey: Passkey,
}

/// One account's passkeys, with the WebAuthn user handle they were made under.
#[derive(serde::Serialize, serde::Deserialize)]
struct UserPasskeys {
    handle: Uuid,
    #[serde(default)]
    passkeys: Vec<StoredPasskey>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct PasskeyFile {
    /// Keyed by the account's id.
    #[serde(default)]
    users: HashMap<String, UserPasskeys>,
    /// Files from before there were several accounts held one list; it is moved to the first Global Admin when read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_id: Option<Uuid>,
    #[serde(default, skip_serializing)]
    passkeys: Vec<StoredPasskey>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyView {
    pub id: String,
    pub name: String,
    pub created: String,
    pub last_used: Option<String>,
}

impl From<&StoredPasskey> for PasskeyView {
    fn from(p: &StoredPasskey) -> Self {
        Self { id: p.id.clone(), name: p.name.clone(), created: p.created.clone(), last_used: p.last_used.clone() }
    }
}

enum Ceremony {
    Register { state: PasskeyRegistration, owner: String, user_id: String },
    Login { state: PasskeyAuthentication, user_id: String },
}

struct Pending {
    expires: Instant,
    ceremony: Ceremony,
}

pub struct PasskeyStore {
    file: Option<PathBuf>,
    data: Mutex<PasskeyFile>,
    pending: Mutex<HashMap<String, Pending>>,
}

fn now_text() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn clean_name(name: &str) -> Result<String, String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(MAX_NAME_CHARS).collect();
    if name.is_empty() {
        Err("Give the passkey a name.".into())
    } else {
        Ok(name)
    }
}

fn random_id() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

impl PasskeyStore {
    /// `owner` is the account that inherits a pre-multi-user file's passkeys (the first Global Admin).
    pub fn with(file: Option<PathBuf>, owner: Option<&str>) -> Self {
        let mut data = file.as_deref().and_then(read_file).unwrap_or_default();
        let mut migrated = false;
        if let Some(owner) = owner {
            if data.users.is_empty() && (!data.passkeys.is_empty() || data.user_id.is_some()) {
                let handle = data.user_id.take().unwrap_or_else(Uuid::new_v4);
                let passkeys = std::mem::take(&mut data.passkeys);
                data.users.insert(owner.to_string(), UserPasskeys { handle, passkeys });
                migrated = true;
            }
        }
        let store = Self { file, data: Mutex::new(data), pending: Mutex::new(HashMap::new()) };
        if migrated {
            let data = store.data.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(error) = store.save(&data) {
                tracing::warn!(%error, "could not store the migrated passkeys");
            }
        }
        store
    }

    pub fn list(&self, user_id: &str) -> Vec<PasskeyView> {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        data.users.get(user_id).map(|u| u.passkeys.iter().map(PasskeyView::from).collect()).unwrap_or_default()
    }

    pub fn count(&self, user_id: &str) -> usize {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).users.get(user_id).map_or(0, |u| u.passkeys.len())
    }

    /// Passkeys registered across every account.
    pub fn total(&self) -> usize {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).users.values().map(|u| u.passkeys.len()).sum()
    }

    /// Accounts that have at least one passkey.
    pub fn users_with_passkeys(&self) -> Vec<String> {
        self.data
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .users
            .iter()
            .filter(|(_, u)| !u.passkeys.is_empty())
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn save(&self, data: &PasskeyFile) -> Result<(), String> {
        let Some(path) = &self.file else { return Ok(()) };
        write_file(path, data).map_err(|e| format!("Could not save passkeys to {}: {e}", path.display()))
    }

    fn put_pending(&self, ceremony: Ceremony) -> String {
        let id = random_id();
        let now = Instant::now();
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|_, p| p.expires > now);
        if pending.len() >= MAX_PENDING {
            if let Some(oldest) = pending.iter().min_by_key(|(_, p)| p.expires).map(|(k, _)| k.clone()) {
                pending.remove(&oldest);
            }
        }
        pending.insert(id.clone(), Pending { expires: now + PENDING_TTL, ceremony });
        id
    }

    /// Whose sign-in a pending challenge is for (without using it up), so a failed attempt can be logged by name.
    pub fn pending_login_user(&self, id: &str) -> Option<String> {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        match &pending.get(id)?.ceremony {
            Ceremony::Login { user_id, .. } => Some(user_id.clone()),
            _ => None,
        }
    }

    fn take_pending(&self, id: &str) -> Option<Ceremony> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let entry = pending.remove(id)?;
        (entry.expires > Instant::now()).then_some(entry.ceremony)
    }

    /// `owner` is the hash of the session asking, so only that session can finish the ceremony.
    pub fn start_registration(
        &self,
        webauthn: &Webauthn,
        user_id: &str,
        username: &str,
        owner: &str,
    ) -> Result<(String, CreationChallengeResponse), String> {
        let (handle, exclude) = {
            let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            let entry = data.users.entry(user_id.to_string()).or_insert_with(|| UserPasskeys { handle: Uuid::new_v4(), passkeys: Vec::new() });
            if entry.passkeys.len() >= MAX_PASSKEYS {
                return Err(format!("At most {MAX_PASSKEYS} passkeys can be registered."));
            }
            let exclude: Vec<CredentialID> = entry.passkeys.iter().map(|p| p.passkey.cred_id().clone()).collect();
            (entry.handle, exclude)
        };
        let (options, state) = webauthn
            .start_passkey_registration(handle, username, username, (!exclude.is_empty()).then_some(exclude))
            .map_err(|e| format!("Could not start the passkey registration: {e}"))?;
        let id = self.put_pending(Ceremony::Register { state, owner: owner.to_string(), user_id: user_id.to_string() });
        Ok((id, options))
    }

    pub fn finish_registration(
        &self,
        webauthn: &Webauthn,
        challenge_id: &str,
        owner: &str,
        name: &str,
        credential: &RegisterPublicKeyCredential,
    ) -> Result<PasskeyView, String> {
        let name = clean_name(name)?;
        let Some(Ceremony::Register { state, owner: expected, user_id }) = self.take_pending(challenge_id) else {
            return Err("This registration expired. Start again.".into());
        };
        if expected != owner {
            return Err("This registration belongs to another session.".into());
        }
        let passkey = webauthn
            .finish_passkey_registration(credential, &state)
            .map_err(|e| format!("The passkey was not accepted: {e}"))?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        if data.users.values().any(|u| u.passkeys.iter().any(|p| p.passkey.cred_id() == passkey.cred_id())) {
            return Err("This passkey is already registered.".into());
        }
        let entry = data.users.entry(user_id).or_insert_with(|| UserPasskeys { handle: Uuid::new_v4(), passkeys: Vec::new() });
        let stored = StoredPasskey { id: random_id()[..16].to_string(), name, created: now_text(), last_used: None, passkey };
        let view = PasskeyView::from(&stored);
        entry.passkeys.push(stored);
        self.save(&data)?;
        Ok(view)
    }

    pub fn start_login(&self, webauthn: &Webauthn, user_id: &str) -> Result<(String, RequestChallengeResponse), String> {
        let keys: Vec<Passkey> = {
            let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            data.users.get(user_id).map(|u| u.passkeys.iter().map(|p| p.passkey.clone()).collect()).unwrap_or_default()
        };
        if keys.is_empty() {
            return Err("No passkey is registered for this account.".into());
        }
        let (options, state) = webauthn
            .start_passkey_authentication(&keys)
            .map_err(|e| format!("Could not start the passkey sign-in: {e}"))?;
        let id = self.put_pending(Ceremony::Login { state, user_id: user_id.to_string() });
        Ok((id, options))
    }

    /// On success the passkey's counter and last-used time are saved. Returns (account id, passkey name).
    pub fn finish_login(&self, webauthn: &Webauthn, challenge_id: &str, credential: &PublicKeyCredential) -> Result<(String, String), String> {
        let Some(Ceremony::Login { state, user_id }) = self.take_pending(challenge_id) else {
            return Err("This sign-in expired. Start again.".into());
        };
        let result = webauthn
            .finish_passkey_authentication(credential, &state)
            .map_err(|e| format!("The passkey was not accepted: {e}"))?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stored) = data.users.get_mut(&user_id).and_then(|u| u.passkeys.iter_mut().find(|p| p.passkey.cred_id() == result.cred_id())) else {
            return Err("This passkey is not registered any more.".into());
        };
        stored.passkey.update_credential(&result);
        stored.last_used = Some(now_text());
        let name = stored.name.clone();
        if let Err(error) = self.save(&data) {
            tracing::warn!(%error, "passkey counter not saved");
        }
        Ok((user_id, name))
    }

    pub fn rename(&self, user_id: &str, id: &str, name: &str) -> Result<PasskeyView, String> {
        let name = clean_name(name)?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stored) = data.users.get_mut(user_id).and_then(|u| u.passkeys.iter_mut().find(|p| p.id == id)) else {
            return Err("No such passkey.".into());
        };
        stored.name = name;
        let view = PasskeyView::from(&*stored);
        self.save(&data)?;
        Ok(view)
    }

    /// The removed passkey's name, for the log.
    pub fn remove(&self, user_id: &str, id: &str) -> Result<String, String> {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(list) = data.users.get_mut(user_id) else {
            return Err("No such passkey.".into());
        };
        let Some(index) = list.passkeys.iter().position(|p| p.id == id) else {
            return Err("No such passkey.".into());
        };
        let removed = list.passkeys.remove(index);
        self.save(&data)?;
        Ok(removed.name)
    }

    /// An account was deleted: its passkeys go with it.
    pub fn remove_user(&self, user_id: &str) {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        if data.users.remove(user_id).is_some() {
            if let Err(error) = self.save(&data) {
                tracing::warn!(%error, "could not remove a deleted account's passkeys");
            }
        }
    }
}

fn read_file(path: &Path) -> Option<PasskeyFile> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<PasskeyFile>(&text) {
        Ok(file) => Some(file),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "ignoring unreadable passkey file");
            None
        }
    }
}

fn write_file(path: &Path, data: &PasskeyFile) -> std::io::Result<()> {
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

/// A `Webauthn` for one request: the RP ID and the origin the browser used.
pub fn build(rp_id: &str, origin: &str) -> Result<Webauthn, String> {
    let url = Url::parse(origin).map_err(|_| "The public address is not a valid URL.".to_string())?;
    WebauthnBuilder::new(rp_id, &url)
        .map_err(|e| format!("Passkeys cannot be used on this address ({e}). Use https with a domain name, localhost, or set ADBOARD_PUBLIC_ORIGIN and ADBOARD_WEBAUTHN_RP_ID."))?
        .rp_name("ADBoard")
        .build()
        .map_err(|e| format!("Passkey set-up failed: {e}"))
}
