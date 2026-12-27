//! Browser sign-in: accounts, sessions, per-session API tokens, and the services the sign-in routes share.
//!
//! The shared server token alone only stops other websites from driving ADBoard through a visitor's browser. Once an
//! account exists, `/api/bootstrap` requires a session cookie from `POST /api/login` (password) or
//! `POST /api/login/passkey/verify` (passkey), or a direct visit from this computer when the localhost bypass allows it,
//! and then hands the browser **its own API token**, tied to its session and user. The shared token is never given to a
//! browser once accounts exist; it stays valid for the mesh agents, scripts and the like, as the Server principal.
//!
//! Accounts live in `config/auth.users.json` (see `users.rs`); `auth.json` of an older install is migrated into the first
//! Global Admin once and left untouched. `ADBOARD_PASSWORD` creates the first account; `ADBOARD_RESET_PASSWORD=1` sets that
//! account's password again and makes it an active Global Admin (the recovery path). Sessions and API tokens are kept
//! under a SHA-256 of their value: tokens in memory, sessions also in `config/auth.sessions.json` (`session_file.rs`) so a
//! restart signs nobody out.

use axum::http::{header, HeaderMap, HeaderValue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use crate::access_settings::{self, AccessSettings, EnvSettings, Resolved};
use crate::access::AccessStore;
use crate::auth_log::AuthLog;
use crate::passkeys::PasskeyStore;
use crate::principal::{Principal, UserRef};
use crate::proxy::ProxyConfig;
use crate::rate_limit::RateLimiter;
use crate::session_file::{self, StoredSession};
use crate::totp::TotpStore;
use crate::users::{self, User, UserPatch, UserStore};
#[cfg(test)]
use crate::users::{NewUser, Role, Status};


pub const SESSION_COOKIE: &str = "adboard_session";
pub const DEFAULT_USERNAME: &str = "admin";
const DEFAULT_SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A session nobody uses for this long ends (`ADBOARD_SESSION_IDLE_HOURS`); the 30 days above are the most it can last.
const DEFAULT_SESSION_IDLE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_SESSIONS: usize = 1024;
const MAX_TOKENS: usize = 4096;

/// A signed-in browser, as the routes see it.
#[derive(Clone, Debug)]
pub struct SessionView {
    /// SHA-256 of the cookie value (never the value itself).
    pub key: String,
    /// Must come back in `x-adboard-csrf` on state-changing account routes.
    pub csrf: String,
    /// `password` or `passkey`.
    pub method: &'static str,
    pub user_id: String,
}

struct SessionRec {
    expires: Instant,
    /// Ends the session when it has not been used for the idle time; every use pushes it forward.
    idle_until: Instant,
    /// The same two moments on the wall clock (ms since 1970), for the file: when it began and when it was last used.
    created_ms: u64,
    used_ms: u64,
    method: &'static str,
    user_id: String,
}

#[derive(Clone)]
enum TokenOwner {
    User(String),
    LocalAdmin,
}

struct TokenRec {
    expires: Instant,
    owner: TokenOwner,
    /// The session this token came with; when that ends, so does the token.
    session_key: Option<String>,
}

/// How a sign-in attempt went (the page only ever says "wrong username or password"; the log says more).
pub enum Login {
    Ok(User),
    Wrong,
    Disabled,
}

pub struct WebAuth {
    users: UserStore,
    allow_proxy_without_password: bool,
    /// `ADBOARD_ALLOW_OPEN_LAN=1`: with no account yet, other computers on the network may still fetch a token and
    /// choose the first password (the behaviour before this check existed).
    allow_open_lan: bool,
    /// Keyed by the SHA-256 of the cookie value.
    sessions: Mutex<HashMap<String, SessionRec>>,
    /// Where sessions are saved; `None` keeps them in memory only.
    session_file: Option<PathBuf>,
    /// Held while the file is written, so the newest state is always the last one on disk.
    session_write: Mutex<()>,
    /// Sessions were used since the file was written.
    session_unsaved: AtomicBool,
    /// Keyed by the SHA-256 of the API token handed to a browser.
    tokens: Mutex<HashMap<String, TokenRec>>,
    session_ttl: Duration,
    session_idle: Duration,
    /// Bounds concurrent password checks: each one costs ~19 MiB and tens of milliseconds.
    login_slots: tokio::sync::Semaphore,
    /// Swapped whole when settings are saved; read per request through `proxy()`.
    proxy: RwLock<Arc<ProxyConfig>>,
    env_settings: EnvSettings,
    saved_access: Mutex<AccessSettings>,
    access_file: Option<PathBuf>,
    /// The MCP server's switch and settings (`crate::mcp::settings`).
    pub(crate) mcp: Arc<crate::mcp::McpConfig>,
    pub(crate) limiter: RateLimiter,
    pub(crate) log: AuthLog,
    pub(crate) passkeys: PasskeyStore,
    pub(crate) totp: TotpStore,
    /// Groups, grants and per-phone details (who may do what to which phone).
    pub(crate) access: AccessStore,
    /// Bumped whenever a user's access may have changed (disable, delete, role, grants, groups). Live sockets watch it.
    access_version: tokio::sync::watch::Sender<u64>,
}

/// Password checks that may run at once. Extra sign-ins wait their turn.
const LOGIN_SLOTS: usize = 4;

fn token_key(token: &str) -> String {
    users::sha256_hex(token)
}

fn session_key(id: &str) -> String {
    users::sha256_hex(id)
}

/// The value account changes carry in `x-adboard-csrf`. Made from the cookie value, so it need not be stored and a page
/// left open across a restart still has the right one; the cookie cannot be worked out from it.
fn csrf_for(id: &str) -> String {
    users::sha256_hex(&format!("adboard-csrf:{id}"))[..32].to_string()
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// How often ended sessions are dropped and the last-used times are written.
const SESSION_CARE: Duration = Duration::from_secs(5 * 60);

/// The one this process serves with, for a last write when it stops.
static RUNNING: OnceLock<Arc<WebAuth>> = OnceLock::new();

/// Keep the saved sessions tidy while ADBoard runs.
pub fn start(auth: &Arc<WebAuth>) {
    let _ = RUNNING.set(Arc::clone(auth));
    let auth = Arc::downgrade(auth);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(SESSION_CARE).await;
            let Some(auth) = auth.upgrade() else { return };
            let _ = tokio::task::spawn_blocking(move || auth.tidy_sessions()).await;
        }
    });
}

