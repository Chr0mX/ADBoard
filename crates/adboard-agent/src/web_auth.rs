//! Browser sign-in: the account, its sessions, and the services the sign-in routes share.
//!
//! The API token alone only stops other websites from driving ADBoard through
//! a visitor's browser: `/api/bootstrap` hands it to any same-origin caller.
//! That is fine on a LAN, not on a public hostname. Once an account exists,
//! bootstrap requires a session cookie from `POST /api/login` (password) or
//! `POST /api/login/passkey/verify` (passkey), or a direct visit from this
//! computer when `ADBOARD_AUTH_BYPASS_LOCALHOST` allows it. Without an account,
//! bootstrap refuses requests that arrived through a proxy unless
//! `ADBOARD_ALLOW_PROXY_WITHOUT_PASSWORD=1`.
//!
//! The account lives in `config/auth.json` in the ADBoard data folder (an
//! Argon2id PHC string; hashes written by older versions, salted PBKDF2-SHA256,
//! still verify and are upgraded on the next good sign-in) unless
//! `ADBOARD_AUTH_FILE` says otherwise, so a password changed in the UI survives
//! restarts. `ADBOARD_PASSWORD` creates the first account;
//! `ADBOARD_RESET_PASSWORD=1` makes it overwrite the file (for a forgotten
//! password). Sessions are kept in memory under a SHA-256 of the cookie value.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use axum::http::{header, HeaderMap, HeaderValue};
use ring::rand::SecureRandom;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use crate::access_settings::{self, AccessSettings, EnvSettings, Resolved};
use crate::auth_log::AuthLog;
use crate::passkeys::PasskeyStore;
use crate::proxy::ProxyConfig;
use crate::rate_limit::RateLimiter;

pub const SESSION_COOKIE: &str = "adboard_session";
pub const DEFAULT_USERNAME: &str = "admin";
pub const MIN_PASSWORD_LEN: usize = 8;
const DEFAULT_SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 1024;
/// Argon2id, OWASP's minimum profile (19 MiB, 2 passes, 1 lane).
const ARGON2_MEMORY_KIB: u32 = 19 * 1024;
const ARGON2_PASSES: u32 = 2;
const ARGON2_LANES: u32 = 1;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Credentials {
    username: String,
    /// Argon2id PHC string (`$argon2id$v=19$m=19456,t=2,p=1$salt$hash`). Empty in files from older versions.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    phc: String,
    /// Legacy PBKDF2 fields (hex), only read from files written by older versions.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    salt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    hash: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    iterations: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn argon2() -> Argon2<'static> {
    let params = Params::new(ARGON2_MEMORY_KIB, ARGON2_PASSES, ARGON2_LANES, None).expect("valid Argon2 parameters");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

impl Credentials {
    fn new(username: &str, password: &str) -> Self {
        let mut salt = [0u8; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut salt)
            .expect("system randomness");
        let salt = SaltString::encode_b64(&salt).expect("16 bytes is a valid salt");
        let phc = argon2()
            .hash_password(password.as_bytes(), &salt)
            .expect("Argon2 hashing")
            .to_string();
        Self { username: username.to_string(), phc, salt: String::new(), hash: String::new(), iterations: 0 }
    }

    fn is_legacy(&self) -> bool {
        self.phc.is_empty()
    }

    /// (matches, needs a re-hash with the current parameters).
    fn verify(&self, username: &str, password: &str) -> bool {
        let password_ok = if self.is_legacy() {
            self.verify_legacy(password)
        } else {
            PasswordHash::new(&self.phc)
                .map(|parsed| argon2().verify_password(password.as_bytes(), &parsed).is_ok())
                .unwrap_or(false)
        };
        // Check both so timing does not reveal which one was wrong.
        let user_ok = constant_time_eq(self.username.as_bytes(), username.as_bytes());
        password_ok && user_ok
    }

    fn verify_legacy(&self, password: &str) -> bool {
        let (Some(salt), Some(hash), Some(iterations)) = (
            from_hex(&self.salt),
            from_hex(&self.hash),
            NonZeroU32::new(self.iterations),
        ) else {
            return false;
        };
        ring::pbkdf2::verify(ring::pbkdf2::PBKDF2_HMAC_SHA256, iterations, &salt, password.as_bytes(), &hash).is_ok()
    }
}

/// A signed-in browser, as the routes see it.
#[derive(Clone, Debug)]
pub struct SessionView {
    /// SHA-256 of the cookie value (never the value itself).
    pub key: String,
    /// Must come back in `x-adboard-csrf` on state-changing account routes.
    pub csrf: String,
    /// `password` or `passkey`.
    pub method: &'static str,
}

struct SessionRec {
    expires: Instant,
    csrf: String,
    method: &'static str,
}

pub struct WebAuth {
    credentials: RwLock<Option<Credentials>>,
    file: Option<PathBuf>,
    allow_proxy_without_password: bool,
    /// Keyed by the SHA-256 of the cookie value.
    sessions: Mutex<HashMap<String, SessionRec>>,
    session_ttl: Duration,
    /// Bounds concurrent password checks: each one costs ~19 MiB and tens of milliseconds.
    login_slots: tokio::sync::Semaphore,
    /// Swapped whole when settings are saved; read per request through `proxy()`.
    proxy: RwLock<Arc<ProxyConfig>>,
    env_settings: EnvSettings,
    saved_access: Mutex<AccessSettings>,
    access_file: Option<PathBuf>,
    pub(crate) limiter: RateLimiter,
    pub(crate) log: AuthLog,
    pub(crate) passkeys: PasskeyStore,
}

/// Password checks that may run at once. Extra sign-ins wait their turn.
const LOGIN_SLOTS: usize = 4;

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    ring::rand::SystemRandom::new().fill(&mut buf).expect("system randomness");
    to_hex(&buf)
}

