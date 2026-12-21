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

#[derive(serde::Serialize, serde::Deserialize)]
struct PasskeyFile {
    /// Stable WebAuthn user handle for the account.
    user_id: Uuid,
    #[serde(default)]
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
    Register { state: PasskeyRegistration, owner: String },
    Login { state: PasskeyAuthentication },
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
    pub fn with(file: Option<PathBuf>) -> Self {
        let data = file
            .as_deref()
            .and_then(read_file)
            .unwrap_or_else(|| PasskeyFile { user_id: Uuid::new_v4(), passkeys: Vec::new() });
        Self { file, data: Mutex::new(data), pending: Mutex::new(HashMap::new()) }
    }

    pub fn list(&self) -> Vec<PasskeyView> {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).passkeys.iter().map(PasskeyView::from).collect()
    }

    pub fn count(&self) -> usize {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).passkeys.len()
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

    fn take_pending(&self, id: &str) -> Option<Ceremony> {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let entry = pending.remove(id)?;
        (entry.expires > Instant::now()).then_some(entry.ceremony)
    }

    /// `owner` is the hash of the session asking, so only that session can finish the ceremony.
    pub fn start_registration(
        &self,
        webauthn: &Webauthn,
        username: &str,
        owner: &str,
    ) -> Result<(String, CreationChallengeResponse), String> {
        let (user_id, exclude) = {
            let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            if data.passkeys.len() >= MAX_PASSKEYS {
                return Err(format!("At most {MAX_PASSKEYS} passkeys can be registered."));
            }
            let exclude: Vec<CredentialID> = data.passkeys.iter().map(|p| p.passkey.cred_id().clone()).collect();
            (data.user_id, exclude)
        };
        let (options, state) = webauthn
            .start_passkey_registration(user_id, username, username, (!exclude.is_empty()).then_some(exclude))
            .map_err(|e| format!("Could not start the passkey registration: {e}"))?;
        let id = self.put_pending(Ceremony::Register { state, owner: owner.to_string() });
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
        let Some(Ceremony::Register { state, owner: expected }) = self.take_pending(challenge_id) else {
            return Err("This registration expired. Start again.".into());
        };
        if expected != owner {
            return Err("This registration belongs to another session.".into());
        }
        let passkey = webauthn
            .finish_passkey_registration(credential, &state)
            .map_err(|e| format!("The passkey was not accepted: {e}"))?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        if data.passkeys.iter().any(|p| p.passkey.cred_id() == passkey.cred_id()) {
            return Err("This passkey is already registered.".into());
        }
        let stored = StoredPasskey { id: random_id()[..16].to_string(), name, created: now_text(), last_used: None, passkey };
        let view = PasskeyView::from(&stored);
        data.passkeys.push(stored);
        self.save(&data)?;
        Ok(view)
    }

    pub fn start_login(&self, webauthn: &Webauthn) -> Result<(String, RequestChallengeResponse), String> {
        let keys: Vec<Passkey> = {
            let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
            data.passkeys.iter().map(|p| p.passkey.clone()).collect()
        };
        if keys.is_empty() {
            return Err("No passkey is registered for this account.".into());
        }
        let (options, state) = webauthn
            .start_passkey_authentication(&keys)
            .map_err(|e| format!("Could not start the passkey sign-in: {e}"))?;
        let id = self.put_pending(Ceremony::Login { state });
        Ok((id, options))
    }

    /// On success the passkey's counter and last-used time are saved.
    pub fn finish_login(&self, webauthn: &Webauthn, challenge_id: &str, credential: &PublicKeyCredential) -> Result<String, String> {
        let Some(Ceremony::Login { state }) = self.take_pending(challenge_id) else {
            return Err("This sign-in expired. Start again.".into());
        };
        let result = webauthn
            .finish_passkey_authentication(credential, &state)
            .map_err(|e| format!("The passkey was not accepted: {e}"))?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stored) = data.passkeys.iter_mut().find(|p| p.passkey.cred_id() == result.cred_id()) else {
            return Err("This passkey is not registered any more.".into());
        };
        stored.passkey.update_credential(&result);
        stored.last_used = Some(now_text());
        let name = stored.name.clone();
        if let Err(error) = self.save(&data) {
            tracing::warn!(%error, "passkey counter not saved");
        }
        Ok(name)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<PasskeyView, String> {
        let name = clean_name(name)?;
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stored) = data.passkeys.iter_mut().find(|p| p.id == id) else {
            return Err("No such passkey.".into());
        };
        stored.name = name;
        let view = PasskeyView::from(&*stored);
        self.save(&data)?;
        Ok(view)
    }

    /// The removed passkey's name, for the log.
    pub fn remove(&self, id: &str) -> Result<String, String> {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(index) = data.passkeys.iter().position(|p| p.id == id) else {
            return Err("No such passkey.".into());
        };
        let removed = data.passkeys.remove(index);
        self.save(&data)?;
        Ok(removed.name)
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