/// May this owner of a browser subscription still see events? `local` is the ADBoard computer itself.
pub fn may_see_events(owner: &str) -> bool {
    owner == "local" || RUNNING.get().is_none_or(|auth| auth.users().get(owner).is_some_and(|u| u.is_active() && u.is_global_admin()))
}

/// The sign-in state this process serves with, for work that runs without a request.
pub fn running() -> Option<Arc<WebAuth>> {
    RUNNING.get().cloned()
}

/// A clean stop: write down when each session was last used.
pub fn shutdown() {
    if let Some(auth) = RUNNING.get() {
        auth.tidy_sessions();
    }
}

impl WebAuth {
    fn build(users: UserStore, passkeys: PasskeyStore, totp: TotpStore, access: AccessStore, allow_proxy_without_password: bool) -> Self {
        Self {
            users,
            allow_proxy_without_password,
            allow_open_lan: false,
            sessions: Mutex::new(HashMap::new()),
            session_file: None,
            session_write: Mutex::new(()),
            session_unsaved: AtomicBool::new(false),
            tokens: Mutex::new(HashMap::new()),
            session_ttl: DEFAULT_SESSION_TTL,
            session_idle: DEFAULT_SESSION_IDLE,
            login_slots: tokio::sync::Semaphore::new(LOGIN_SLOTS),
            proxy: RwLock::new(Arc::new(ProxyConfig::default())),
            env_settings: EnvSettings::default(),
            saved_access: Mutex::new(AccessSettings::default()),
            access_file: None,
            mcp: Arc::default(),
            limiter: RateLimiter::default(),
            log: AuthLog::memory(),
            passkeys,
            totp,
            access,
            access_version: tokio::sync::watch::channel(0).0,
        }
    }

    /// In-memory account (tests).
    #[cfg(test)]
    pub fn new(password: Option<String>, allow_proxy_without_password: bool) -> Self {
        let users = UserStore::memory();
        if let Some(password) = password.filter(|p| !p.is_empty()) {
            users.ensure_admin(DEFAULT_USERNAME, &password).expect("first account");
        }
        Self::build(users, PasskeyStore::with(None, None), TotpStore::with(None), AccessStore::memory(), allow_proxy_without_password)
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

    pub(crate) fn with_mcp(mut self, config: crate::mcp::McpConfig) -> Self {
        self.mcp = Arc::new(config);
        self
    }

    pub fn with_open_lan(mut self, allow: bool) -> Self {
        self.allow_open_lan = allow;
        self
    }

    /// With no account yet, only the computer ADBoard runs on may fetch the API token or choose the first password.
    /// Until somebody sets a password, anyone else on the network would otherwise get full control of every phone and
    /// of the Files folder. `None` (no socket, as in in-process tests) is not a network visitor.
    pub fn open_lan_blocked(&self, socket_ip: Option<std::net::IpAddr>) -> bool {
        !self.password_required() && !self.allow_open_lan && socket_ip.is_some_and(|ip| !ip.to_canonical().is_loopback())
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

    /// Accounts stored next to `file` (the old single-account file). Environment values seed or reset the first account.
    pub fn with_file(
        file: PathBuf,
        env_username: Option<String>,
        env_password: Option<String>,
        reset: bool,
        allow_proxy_without_password: bool,
    ) -> Self {
        let users = UserStore::open(file.with_extension("users.json"), Some(&file));
        let owner = users.primary_admin().map(|u| u.id);
        let passkeys = PasskeyStore::with(Some(file.with_extension("passkeys.json")), owner.as_deref());
        let env_password = env_password.filter(|p| !p.is_empty());
        let had_password = env_password.is_some();
        let username = env_username.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| DEFAULT_USERNAME.to_string());
        match env_password {
            Some(password) if users.is_empty() => {
                if let Err(error) = users.ensure_admin(&username, &password) {
                    tracing::warn!(%error, "ADBOARD_PASSWORD was not used");
                }
            }
            Some(password) if reset => {
                tracing::warn!("ADBOARD_RESET_PASSWORD=1 — setting the password of \"{username}\" again and making it an active Global Admin");
                if let Err(error) = users.ensure_admin(&username, &password) {
                    tracing::warn!(%error, "the password reset failed");
                }
            }
            Some(_) => tracing::info!(
                "using the stored ADBoard accounts; ADBOARD_PASSWORD only sets the first password (ADBOARD_RESET_PASSWORD=1 to set it again)"
            ),
            None => {}
        }
        let access = AccessStore::open(file.with_extension("access.json"));
        let totp = TotpStore::with(Some(file.with_extension("totp.json")));
        if reset {
            // The way back in for somebody who lost the password and the phone: whoever sets these variables owns the computer.
            if let Some(user) = users.find(&username).filter(|_| had_password) {
                match totp.remove(&user.id).and_then(|on| users.set_two_step(&user.id, false).map(|_| on || user.two_step)) {
                    Ok(true) => tracing::warn!("two-step sign-in of \"{username}\" was turned off by ADBOARD_RESET_PASSWORD=1"),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "two-step sign-in could not be turned off"),
                }
            }
        }
        Self::build(users, passkeys, totp, access, allow_proxy_without_password)
    }