fn session_key(id: &str) -> String {
    to_hex(&Sha256::digest(id.as_bytes()))
}

impl WebAuth {
    fn build(
        credentials: Option<Credentials>,
        file: Option<PathBuf>,
        allow_proxy_without_password: bool,
    ) -> Self {
        let passkey_file = file.as_ref().map(|f| f.with_extension("passkeys.json"));
        Self {
            credentials: RwLock::new(credentials),
            file,
            allow_proxy_without_password,
            sessions: Mutex::new(HashMap::new()),
            session_ttl: DEFAULT_SESSION_TTL,
            login_slots: tokio::sync::Semaphore::new(LOGIN_SLOTS),
            proxy: RwLock::new(Arc::new(ProxyConfig::default())),
            env_settings: EnvSettings::default(),
            saved_access: Mutex::new(AccessSettings::default()),
            access_file: None,
            limiter: RateLimiter::default(),
            log: AuthLog::memory(),
            passkeys: PasskeyStore::with(passkey_file),
        }
    }

    /// In-memory account (tests).
    #[cfg(test)]
    pub fn new(password: Option<String>, allow_proxy_without_password: bool) -> Self {
        let credentials = password
            .filter(|p| !p.is_empty())
            .map(|p| Credentials::new(DEFAULT_USERNAME, &p));
        Self::build(credentials, None, allow_proxy_without_password)
    }

    /// A fixed proxy configuration (tests). The web UI settings are not consulted.
    #[cfg(test)]
    pub fn with_proxy(self, proxy: ProxyConfig) -> Self {
        *self.proxy.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(proxy);
        self
    }

    /// Proxy and local-visit settings: the environment, then what the web page saved in `file`.
    pub fn with_access(mut self, env: EnvSettings, file: Option<PathBuf>) -> Self {
        let saved = file.as_deref().map(access_settings::load).unwrap_or_default();
        self.env_settings = env;
        self.access_file = file;
        *self.saved_access.lock().unwrap_or_else(|e| e.into_inner()) = saved;
        let resolved = self.resolved_access();
        *self.proxy.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(resolved.config);
        self
    }

    /// The proxy configuration in force for this request.
    pub(crate) fn proxy(&self) -> Arc<ProxyConfig> {
        Arc::clone(&self.proxy.read().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn saved_access(&self) -> AccessSettings {
        self.saved_access.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn resolved_access(&self) -> Resolved {
        access_settings::resolve(&self.env_settings, &self.saved_access())
    }

    /// Store the new settings (file first, so a failed write changes nothing) and apply them to the next request.
    pub(crate) fn save_access(&self, settings: AccessSettings) -> Result<Resolved, String> {
        if let Some(file) = &self.access_file {
            access_settings::save(file, &settings)
                .map_err(|e| format!("Could not save the settings to {}: {e}", file.display()))?;
        }
        *self.saved_access.lock().unwrap_or_else(|e| e.into_inner()) = settings;
        let resolved = self.resolved_access();
        *self.proxy.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(resolved.config.clone());
        Ok(resolved)
    }

    pub fn with_log(mut self, log: AuthLog) -> Self {
        self.log = log;
        self
    }

    #[cfg(test)]
    pub fn with_session_ttl(mut self, ttl: Duration) -> Self {
        self.session_ttl = ttl;
        self
    }

    /// Account stored in `file`; env values seed it when the file is absent.
    pub fn with_file(
        file: PathBuf,
        env_username: Option<String>,
        env_password: Option<String>,
        reset: bool,
        allow_proxy_without_password: bool,
    ) -> Self {
        let stored = read_credentials(&file);
        let env_password = env_password.filter(|p| !p.is_empty());
        let username = env_username
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_USERNAME.to_string());
        let credentials = match (stored, env_password) {
            (Some(stored), Some(password)) if reset => {
                tracing::warn!("ADBOARD_RESET_PASSWORD=1 — replacing the stored ADBoard account");
                let fresh = Credentials::new(&username, &password);
                write_or_warn(&file, &fresh);
                drop(stored);
                Some(fresh)
            }
            (Some(stored), Some(_)) => {
                tracing::info!(
                    path = %file.display(),
                    "using the stored ADBoard account; ADBOARD_PASSWORD only sets the first password (ADBOARD_RESET_PASSWORD=1 to replace it)"
                );
                Some(stored)
            }
            (Some(stored), None) => Some(stored),
            (None, Some(password)) => {
                let fresh = Credentials::new(&username, &password);
                write_or_warn(&file, &fresh);
                Some(fresh)
            }
            (None, None) => None,
        };
        Self::build(credentials, Some(file), allow_proxy_without_password)
    }

    pub fn from_env() -> Self {
        let flag = |name: &str| {
            matches!(
                crate::env::var(name).as_deref(),
                Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("YES")
            )
        };
        let allow = flag("ALLOW_PROXY_WITHOUT_PASSWORD");
        let reset = flag("RESET_PASSWORD");
        let ttl_hours = crate::env::var("SESSION_TTL_HOURS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|h| (1..=24 * 365).contains(h));
        let mut auth = Self::with_file(
            auth_file_path(),
            crate::env::var("USERNAME").ok(),
            crate::env::var("PASSWORD").ok(),
            reset,
            allow,
        )
        .with_access(EnvSettings::from_env(), Some(auth_file_path().with_extension("settings.json")))
        .with_log(AuthLog::from_env());
        let proxy = auth.proxy();
        if proxy.bypass_localhost {
            tracing::info!(
                "sign-in is skipped for direct visits from this computer (Settings, Access and proxy). Do not put a reverse proxy on this computer that forwards no X-Forwarded-For/X-Real-IP header, or turn this off"
            );
        }
        if let Some(hours) = ttl_hours {
            auth.session_ttl = Duration::from_secs(hours * 3600);
        }
        if auth.password_required() {
            tracing::info!("ADBoard account configured — the browser UI requires sign-in");
        } else if !allow {
            tracing::info!(
                "no ADBoard account yet — requests through a reverse proxy are refused; set a password from the UI on the LAN or with ADBOARD_PASSWORD"
            );
        }
        auth
    }

    pub fn session_ttl(&self) -> Duration {
        self.session_ttl
    }

    pub fn password_required(&self) -> bool {
        self.credentials.read().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn username(&self) -> Option<String> {
        self.credentials
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|c| c.username.clone())
    }

    /// `check_login` off the async workers: hashing takes tens of milliseconds
    /// and would otherwise stall HTTP, video and input traffic.
    pub async fn verify_login(self: &Arc<Self>, username: &str, password: &str) -> bool {
        let Ok(_slot) = self.login_slots.acquire().await else {
            return false;
        };
        let auth = Arc::clone(self);
        let (user, pass) = (username.to_string(), password.to_string());
        tokio::task::spawn_blocking(move || auth.check_login(&user, &pass))
            .await
            .unwrap_or(false)
    }

    pub fn check_login(&self, username: &str, password: &str) -> bool {
        let (ok, legacy) = match self.credentials.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(credentials) => (credentials.verify(username.trim(), password), credentials.is_legacy()),
            None => return false,
        };
        if ok && legacy {
            self.upgrade_hash(username.trim(), password);
        }
        ok
    }

    /// A good sign-in with an old PBKDF2 hash: store it again as Argon2id. Sessions stay.
    fn upgrade_hash(&self, username: &str, password: &str) {
        let fresh = Credentials::new(username, password);
        if let Some(file) = &self.file {
            if let Err(error) = write_credentials(file, &fresh) {
                tracing::warn!(%error, "could not store the upgraded password hash; it stays as it was");
                return;
            }
        }
        let mut guard = self.credentials.write().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|c| c.is_legacy() && c.username == username) {
            *guard = Some(fresh);
            tracing::info!("password hash upgraded to Argon2id");
        }
    }

    /// Replace the account. Ends every session; the caller signs in afresh.
    pub fn set_credentials(&self, username: &str, password: &str) -> Result<(), String> {
        let username = username.trim();
        if username.is_empty() || username.len() > 64 || username.chars().any(char::is_control) {
            return Err("Username must be 1–64 characters.".into());
        }
        if password.chars().count() < MIN_PASSWORD_LEN {
            return Err(format!("Password must be at least {MIN_PASSWORD_LEN} characters."));
        }
        let fresh = Credentials::new(username, password);
        if let Some(file) = &self.file {
            write_credentials(file, &fresh)
                .map_err(|e| format!("Could not save the account to {}: {e}", file.display()))?;
        }
        *self.credentials.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).clear();
        Ok(())
    }