    pub fn from_env() -> Self {
        let flag = |name: &str| {
            matches!(
                crate::env::var(name).as_deref(),
                Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("YES")
            )
        };
        let allow = flag("ALLOW_PROXY_WITHOUT_PASSWORD");
        let open_lan = flag("ALLOW_OPEN_LAN");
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
        .with_mcp(crate::mcp::McpConfig::new(crate::mcp::Env::from_env(), Some(crate::data_dir::config_dir().join("mcp.settings.json"))))
        .with_log(AuthLog::from_env())
        .with_open_lan(open_lan);
        let proxy = auth.proxy();
        if proxy.bypass_localhost {
            tracing::info!(
                "sign-in is skipped for direct visits from this computer (Settings, Access and proxy). Do not put a reverse proxy on this computer that forwards no X-Forwarded-For/X-Real-IP header, or turn this off"
            );
        }
        if let Some(hours) = ttl_hours {
            auth.session_ttl = Duration::from_secs(hours * 3600);
        }
        if let Some(hours) = crate::env::var("SESSION_IDLE_HOURS").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|h| (1..=24 * 365).contains(h)) {
            auth.session_idle = Duration::from_secs(hours * 3600);
        }
        let sessions = auth_file_path().with_extension("sessions.json");
        let persist = crate::env::var("PERSIST_SESSIONS").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"));
        if persist {
            auth = auth.with_saved_sessions(sessions);
        } else if let Err(error) = std::fs::remove_file(&sessions) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %sessions.display(), %error, "ADBOARD_PERSIST_SESSIONS=0, but the saved sessions could not be removed");
            }
        }
        if auth.password_required() {
            tracing::info!("ADBoard accounts configured — the browser UI requires sign-in");
        } else if open_lan {
            tracing::warn!(
                "no ADBoard account yet and ADBOARD_ALLOW_OPEN_LAN=1: anyone on this network can control the phones. Set a password"
            );
        } else {
            tracing::info!(
                "no ADBoard account yet — only this computer may use ADBoard until a password is set (set one from the UI here, or with ADBOARD_PASSWORD)"
            );
            if !allow {
                tracing::info!("requests through a reverse proxy are refused until a password is set");
            }
        }
        auth
    }

    pub fn users(&self) -> &UserStore {
        &self.users
    }

    pub fn session_ttl(&self) -> Duration {
        self.session_ttl
    }

    /// True once any account exists (before that ADBoard is open on the LAN, as it always was).
    pub fn password_required(&self) -> bool {
        !self.users.is_empty()
    }

    /// Live view of an account for authorization: its role now, or nothing when it is gone or disabled.
    pub fn user_ref(&self, id: &str) -> Option<Arc<UserRef>> {
        let user = self.users.get(id)?;
        user.is_active().then(|| Arc::new(UserRef { id: user.id.clone(), username: user.username.clone(), display_name: user.display_name.clone(), role: user.role }))
    }

    // ---- sign-in ----

    fn check(&self, username: &str, password: &str) -> Login {
        let Some(user) = self.users.find(username.trim()) else {
            users::dummy_verify(password);
            return Login::Wrong;
        };
        if !user.password.verify(password) {
            return Login::Wrong;
        }
        if user.password.is_legacy() {
            self.users.upgrade_hash(&user.id, password);
        }
        if user.is_active() { Login::Ok(user) } else { Login::Disabled }
    }

    /// Check a user name and password off the async workers: hashing takes tens of milliseconds and would otherwise
    /// stall HTTP, video and input traffic.
    pub async fn authenticate(self: &Arc<Self>, username: &str, password: &str) -> Login {
        let Ok(_slot) = self.login_slots.acquire().await else {
            return Login::Wrong;
        };
        let auth = Arc::clone(self);
        let (user, pass) = (username.to_string(), password.to_string());
        tokio::task::spawn_blocking(move || auth.check(&user, &pass)).await.unwrap_or(Login::Wrong)
    }

    /// Does this password belong to that account? (Re-asking for the password before a sensitive change.)
    pub async fn verify_user_password(self: &Arc<Self>, user_id: &str, password: &str) -> bool {
        let Ok(_slot) = self.login_slots.acquire().await else {
            return false;
        };
        let auth = Arc::clone(self);
        let (id, pass) = (user_id.to_string(), password.to_string());
        tokio::task::spawn_blocking(move || {
            let Some(user) = auth.users.get(&id) else {
                users::dummy_verify(&pass);
                return false;
            };
            let ok = user.password.verify(&pass);
            if ok && user.password.is_legacy() {
                auth.users.upgrade_hash(&user.id, &pass);
            }
            ok
        })
        .await
        .unwrap_or(false)
    }

    #[cfg(test)]
    pub fn check_login(&self, username: &str, password: &str) -> bool {
        matches!(self.check(username, password), Login::Ok(_))
    }

    /// Replace the first account (the single-account API; used for the very first password on the LAN).
    /// Ends that account's sessions; the caller signs in afresh.
    pub fn set_credentials(&self, username: &str, password: &str) -> Result<User, String> {
        let username = users::valid_username(username)?;
        users::valid_password(password)?;
        let user = match self.users.primary_admin() {
            None => self.users.ensure_admin(&username, password)?,
            Some(existing) => {
                self.users.update(&existing.id, UserPatch { username: Some(username), ..UserPatch::default() })?;
                self.users.set_password(&existing.id, password, false)?
            }
        };
        self.end_sessions_of(&user.id);
        Ok(user)
    }

    /// Without an account, a proxied request may not receive the API token.
    pub fn proxy_blocked(&self, headers: &HeaderMap) -> bool {
        !self.password_required() && !self.allow_proxy_without_password && is_proxied(headers)
    }

    // ---- sessions ----

    /// A session for the first account (tests).
    #[cfg(test)]
    pub fn create_session(&self) -> String {
        let id = self.users.primary_admin().expect("an account").id;
        self.create_session_for(&id, "password").0
    }

    /// A session and a browser token for a user (tests).
    #[cfg(test)]
    pub fn token_for(&self, user_id: &str) -> String {
        let (cookie, _) = self.create_session_for(user_id, "password");
        let key = session_key(&cookie);
        self.issue_token_for_user(user_id, &key)
    }

    /// Start a session for a user and return (cookie value, csrf token). The cookie value is shown once; only its hash is kept.
    pub fn create_session_for(&self, user_id: &str, method: &'static str) -> (String, String) {
        let id = format!("{}{}", uuid::Uuid::new_v4().simple(), users::random_hex(16));
        let csrf = csrf_for(&id);
        let (now, now_ms) = (Instant::now(), unix_ms());
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, rec| rec.expires > now && rec.idle_until > now);
        if sessions.len() >= MAX_SESSIONS {
            if let Some(oldest) = sessions.iter().min_by_key(|(_, rec)| rec.expires).map(|(key, _)| key.clone()) {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(
            session_key(&id),
            SessionRec { expires: now + self.session_ttl, idle_until: now + self.session_idle.min(self.session_ttl), created_ms: now_ms, used_ms: now_ms, method, user_id: user_id.to_string() },
        );
        drop(sessions);
        self.save_sessions();
        (id, csrf)
    }

    /// The live session behind the request's cookie, if any. A hash and a map lookup: cheap enough for every media request.
    pub fn session_lookup(&self, headers: &HeaderMap) -> Option<SessionView> {
        let id = session_cookie(headers)?;
        let key = session_key(&id);
        let now = Instant::now();
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let rec = sessions.get_mut(&key).filter(|rec| rec.expires > now && rec.idle_until > now)?;
        rec.idle_until = (now + self.session_idle).min(rec.expires);
        rec.used_ms = unix_ms();
        self.session_unsaved.store(true, Ordering::Relaxed);
        Some(SessionView { key, csrf: csrf_for(&id), method: rec.method, user_id: rec.user_id.clone() })
    }

    #[cfg(test)]
    pub fn session_valid(&self, headers: &HeaderMap) -> bool {
        self.session_lookup(headers).is_some()
    }

    pub fn end_session(&self, headers: &HeaderMap) {
        if let Some(id) = session_cookie(headers) {
            let key = session_key(&id);
            self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            self.save_sessions();
            self.tokens.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, rec| rec.session_key.as_deref() != Some(&key));
            self.bump_access();
        }
    }

    /// End every session and API token of one user. Returns how many sessions ended.
    pub fn end_sessions_of(&self, user_id: &str) -> usize {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let before = sessions.len();
        sessions.retain(|_, rec| rec.user_id != user_id);
        let ended = before - sessions.len();
        let live: std::collections::HashSet<&String> = sessions.keys().collect();
        self.tokens.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, rec| {
            let owned = matches!(&rec.owner, TokenOwner::User(id) if id == user_id);
            !owned && rec.session_key.as_ref().is_none_or(|k| live.contains(k))
        });
        drop(sessions);
        self.save_sessions();
        self.bump_access();
        ended
    }

    /// Sign one user's other browsers out, keeping the session with this key. Returns how many ended.
    pub fn revoke_others(&self, user_id: &str, keep: &str) -> usize {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let before = sessions.len();
        sessions.retain(|key, rec| rec.user_id != user_id || key == keep);
        let live: std::collections::HashSet<&String> = sessions.keys().collect();
        self.tokens.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, rec| rec.session_key.as_ref().is_none_or(|k| live.contains(k)));
        let ended = before - sessions.len();
        drop(sessions);
        self.save_sessions();
        self.bump_access();
        ended
    }

    pub fn session_count_of(&self, user_id: &str) -> usize {
        let now = Instant::now();
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|r| r.expires > now && r.idle_until > now && r.user_id == user_id).count()
    }

    // ---- sessions on disk ----

    /// Save sessions in `file` from now on, and take up the ones it holds that are still good.
    pub fn with_saved_sessions(mut self, file: PathBuf) -> Self {
        let (now, now_ms) = (Instant::now(), unix_ms());
        let mut dropped = 0;
        let mut sessions = HashMap::new();
        for (key, saved) in session_file::read(&file) {
            // The account may be gone, disabled or have another password since (also through ADBOARD_RESET_PASSWORD or a
            // restored user file), and the time limits may be shorter now.
            let owner = self.users.get(&saved.user).filter(|u| u.is_active() && u.password_stamp() == saved.stamp);
            let left = |limit: Duration, since_ms: u64| limit.checked_sub(Duration::from_millis(now_ms.saturating_sub(since_ms))).filter(|d| !d.is_zero());
            let (Some(owner), Some(life), Some(idle)) = (owner, left(self.session_ttl, saved.created), left(self.session_idle, saved.used)) else {
                dropped += 1;
                continue;
            };
            if sessions.len() >= MAX_SESSIONS {
                break;
            }
            let method = if saved.method == "passkey" { "passkey" } else { "password" };
            sessions.insert(key, SessionRec { expires: now + life, idle_until: now + idle.min(life), created_ms: saved.created, used_ms: saved.used, method, user_id: owner.id });
        }
        if !sessions.is_empty() || dropped > 0 {
            tracing::info!(kept = sessions.len(), dropped, "signed-in browsers taken over from before the restart");
        }
        self.sessions = Mutex::new(sessions);
        self.session_file = Some(file);
        if dropped > 0 {
            self.save_sessions();
        }
        self
    }

    /// Write the sessions as they are now. When that fails the file is removed instead: signing in again is better than
    /// an old file bringing back a session that was ended.
    fn save_sessions(&self) {
        let Some(file) = &self.session_file else { return };
        let _writing = self.session_write.lock().unwrap_or_else(|e| e.into_inner());
        self.session_unsaved.store(false, Ordering::Relaxed);
        let now = Instant::now();
        let live: Vec<(String, StoredSession)> = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions
                .iter()
                .filter(|(_, rec)| rec.expires > now && rec.idle_until > now)
                .map(|(key, rec)| (key.clone(), StoredSession { user: rec.user_id.clone(), stamp: String::new(), method: rec.method.into(), created: rec.created_ms, used: rec.used_ms }))
                .collect()
        };
        let mut stamps: HashMap<String, Option<String>> = HashMap::new();
        let saved = live
            .into_iter()
            .filter_map(|(key, mut session)| {
                let stamp = stamps.entry(session.user.clone()).or_insert_with(|| self.users.get(&session.user).map(|u| u.password_stamp()));
                session.stamp = stamp.clone()?;
                Some((key, session))
            })
            .collect();
        if let Err(error) = session_file::write(file, saved) {
            let removed = std::fs::remove_file(file);
            tracing::warn!(path = %file.display(), %error, removed = removed.is_ok(), "could not save the signed-in browsers; they have to sign in again after a restart");
        }
    }

    /// Drop sessions that have ended, and write down the last-used times when there are new ones.
    pub fn tidy_sessions(&self) {
        let now = Instant::now();
        let ended = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let before = sessions.len();
            sessions.retain(|_, rec| rec.expires > now && rec.idle_until > now);
            before != sessions.len()
        };
        self.tokens.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, rec| rec.expires > now);
        if ended || self.session_unsaved.load(Ordering::Relaxed) {
            self.save_sessions();
        }
    }

    // ---- two-step sign-in ----

    /// Does this account need a code after the password? Either record is enough, so losing one never opens the account.
    pub fn needs_code(&self, user: &User) -> bool {
        user.two_step || self.totp.has(&user.id)
    }

    /// Turn two-step sign-in off for an account. `false` when it was not on.
    pub fn end_two_step(&self, user_id: &str) -> Result<bool, String> {
        let on = self.users.get(user_id).is_some_and(|u| self.needs_code(&u));
        self.totp.remove(user_id)?;
        if on {
            self.users.set_two_step(user_id, false)?;
        }
        Ok(on)
    }

    // ---- API tokens ----

    /// A new API token for a signed-in browser (or a direct local visit). Shown once; only its hash is kept.
    pub fn issue_token_for_user(&self, user_id: &str, session_key: &str) -> String {
        self.issue_token(TokenOwner::User(user_id.to_string()), Some(session_key.to_string()))
    }

    pub fn issue_token_for_local_admin(&self) -> String {
        self.issue_token(TokenOwner::LocalAdmin, None)
    }

    fn issue_token(&self, owner: TokenOwner, session_key: Option<String>) -> String {
        let token = format!("adbt_{}", users::random_hex(24));
        let now = Instant::now();
        let mut tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        tokens.retain(|_, rec| rec.expires > now);
        if tokens.len() >= MAX_TOKENS {
            if let Some(oldest) = tokens.iter().min_by_key(|(_, rec)| rec.expires).map(|(k, _)| k.clone()) {
                tokens.remove(&oldest);
            }
        }
        tokens.insert(token_key(&token), TokenRec { expires: now + self.session_ttl, owner, session_key });
        token
    }

    /// Who an API token belongs to, right now. A hash and two lookups; no hashing of passwords, no disk.
    pub fn token_principal(&self, token: &str) -> Option<Principal> {
        let key = token_key(token);
        let (owner, session_key) = {
            let tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
            let rec = tokens.get(&key).filter(|rec| rec.expires > Instant::now())?;
            (rec.owner.clone(), rec.session_key.clone())
        };
        if let Some(session) = &session_key {
            // Using the API counts as using the session, so a page left open and working never idles out.
            if !self.touch_session(session) {
                self.tokens.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                return None;
            }
        }
        match owner {
            TokenOwner::LocalAdmin => Some(Principal::LocalAdmin),
            TokenOwner::User(id) => self.user_ref(&id).map(Principal::User),
        }
    }

    /// Is this session still alive? Counts as use, so it stays alive while something is working through it.
    fn touch_session(&self, key: &str) -> bool {
        let now = Instant::now();
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        match sessions.get_mut(key).filter(|rec| rec.expires > now && rec.idle_until > now) {
            Some(rec) => {
                rec.idle_until = (now + self.session_idle).min(rec.expires);
                rec.used_ms = unix_ms();
                self.session_unsaved.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    #[cfg(test)]
    pub fn with_session_idle(mut self, idle: Duration) -> Self {
        self.session_idle = idle;
        self
    }

    // ---- access changes ----

    /// Tell live sockets that somebody's access may have changed.
    pub fn bump_access(&self) {
        self.access_version.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub fn watch_access(&self) -> tokio::sync::watch::Receiver<u64> {
        self.access_version.subscribe()
    }

    /// Everything that must stop the moment an account is disabled, deleted or demoted: sessions, tokens and live sockets.
    pub fn revoke_user(&self, user_id: &str) {
        self.end_sessions_of(user_id);
        self.bump_access();
    }

    /// Create a Global Admin / Standard account (tests; the admin API goes through the store).
    #[cfg(test)]
    pub fn create_user(&self, new: NewUser) -> Result<(User, Option<String>), String> {
        self.users.create(new)
    }

    /// Passkeys, grants and sessions of a user who no longer exists.
    pub fn forget_user(&self, user_id: &str) {
        self.passkeys.remove_user(user_id);
        if let Err(error) = self.totp.remove(user_id) {
            tracing::warn!(%error, "could not remove a deleted account's two-step sign-in");
        }
        self.access.forget_user(user_id);
        self.revoke_user(user_id);
    }
}

fn auth_file_path() -> PathBuf {
    if let Ok(path) = crate::env::var("AUTH_FILE") {
        if !path.trim().is_empty() {
            return PathBuf::from(path);
        }
    }
    // In the user data folder. Accounts kept next to the executable by older versions are moved here
    // by the startup migration (`migrate.rs`).
    crate::data_dir::config_dir().join("auth.json")
}

/// A readable account file (used to verify a migrated copy).
pub(crate) fn credentials_file_ok(path: &Path) -> bool {
    users::legacy_file_ok(path)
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




#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::NewUser;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    fn cookie(id: &str) -> HeaderMap {
        headers(&[("cookie", &format!("{SESSION_COOKIE}={id}"))])
    }

    fn temp_file() -> PathBuf {
        std::env::temp_dir().join(format!("adboard-auth-test-{}.json", uuid::Uuid::new_v4().simple()))
    }

    fn standard(name: &str) -> NewUser {
        NewUser {
            username: name.into(),
            display_name: String::new(),
            notes: String::new(),
            role: Role::Standard,
            status: Status::Active,
            password: Some("a good password".into()),
            must_change_password: false,
        }
    }

    /// What an older ADBoard wrote: salted PBKDF2-SHA256, 210 000 rounds.
    fn legacy_file(username: &str, password: &str) -> String {
        let salt = [7u8; 16];
        let mut hash = [0u8; 32];
        ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, std::num::NonZeroU32::new(210_000).unwrap(), &salt, password.as_bytes(), &mut hash);
        format!(r#"{{"username":"{username}","salt":"{}","hash":"{}","iterations":210000}}"#, users::to_hex(&salt), users::to_hex(&hash))
    }

    #[test]
    fn detects_proxy_headers() {
        assert!(!is_proxied(&headers(&[("host", "127.0.0.1:3848")])));
        assert!(is_proxied(&headers(&[("x-forwarded-for", "1.2.3.4")])));
        assert!(is_proxied(&headers(&[("cf-connecting-ip", "1.2.3.4")])));
        assert!(is_proxied(&headers(&[("x-forwarded-proto", "https")])));
    }

    #[test]
    fn the_first_account_is_a_global_admin_stored_as_argon2id() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let admin = auth.users().primary_admin().unwrap();
        assert_eq!((admin.username.as_str(), admin.role), ("admin", Role::GlobalAdmin));
        assert!(admin.password.phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{}", admin.password.phc);
        assert!(!admin.password.phc.contains("hunter2"));
    }

    #[test]
    fn login_and_sessions() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        assert!(auth.check_login("admin", "hunter2!"));
        assert!(auth.check_login("ADMIN", "hunter2!"), "user names ignore case");
        assert!(!auth.check_login("admin", "hunter2"));
        assert!(!auth.check_login("root", "hunter2!"));
        let id = auth.create_session();
        assert!(auth.session_valid(&cookie(&id)));
        assert!(!auth.session_valid(&headers(&[("cookie", "adboard_session=nope")])));
        auth.end_session(&cookie(&id));
        assert!(!auth.session_valid(&cookie(&id)));
    }

    #[test]
    fn a_disabled_account_cannot_sign_in_and_its_password_is_not_revealed() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (user, _) = auth.create_user(standard("sleepy")).unwrap();
        assert!(matches!(auth.check("sleepy", "a good password"), Login::Ok(_)));
        auth.users().update(&user.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        assert!(matches!(auth.check("sleepy", "a good password"), Login::Disabled));
        assert!(matches!(auth.check("sleepy", "wrong"), Login::Wrong), "a wrong guess learns nothing about the status");
        assert!(matches!(auth.check("nobody", "a good password"), Login::Wrong));
    }

    #[test]
    fn only_a_hash_of_the_session_id_is_kept_and_sessions_belong_to_users() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (alice, _) = auth.create_user(standard("alice")).unwrap();
        let (id, csrf) = auth.create_session_for(&alice.id, "passkey");
        let keys: Vec<String> = auth.sessions.lock().unwrap().keys().cloned().collect();
        assert!(!keys[0].contains(&id) && keys[0].len() == 64);
        let view = auth.session_lookup(&cookie(&id)).unwrap();
        assert_eq!((view.csrf, view.method, view.user_id), (csrf, "passkey", alice.id));
    }

    #[test]
    fn api_tokens_follow_their_session_and_their_user() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (alice, _) = auth.create_user(standard("alice")).unwrap();
        let (bob, _) = auth.create_user(standard("bob")).unwrap();
        let (a_cookie, _) = auth.create_session_for(&alice.id, "password");
        let (b_cookie, _) = auth.create_session_for(&bob.id, "password");
        let a_key = auth.session_lookup(&cookie(&a_cookie)).unwrap().key;
        let b_key = auth.session_lookup(&cookie(&b_cookie)).unwrap().key;
        let a_token = auth.issue_token_for_user(&alice.id, &a_key);
        let b_token = auth.issue_token_for_user(&bob.id, &b_key);
        assert!(!a_token.contains(&alice.id));
        let who = |token: &str| auth.token_principal(token).map(|p| p.name());
        assert_eq!((who(&a_token).as_deref(), who(&b_token).as_deref()), (Some("alice"), Some("bob")));
        assert!(who("adbt_nonsense").is_none());
        // The shared server secret is not a per-user token.
        assert!(who("some-server-token").is_none());

        // A role change is visible at once: the token carries no role.
        auth.users().update(&alice.id, UserPatch { role: Some(Role::GlobalAdmin), ..UserPatch::default() }).unwrap();
        assert!(auth.token_principal(&a_token).unwrap().is_global_admin());
        auth.users().update(&alice.id, UserPatch { role: Some(Role::Standard), ..UserPatch::default() }).unwrap();
        assert!(!auth.token_principal(&a_token).unwrap().is_global_admin());

        // Logging out ends the token; so does ending all of a user's sessions; the other user is untouched.
        auth.end_session(&cookie(&a_cookie));
        assert!(who(&a_token).is_none());
        assert_eq!(auth.end_sessions_of(&bob.id), 1);
        assert!(who(&b_token).is_none() && !auth.session_valid(&cookie(&b_cookie)));
        let again = auth.issue_token_for_user(&alice.id, "no-such-session");
        assert!(who(&again).is_none(), "a token for a session that does not exist is worthless");
    }

    #[test]
    fn a_disabled_user_loses_their_token_even_if_the_session_lingers() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (alice, _) = auth.create_user(standard("alice")).unwrap();
        let (c, _) = auth.create_session_for(&alice.id, "password");
        let key = auth.session_lookup(&cookie(&c)).unwrap().key;
        let token = auth.issue_token_for_user(&alice.id, &key);
        assert!(auth.token_principal(&token).is_some());
        auth.users().update(&alice.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        assert!(auth.token_principal(&token).is_none(), "checked against the live account, not a snapshot");
        auth.users().delete(&alice.id).unwrap();
        assert!(auth.token_principal(&token).is_none());
    }

    #[test]
    fn local_admin_tokens_and_access_notifications() {
        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let token = auth.issue_token_for_local_admin();
        assert_eq!(auth.token_principal(&token), Some(Principal::LocalAdmin));
        let mut watch = auth.watch_access();
        assert!(!watch.has_changed().unwrap());
        auth.bump_access();
        assert!(watch.has_changed().unwrap());
    }

    #[test]
    fn sessions_expire_and_one_users_other_browsers_can_be_revoked() {
        let auth = WebAuth::new(Some("hunter2!".into()), false).with_session_ttl(Duration::from_millis(30));
        let id = auth.create_session();
        assert!(auth.session_valid(&cookie(&id)));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!auth.session_valid(&cookie(&id)));

        let auth = WebAuth::new(Some("hunter2!".into()), false);
        let (alice, _) = auth.create_user(standard("alice")).unwrap();
        let (bob, _) = auth.create_user(standard("bob")).unwrap();
        let (mine, _) = auth.create_session_for(&alice.id, "password");
        let (other, _) = auth.create_session_for(&alice.id, "password");
        let (bobs, _) = auth.create_session_for(&bob.id, "password");
        let keep = auth.session_lookup(&cookie(&mine)).unwrap().key;
        assert_eq!(auth.revoke_others(&alice.id, &keep), 1);
        assert!(auth.session_valid(&cookie(&mine)) && !auth.session_valid(&cookie(&other)));
        assert!(auth.session_valid(&cookie(&bobs)), "another user's browsers are not touched");
    }

    #[test]
    fn a_session_nobody_uses_ends_but_one_in_use_goes_on() {
        let auth = WebAuth::new(Some("hunter2!".into()), false).with_session_idle(Duration::from_millis(80));
        let idle = auth.create_session();
        let busy = auth.create_session();
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(40));
            assert!(auth.session_valid(&cookie(&busy)), "use keeps it alive");
        }
        assert!(!auth.session_valid(&cookie(&idle)), "160 ms without use is over the 80 ms idle time");
    }

    /// The same accounts and session file in a fresh process.
    fn restarted(file: &Path) -> WebAuth {
        WebAuth::with_file(file.to_path_buf(), None, None, false, false).with_saved_sessions(file.with_extension("sessions.json"))
    }

    fn account_dir() -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("adboard-sessions-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("auth.json");
        WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        (dir, file)
    }

    #[test]
    fn a_restart_keeps_browsers_signed_in_and_the_file_holds_no_cookie() {
        let (dir, file) = account_dir();
        let auth = restarted(&file);
        let admin = auth.users().primary_admin().unwrap();
        let (id, csrf) = auth.create_session_for(&admin.id, "passkey");
        let path = file.with_extension("sessions.json");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&id) && !text.contains(&csrf) && text.contains(&session_key(&id)), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }

        let again = restarted(&file);
        let view = again.session_lookup(&cookie(&id)).expect("still signed in");
        assert_eq!((view.csrf, view.method, view.user_id), (csrf, "passkey", admin.id), "an open page's security token still fits");

        // Signing out is on disk at once.
        again.end_session(&cookie(&id));
        assert!(!restarted(&file).session_valid(&cookie(&id)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ended_sessions_do_not_come_back_after_a_restart() {
        let (dir, file) = account_dir();
        let auth = restarted(&file);
        let (alice, _) = auth.create_user(standard("alice")).unwrap();
        let (bob, _) = auth.create_user(standard("bob")).unwrap();
        let (kept, _) = auth.create_session_for(&alice.id, "password");
        let (other, _) = auth.create_session_for(&alice.id, "password");
        let (bobs, _) = auth.create_session_for(&bob.id, "password");
        auth.revoke_others(&alice.id, &session_key(&kept));
        auth.revoke_user(&bob.id);
        let after = restarted(&file);
        assert!(after.session_valid(&cookie(&kept)) && !after.session_valid(&cookie(&other)) && !after.session_valid(&cookie(&bobs)));

        // Changes made while ADBoard was off, or by hand in the user file, count as well.
        let (again, _) = after.create_session_for(&bob.id, "password");
        let offline = UserStore::open(file.with_extension("users.json"), None);
        offline.update(&bob.id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        offline.set_password(&alice.id, "another password", false).unwrap();
        let last = restarted(&file);
        assert!(!last.session_valid(&cookie(&again)), "disabled");
        assert!(!last.session_valid(&cookie(&kept)), "the password is another one now");
        assert_eq!(session_file::read(&file.with_extension("sessions.json")).len(), 0, "and they are gone from the file");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saved_sessions_keep_their_time_limits() {
        let (dir, file) = account_dir();
        let auth = restarted(&file);
        let admin = auth.users().primary_admin().unwrap();
        let path = file.with_extension("sessions.json");
        let hour = 3_600_000;
        let entry = |created: u64, used: u64| StoredSession { user: admin.id.clone(), stamp: admin.password_stamp(), method: "password".into(), created: unix_ms() - created * hour, used: unix_ms() - used * hour };
        let ids = ["fresh", "too-old", "idle-too-long", "from-tomorrow"];
        let saved = [entry(100, 1), entry(721, 1), entry(200, 169), StoredSession { created: unix_ms() + 24 * hour, used: unix_ms() + 24 * hour, ..entry(0, 0) }];
        session_file::write(&path, ids.iter().map(|id| session_key(id)).zip(saved).collect()).unwrap();
        let auth = restarted(&file);
        assert!(auth.session_valid(&cookie("fresh")));
        assert!(!auth.session_valid(&cookie("too-old")), "30 days are the most a session lasts, restarts or not");
        assert!(!auth.session_valid(&cookie("idle-too-long")), "7 days without use end it");
        assert!(auth.session_valid(&cookie("from-tomorrow")), "a clock that was set back does not sign people out");
        assert_eq!(session_file::read(&path).len(), 2);

        // A shorter limit applies to the sessions that are already there.
        let strict = WebAuth::with_file(file.clone(), None, None, false, false).with_session_ttl(Duration::from_secs(3600)).with_saved_sessions(path.clone());
        assert!(!strict.session_valid(&cookie("fresh")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_session_file_starts_empty_and_a_reset_password_ends_what_was_saved() {
        let (dir, file) = account_dir();
        let path = file.with_extension("sessions.json");
        for junk in ["", "{", "[]", r#"{"version":1,"sessions":{"zz":{"user":"x","stamp":"","method":"password","created":1,"used":1}}}"#] {
            std::fs::write(&path, junk).unwrap();
            let auth = restarted(&file);
            assert_eq!(auth.sessions.lock().unwrap().len(), 0, "{junk}");
            assert!(auth.session_valid(&cookie(&auth.create_session())), "and signing in works");
        }
        let id = restarted(&file).create_session();
        assert!(restarted(&file).session_valid(&cookie(&id)));
        let reset = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), true, false).with_saved_sessions(path);
        assert!(!reset.session_valid(&cookie(&id)), "even when the reset sets the same password");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn using_a_session_is_written_down_by_the_housekeeping_not_by_every_request() {
        let (dir, file) = account_dir();
        let auth = restarted(&file);
        let id = auth.create_session();
        let path = file.with_extension("sessions.json");
        let saved = || session_file::read(&path).into_values().next().unwrap().used;
        let first = saved();
        std::thread::sleep(Duration::from_millis(15));
        assert!(auth.session_valid(&cookie(&id)));
        assert_eq!(saved(), first);
        auth.tidy_sessions();
        assert!(saved() > first);
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(15));
        auth.tidy_sessions();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), written, "nothing new, nothing written");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_password_reset_also_turns_two_step_sign_in_off() {
        let (dir, file) = account_dir();
        let auth = restarted(&file);
        let admin = auth.users().primary_admin().unwrap();
        auth.users().set_two_step(&admin.id, true).unwrap();
        assert!(auth.needs_code(&auth.users().primary_admin().unwrap()), "the account alone is enough, with or without its secret");
        assert!(restarted(&file).needs_code(&restarted(&file).users().primary_admin().unwrap()));
        let reset = WebAuth::with_file(file.clone(), None, Some("another-pass".into()), true, false);
        assert!(!reset.needs_code(&reset.users().primary_admin().unwrap()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn changing_the_first_account_persists_and_ends_its_sessions() {
        let file = temp_file();
        let auth = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        assert!(auth.check_login("admin", "first-pass"));
        let id = auth.create_session();
        assert!(auth.set_credentials("ops", "short").is_err());
        auth.set_credentials("ops", "second-pass").unwrap();
        assert!(!auth.session_valid(&cookie(&id)));
        assert!(auth.check_login("ops", "second-pass"));
        assert!(!auth.check_login("admin", "first-pass"));

        // A restart reads the file; the env password no longer applies.
        let restarted = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        assert!(restarted.check_login("ops", "second-pass"));
        assert!(!restarted.check_login("admin", "first-pass"));
        let text = std::fs::read_to_string(file.with_extension("users.json")).unwrap();
        assert!(!text.contains("second-pass"), "password must not be stored in clear");

        // Reset sets the password again and keeps the account an active Global Admin.
        let reset = WebAuth::with_file(file.clone(), Some("ops".into()), Some("third-pass".into()), true, false);
        assert!(reset.check_login("ops", "third-pass") && reset.users().find("ops").unwrap().is_global_admin());
        let _ = std::fs::remove_file(file.with_extension("users.json"));
    }

    #[test]
    fn reset_recovers_a_demoted_and_disabled_admin() {
        let file = temp_file();
        let auth = WebAuth::with_file(file.clone(), None, Some("first-pass".into()), false, false);
        let admin = auth.users().find("admin").unwrap();
        auth.create_user(NewUser { role: Role::GlobalAdmin, ..standard("second") }).unwrap();
        auth.users().update(&admin.id, UserPatch { role: Some(Role::Standard), status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
        let healed = WebAuth::with_file(file.clone(), None, Some("brand-new-pass".into()), true, false);
        let user = healed.users().find("admin").unwrap();
        assert_eq!((user.role, user.status), (Role::GlobalAdmin, Status::Active));
        assert!(healed.check_login("admin", "brand-new-pass"));
        let _ = std::fs::remove_file(file.with_extension("users.json"));
    }

    #[test]
    fn an_old_single_account_install_becomes_a_global_admin_without_touching_its_file() {
        let file = temp_file();
        let text = legacy_file("ops", "old-password");
        std::fs::write(&file, &text).unwrap();
        let auth = WebAuth::with_file(file.clone(), None, None, false, false);
        let ops = auth.users().find("ops").expect("migrated");
        assert_eq!((ops.role, ops.status), (Role::GlobalAdmin, Status::Active));
        assert!(ops.password.is_legacy());
        assert!(!auth.check_login("ops", "wrong-password"));
        assert!(auth.users().find("ops").unwrap().password.is_legacy(), "a failed sign-in changes nothing");
        assert!(auth.check_login("ops", "old-password"));
        assert!(!auth.users().find("ops").unwrap().password.is_legacy(), "upgraded on the first good sign-in");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "auth.json is left exactly as it was");
        assert!(credentials_file_ok(&file));
        assert!(WebAuth::with_file(file.clone(), None, None, false, false).check_login("ops", "old-password"));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(file.with_extension("users.json"));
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