    /// Without an account, a proxied request may not receive the API token.
    pub fn proxy_blocked(&self, headers: &HeaderMap) -> bool {
        !self.password_required() && !self.allow_proxy_without_password && is_proxied(headers)
    }

    /// Start a session and return the cookie value (shown once; only its hash is kept).
    #[cfg(test)]
    pub fn create_session(&self) -> String {
        self.create_session_for("password").0
    }

    /// (cookie value, csrf token).
    pub fn create_session_for(&self, method: &'static str) -> (String, String) {
        let id = format!("{}{}", uuid::Uuid::new_v4().simple(), random_hex(16));
        let csrf = random_hex(16);
        let now = Instant::now();
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, rec| rec.expires > now);
        if sessions.len() >= MAX_SESSIONS {
            if let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, rec)| rec.expires)
                .map(|(key, _)| key.clone())
            {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(session_key(&id), SessionRec { expires: now + self.session_ttl, csrf: csrf.clone(), method });
        (id, csrf)
    }

    /// The live session behind the request's cookie, if any. A hash and a map lookup: cheap enough for every media request.
    pub fn session_lookup(&self, headers: &HeaderMap) -> Option<SessionView> {
        let id = session_cookie(headers)?;
        let key = session_key(&id);
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let rec = sessions.get(&key).filter(|rec| rec.expires > Instant::now())?;
        Some(SessionView { key, csrf: rec.csrf.clone(), method: rec.method })
    }

    #[cfg(test)]
    pub fn session_valid(&self, headers: &HeaderMap) -> bool {
        self.session_lookup(headers).is_some()
    }

    pub fn end_session(&self, headers: &HeaderMap) {
        if let Some(id) = session_cookie(headers) {
            self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&session_key(&id));
        }
    }

    /// Sign every browser out except the one with this session key. Returns how many ended.
    pub fn revoke_others(&self, keep: &str) -> usize {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let before = sessions.len();
        sessions.retain(|key, _| key == keep);
        before - sessions.len()
    }

    pub fn session_count(&self) -> usize {
        let now = Instant::now();
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|r| r.expires > now).count()
    }
}

fn auth_file_path() -> PathBuf {
    if let Ok(path) = crate::env::var("AUTH_FILE") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    // In the user data folder (salted PBKDF2 hash, never the password).
    // Accounts kept next to the executable by older versions are moved here
    // by the startup migration (`migrate.rs`).
    crate::data_dir::config_dir().join("auth.json")
}

/// A readable account file (used to verify a migrated copy).
pub(crate) fn credentials_file_ok(path: &Path) -> bool {
    read_credentials(path).is_some()
}

fn read_credentials(path: &Path) -> Option<Credentials> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Credentials>(&text) {
        Ok(credentials) => Some(credentials),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "ignoring unreadable ADBoard account file");
            None
        }
    }
}

fn write_credentials(path: &Path, credentials: &Credentials) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(credentials).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)
}

fn write_or_warn(path: &Path, credentials: &Credentials) {
    if let Err(e) = write_credentials(path, credentials) {
        tracing::warn!(path = %path.display(), error = %e, "could not save the ADBoard account; it lasts until restart");
    }
}

/// True when a reverse proxy or Cloudflare seems to have forwarded the request (any forwarding header).
pub fn is_proxied(headers: &HeaderMap) -> bool {
    crate::proxy::has_forwarding_headers(headers)
}

fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == SESSION_COOKIE && !value.is_empty()).then(|| value.to_string())
        })
}

fn cookie_path(path: &str) -> &str {
    if path.is_empty() { "/" } else { path }
}

/// HttpOnly so scripts cannot read it, SameSite=Lax so it rides along on links and media requests from this
/// site (and on a top-level visit from elsewhere) but not on cross-site POSTs; `Secure` when the visitor used HTTPS.
pub fn session_set_cookie(id: &str, secure: bool, path: &str, max_age: Duration) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let value = format!(
        "{SESSION_COOKIE}={id}; Path={}; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        cookie_path(path),
        max_age.as_secs()
    );
    HeaderValue::from_str(&value).expect("cookie is ASCII")
}

pub fn session_clear_cookie(secure: bool, path: &str) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}=; Path={}; HttpOnly; SameSite=Lax; Max-Age=0{secure}",
        cookie_path(path)
    ))
    .expect("cookie is ASCII")
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    fn temp_file() -> PathBuf {
        std::env::temp_dir().join(format!("adboard-auth-test-{}.json", uuid::Uuid::new_v4().simple()))
    }

    /// What an older ADBoard wrote: salted PBKDF2-SHA256, 210 000 rounds.
    fn legacy_file(username: &str, password: &str) -> String {
        let salt = [7u8; 16];
        let mut hash = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(210_000).unwrap(),
            &salt,
            password.as_bytes(),
            &mut hash,
        );
        format!(
            r#"{{"username":"{username}","salt":"{}","hash":"{}","iterations":210000}}"#,
            to_hex(&salt),
            to_hex(&hash)
        )
    }

    #[test]
    fn detects_proxy_headers() {
        assert!(!is_proxied(&headers(&[("host", "127.0.0.1:3848")])));
        assert!(is_proxied(&headers(&[("x-forwarded-for", "1.2.3.4")])));
        assert!(is_proxied(&headers(&[("cf-connecting-ip", "1.2.3.4")])));
        assert!(is_proxied(&headers(&[("x-forwarded-proto", "https")])));
    }

    #[test]
    fn passwords_are_stored_as_argon2id() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let phc = auth.credentials.read().unwrap().as_ref().unwrap().phc.clone();
        assert!(phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{phc}");
        assert!(!phc.contains("hunter2"));
    }

    #[test]
    fn login_and_sessions() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        assert!(auth.check_login("admin", "hunter2!"));
        assert!(!auth.check_login("admin", "hunter2"));
        assert!(!auth.check_login("root", "hunter2!"));
        let id = auth.create_session();
        let cookie = format!("other=1; {SESSION_COOKIE}={id}");
        let with = headers(&[("cookie", &cookie)]);
        assert!(auth.session_valid(&with));
        assert!(!auth.session_valid(&headers(&[("cookie", "adboard_session=nope")])));
        auth.end_session(&with);
        assert!(!auth.session_valid(&with));
    }

    #[test]
    fn only_a_hash_of_the_session_id_is_kept() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (id, csrf) = auth.create_session_for("passkey");
        let keys: Vec<String> = auth.sessions.lock().unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), 1);
        assert!(!keys[0].contains(&id) && keys[0].len() == 64);
        let view = auth.session_lookup(&headers(&[("cookie", &format!("{SESSION_COOKIE}={id}"))])).unwrap();
        assert_eq!((view.csrf, view.method), (csrf, "passkey"));
    }

    #[test]
    fn sessions_expire_and_can_be_revoked() {
        let auth = WebAuth::new(Some("hunter2!".into()), false).with_session_ttl(Duration::from_millis(30));
        let id = auth.create_session();
        let with = headers(&[("cookie", &format!("{SESSION_COOKIE}={id}"))]);
        assert!(auth.session_valid(&with));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!auth.session_valid(&with));

        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (mine, _) = auth.create_session_for("password");
        let (other, _) = auth.create_session_for("password");
        let keep = auth.session_lookup(&headers(&[("cookie", &format!("{SESSION_COOKIE}={mine}"))])).unwrap().key;
        assert_eq!(auth.revoke_others(&keep), 1);
        assert!(auth.session_valid(&headers(&[("cookie", &format!("{SESSION_COOKIE}={mine}"))])));
        assert!(!auth.session_valid(&headers(&[("cookie", &format!("{SESSION_COOKIE}={other}"))])));
    }

    #[test]
    fn changing_the_password_persists_and_ends_sessions() {
        let file = temp_file();
        let auth = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        assert!(auth.check_login("admin", "first-pass"));
        let id = auth.create_session();
        let with = headers(&[("cookie", &format!("{SESSION_COOKIE}={id}"))]);

        assert!(auth.set_credentials("ops", "short").is_err());
        auth.set_credentials("ops", "second-pass").unwrap();
        assert!(!auth.session_valid(&with));
        assert!(auth.check_login("ops", "second-pass"));
        assert!(!auth.check_login("admin", "first-pass"));

        // A restart reads the file; the env password no longer applies.
        let restarted = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        assert!(restarted.check_login("ops", "second-pass"));
        assert!(!restarted.check_login("admin", "first-pass"));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("second-pass"), "password must not be stored in clear");

        // Reset replaces it.
        let reset = WebAuth::with_file(file.clone(), None, Some("third-pass".into()), true, false);
        assert!(reset.check_login("admin", "third-pass"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn an_old_pbkdf2_account_still_signs_in_and_is_upgraded() {
        let file = temp_file();
        std::fs::write(&file, legacy_file("ops", "old-password")).unwrap();
        let auth = WebAuth::with_file(file.clone(), None, None, false, false);
        assert!(auth.credentials.read().unwrap().as_ref().unwrap().is_legacy());
        assert!(!auth.check_login("ops", "wrong-password"));
        assert!(auth.credentials.read().unwrap().as_ref().unwrap().is_legacy(), "a failed sign-in changes nothing");
        assert!(auth.check_login("ops", "old-password"));
        assert!(!auth.credentials.read().unwrap().as_ref().unwrap().is_legacy());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("$argon2id$") && !text.contains("\"hash\""), "{text}");
        assert!(WebAuth::with_file(file.clone(), None, None, false, false).check_login("ops", "old-password"));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn proxy_block_rules() {
        let proxied = headers(&[("x-forwarded-for", "1.2.3.4")]);
        assert!(WebAuth::new(None, false).proxy_blocked(&proxied));
        assert!(!WebAuth::new(None, true).proxy_blocked(&proxied));
        assert!(!WebAuth::new(Some("password1".into()), false).proxy_blocked(&proxied));
        assert!(!WebAuth::new(None, false).proxy_blocked(&HeaderMap::new()));
        assert!(!WebAuth::new(Some(String::new()), false).password_required());
    }

    #[test]
    fn cookie_flags() {
        let ttl = Duration::from_secs(3600);
        let secure = session_set_cookie("abc", true, "", ttl);
        let s = secure.to_str().unwrap();
        assert!(s.contains("HttpOnly") && s.contains("SameSite=Lax") && s.contains("Path=/;") && s.contains("Max-Age=3600") && s.ends_with("Secure"));
        assert!(!session_set_cookie("abc", false, "/adboard", ttl).to_str().unwrap().contains("Secure"));
        assert!(session_set_cookie("abc", false, "/adboard", ttl).to_str().unwrap().contains("Path=/adboard;"));
        assert!(session_clear_cookie(true, "").to_str().unwrap().contains("Max-Age=0"));
    }
}
