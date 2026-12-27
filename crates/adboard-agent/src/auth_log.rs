//! Append-only sign-in audit log (`logs/auth.jsonl`, one JSON object per line).
//!
//! Records who tried to sign in, how, from which address (the resolved client address, the raw
//! socket address and the forwarded header, with a flag saying whether that header was believed)
//! and what happened. It never receives passwords, hashes, session ids or WebAuthn payloads: the
//! callers only hand over the short fields below. Files rotate by size (`ADBOARD_AUTH_LOG_MAX_MB`,
//! `ADBOARD_AUTH_LOG_KEEP`). Without a file (tests) the newest entries are kept in memory.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const LOGIN_SUCCESS: &str = "login_success";
pub const LOGIN_FAILED: &str = "login_failed";
pub const LOGOUT: &str = "logout";
pub const PASSKEY_REGISTERED: &str = "passkey_registered";
pub const PASSKEY_REMOVED: &str = "passkey_removed";
pub const PASSKEY_LOGIN_SUCCESS: &str = "passkey_login_success";
pub const PASSKEY_LOGIN_FAILED: &str = "passkey_login_failed";
pub const PASSWORD_CHANGED: &str = "password_changed";
/// The password was right and a code is needed next.
pub const CODE_ASKED: &str = "code_asked";
pub const CODE_FAILED: &str = "code_failed";
pub const RECOVERY_CODE_USED: &str = "recovery_code_used";
pub const RECOVERY_CODES_RENEWED: &str = "recovery_codes_renewed";
pub const TWO_STEP_ENABLED: &str = "two_step_enabled";
pub const TWO_STEP_DISABLED: &str = "two_step_disabled";
/// An admin turned it off for somebody.
pub const TWO_STEP_RESET: &str = "two_step_reset";
pub const RATE_LIMITED: &str = "rate_limited";
pub const LOCALHOST_BYPASS: &str = "localhost_bypass";
pub const SETTINGS_CHANGED: &str = "settings_changed";
pub const USER_CREATED: &str = "user_created";
pub const USER_UPDATED: &str = "user_updated";
pub const USER_DISABLED: &str = "user_disabled";
pub const USER_ENABLED: &str = "user_enabled";
pub const USER_DELETED: &str = "user_deleted";
pub const PASSWORD_RESET: &str = "password_reset";
pub const PASSKEY_REVOKED: &str = "passkey_revoked";
pub const GROUP_CREATED: &str = "group_created";
pub const GROUP_UPDATED: &str = "group_updated";
pub const GROUP_DELETED: &str = "group_deleted";
pub const PHONE_GROUP_ADDED: &str = "phone_group_added";
pub const PHONE_GROUP_REMOVED: &str = "phone_group_removed";
pub const PHONE_UPDATED: &str = "phone_updated";
pub const PERMISSION_GRANTED: &str = "permission_granted";
pub const PERMISSION_CHANGED: &str = "permission_changed";
pub const PERMISSION_REVOKED: &str = "permission_revoked";
pub const ACCESS_DENIED: &str = "access_denied";
/// Somebody changed or controlled a phone (reboot, delete, shell, install, macro run…). Who, what, which phone; never content.
pub const DEVICE_ACTION: &str = "device_action";
/// Somebody moved, saved, downloaded or deleted a file (phone or Files folder).
pub const FILE_ACTION: &str = "file_action";

pub const EVENTS: [&str; 37] = [
    LOGIN_SUCCESS,
    LOGIN_FAILED,
    LOGOUT,
    PASSKEY_REGISTERED,
    PASSKEY_REMOVED,
    PASSKEY_LOGIN_SUCCESS,
    PASSKEY_LOGIN_FAILED,
    PASSWORD_CHANGED,
    CODE_ASKED,
    CODE_FAILED,
    RECOVERY_CODE_USED,
    RECOVERY_CODES_RENEWED,
    TWO_STEP_ENABLED,
    TWO_STEP_DISABLED,
    TWO_STEP_RESET,
    RATE_LIMITED,
    LOCALHOST_BYPASS,
    SETTINGS_CHANGED,
    USER_CREATED,
    USER_UPDATED,
    USER_DISABLED,
    USER_ENABLED,
    USER_DELETED,
    PASSWORD_RESET,
    PASSKEY_REVOKED,
    GROUP_CREATED,
    GROUP_UPDATED,
    GROUP_DELETED,
    PHONE_GROUP_ADDED,
    PHONE_GROUP_REMOVED,
    PHONE_UPDATED,
    PERMISSION_GRANTED,
    PERMISSION_CHANGED,
    PERMISSION_REVOKED,
    ACCESS_DENIED,
    DEVICE_ACTION,
    FILE_ACTION,
];

const MEMORY_ENTRIES: usize = 2000;
const MAX_PAGE: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    /// ISO 8601, UTC.
    pub ts: String,
    pub event: String,
    /// `password`, `passkey` or `localhost_bypass`.
    pub method: String,
    pub username: String,
    /// The visitor's address as ADBoard resolved it.
    pub client_ip: String,
    /// The TCP peer's address.
    pub socket_ip: String,
    /// The forwarding header as received (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded: Option<String>,
    /// True only when that header came from a configured proxy and was used.
    pub proxy_trusted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Who did it, when that is somebody other than `username` (an admin changing another account).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// What it was done to: a user, group or phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What was attempted (for `access_denied`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

impl Entry {
    pub fn new(event: &str, method: &str, username: &str, client: &crate::proxy::ClientInfo) -> Self {
        Self {
            ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            event: event.to_string(),
            method: method.to_string(),
            username: clean(username, 64),
            client_ip: client.ip_text(),
            socket_ip: client.socket_text(),
            forwarded: client.forwarded_raw.as_deref().map(|v| clean(v, 256)),
            proxy_trusted: client.proxy_trusted,
            user_agent: None,
            reason: None,
            actor: None,
            target: None,
            action: None,
        }
    }

    pub fn by(mut self, actor: &str) -> Self {
        self.actor = Some(clean(actor, 64));
        self
    }

    pub fn on(mut self, target: &str) -> Self {
        self.target = Some(clean(target, 120));
        self
    }

    pub fn doing(mut self, action: &str) -> Self {
        self.action = Some(clean(action, 80));
        self
    }

    /// The browser's user agent, when the caller kept the header value instead of the whole map.
    pub fn agent_value(mut self, value: Option<&axum::http::HeaderValue>) -> Self {
        self.user_agent = value.and_then(|v| v.to_str().ok()).map(|v| clean(v, 200)).filter(|v| !v.is_empty());
        self
    }

    pub fn agent(mut self, headers: &axum::http::HeaderMap) -> Self {
        self.user_agent = headers
            .get(axum::http::header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(|v| clean(v, 200))
            .filter(|v| !v.is_empty());
        self
    }

    pub fn why(mut self, reason: &str) -> Self {
        self.reason = Some(clean(reason, 400));
        self
    }
}

/// No control characters (log injection), bounded length.
fn clean(value: &str, max: usize) -> String {
    value.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

#[derive(Default, Clone, Debug)]
pub struct Query {
    pub event: Option<String>,
    pub user: Option<String>,
    pub ip: Option<String>,
    pub page: usize,
    pub size: usize,
}

#[derive(serde::Serialize)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub total: usize,
    pub page: usize,
    pub size: usize,
}

struct State {
    memory: VecDeque<Entry>,
    bypass_seen: HashMap<String, Instant>,
    denied_seen: HashMap<String, Instant>,
}

pub struct AuthLog {
    file: Option<PathBuf>,
    max_bytes: u64,
    keep: usize,
    bypass_window: Duration,
    state: Mutex<State>,
}

impl AuthLog {
    pub fn memory() -> Self {
        Self::with(None, 5 * 1024 * 1024, 5, Duration::from_secs(600))
    }

    pub fn with(file: Option<PathBuf>, max_bytes: u64, keep: usize, bypass_window: Duration) -> Self {
        if let Some(parent) = file.as_ref().and_then(|f| f.parent()) {
            let _ = std::fs::create_dir_all(parent);
        }
        Self {
            file,
            max_bytes: max_bytes.max(1024),
            keep: keep.clamp(1, 50),
            bypass_window,
            state: Mutex::new(State { memory: VecDeque::new(), bypass_seen: HashMap::new(), denied_seen: HashMap::new() }),
        }
    }

    pub fn from_env() -> Self {
        let number = |name: &str, default: u64| crate::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default);
        let file = crate::env::var("AUTH_LOG_FILE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::data_dir::logs_dir().join("auth.jsonl"));
        Self::with(
            Some(file),
            number("AUTH_LOG_MAX_MB", 5) * 1024 * 1024,
            number("AUTH_LOG_KEEP", 5) as usize,
            Duration::from_secs(number("AUTH_LOG_BYPASS_WINDOW_SECS", 600)),
        )
    }

    pub fn record(&self, entry: Entry) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &self.file {
            Some(path) => {
                if let Err(error) = self.append(path, &entry) {
                    tracing::warn!(path = %path.display(), %error, "could not write the auth log");
                }
            }
            None => {
                state.memory.push_back(entry);
                while state.memory.len() > MEMORY_ENTRIES {
                    state.memory.pop_front();
                }
            }
        }
    }

    /// One `localhost_bypass` line per address per window, so a page full of media requests is one entry.
    pub fn record_bypass(&self, entry: Entry) {
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let window = self.bypass_window;
            state.bypass_seen.retain(|_, seen| now.duration_since(*seen) < window);
            if state.bypass_seen.contains_key(&entry.client_ip) {
                return;
            }
            if state.bypass_seen.len() > 256 {
                state.bypass_seen.clear();
            }
            state.bypass_seen.insert(entry.client_ip.clone(), now);
        }
        self.record(entry);
    }

    /// One `access_denied` line per user, target and action per window, so a page that keeps asking (a poll, a retry loop)
    /// is one entry, not thousands. Returns whether it was written.
    pub fn record_denied(&self, entry: Entry) -> bool {
        const WINDOW: Duration = Duration::from_secs(60);
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            state.denied_seen.retain(|_, seen| now.duration_since(*seen) < WINDOW);
            let key = format!("{}|{}|{}", entry.username, entry.target.as_deref().unwrap_or(""), entry.action.as_deref().unwrap_or(""));
            if state.denied_seen.contains_key(&key) {
                return false;
            }
            if state.denied_seen.len() > 1024 {
                state.denied_seen.clear();
            }
            state.denied_seen.insert(key, now);
        }
        self.record(entry);
        true
    }

    fn append(&self, path: &Path, entry: &Entry) -> std::io::Result<()> {
        if std::fs::metadata(path).map(|m| m.len() >= self.max_bytes).unwrap_or(false) {
            self.rotate(path);
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
        line.push('\n');
        options.open(path)?.write_all(line.as_bytes())
    }

    fn numbered(path: &Path, n: usize) -> PathBuf {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("auth");
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jsonl");
        path.with_file_name(format!("{stem}.{n}.{ext}"))
    }

    fn rotate(&self, path: &Path) {
        let _ = std::fs::remove_file(Self::numbered(path, self.keep - 1));
        for n in (1..self.keep.saturating_sub(1)).rev() {
            let _ = std::fs::rename(Self::numbered(path, n), Self::numbered(path, n + 1));
        }
        if self.keep > 1 {
            let _ = std::fs::rename(path, Self::numbered(path, 1));
        } else {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Newest first; each filter is a case-insensitive "contains" (`event` is exact).
    pub fn query(&self, query: &Query) -> Page {
        let size = if query.size == 0 { 50 } else { query.size.min(MAX_PAGE) };
        let page = query.page.max(1);
        let mut all: Vec<Entry> = Vec::new();
        match &self.file {
            Some(path) => {
                let mut files = vec![path.clone()];
                files.extend((1..self.keep).map(|n| Self::numbered(path, n)));
                for file in files {
                    if let Ok(text) = std::fs::read_to_string(&file) {
                        all.extend(text.lines().rev().filter_map(|line| serde_json::from_str::<Entry>(line).ok()));
                    }
                }
            }
            None => {
                let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                all.extend(state.memory.iter().rev().cloned());
            }
        }
        let contains = |hay: &str, needle: &Option<String>| match needle.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => hay.to_lowercase().contains(&n.to_lowercase()),
            None => true,
        };
        let filtered: Vec<Entry> = all
            .into_iter()
            .filter(|e| query.event.as_deref().filter(|v| !v.is_empty()).is_none_or(|v| e.event == v))
            .filter(|e| contains(&e.username, &query.user))
            .filter(|e| contains(&e.client_ip, &query.ip) || contains(&e.socket_ip, &query.ip))
            .collect();
        let total = filtered.len();
        let entries = filtered.into_iter().skip((page - 1) * size).take(size).collect();
        Page { entries, total, page, size }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::{ProxyConfig, Trust};
    use axum::http::HeaderMap;
    use std::net::SocketAddr;

    fn client(ip: &str, headers: &HeaderMap) -> crate::proxy::ClientInfo {
        let cfg = ProxyConfig { trust: Trust::parse("loopback"), ..ProxyConfig::default() };
        cfg.resolve(Some(SocketAddr::new(ip.parse().unwrap(), 4000)), headers)
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("adboard-authlog-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn entries_carry_both_addresses_and_the_trust_flag() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "203.0.113.9".parse().unwrap());
        headers.insert("user-agent", "Test/1.0\u{0007}".parse().unwrap_or("Test/1.0".parse().unwrap()));
        let log = AuthLog::memory();
        log.record(Entry::new(LOGIN_FAILED, "password", "adm\nin", &client("127.0.0.1", &headers)).agent(&headers).why("wrong password"));
        log.record(Entry::new(LOGIN_FAILED, "password", "admin", &client("198.51.100.4", &headers)));
        let page = log.query(&Query::default());
        assert_eq!(page.total, 2);
        let spoofed = &page.entries[0];
        assert_eq!((spoofed.client_ip.as_str(), spoofed.socket_ip.as_str(), spoofed.proxy_trusted), ("198.51.100.4", "198.51.100.4", false));
        assert_eq!(spoofed.forwarded.as_deref(), Some("203.0.113.9"));
        let proxied = &page.entries[1];
        assert_eq!((proxied.client_ip.as_str(), proxied.socket_ip.as_str(), proxied.proxy_trusted), ("203.0.113.9", "127.0.0.1", true));
        assert_eq!(proxied.username, "admin", "control characters are stripped");
        assert_eq!(proxied.reason.as_deref(), Some("wrong password"));
        assert!(chrono::DateTime::parse_from_rfc3339(&proxied.ts).is_ok() && proxied.ts.ends_with('Z'));
    }

    #[test]
    fn bypass_lines_are_deduplicated_per_address() {
        let log = AuthLog::memory();
        let info = client("127.0.0.1", &HeaderMap::new());
        for _ in 0..50 {
            log.record_bypass(Entry::new(LOCALHOST_BYPASS, "localhost_bypass", "local", &info));
        }
        assert_eq!(log.query(&Query::default()).total, 1);
        let other = client("::1", &HeaderMap::new());
        log.record_bypass(Entry::new(LOCALHOST_BYPASS, "localhost_bypass", "local", &other));
        assert_eq!(log.query(&Query::default()).total, 2);
        let quick = AuthLog::with(None, 1024, 1, Duration::from_millis(0));
        quick.record_bypass(Entry::new(LOCALHOST_BYPASS, "localhost_bypass", "local", &info));
        quick.record_bypass(Entry::new(LOCALHOST_BYPASS, "localhost_bypass", "local", &info));
        assert_eq!(quick.query(&Query::default()).total, 2, "an expired window logs again");
    }

    #[test]
    fn filters_and_pages() {
        let log = AuthLog::memory();
        for i in 0..7 {
            let info = client(if i % 2 == 0 { "198.51.100.4" } else { "192.0.2.8" }, &HeaderMap::new());
            let event = if i % 3 == 0 { LOGIN_SUCCESS } else { LOGIN_FAILED };
            log.record(Entry::new(event, "password", if i < 4 { "Alice" } else { "bob" }, &info));
        }
        let by_event = log.query(&Query { event: Some(LOGIN_SUCCESS.into()), ..Default::default() });
        assert_eq!(by_event.total, 3);
        let by_user = log.query(&Query { user: Some("ALI".into()), ..Default::default() });
        assert_eq!(by_user.total, 4);
        let by_ip = log.query(&Query { ip: Some("192.0.2".into()), ..Default::default() });
        assert_eq!(by_ip.total, 3);
        let first = log.query(&Query { page: 1, size: 3, ..Default::default() });
        let third = log.query(&Query { page: 3, size: 3, ..Default::default() });
        assert_eq!((first.entries.len(), third.entries.len(), first.total), (3, 1, 7));
        assert!(first.entries[0].ts >= third.entries[0].ts, "newest first");
    }

    #[test]
    fn the_file_log_rotates_and_is_read_back_across_files() {
        let d = dir("rotate");
        let path = d.join("auth.jsonl");
        let log = AuthLog::with(Some(path.clone()), 1024, 3, Duration::from_secs(60));
        let info = client("198.51.100.4", &HeaderMap::new());
        for i in 0..40 {
            log.record(Entry::new(LOGIN_FAILED, "password", &format!("user{i}"), &info).why("wrong password, filler filler filler"));
        }
        assert!(path.exists() && AuthLog::numbered(&path, 1).exists());
        assert!(!AuthLog::numbered(&path, 3).exists(), "only `keep` files are kept");
        let page = log.query(&Query { size: 200, ..Default::default() });
        assert!(page.total > 10 && page.total < 40, "old files fell off: {}", page.total);
        assert_eq!(page.entries[0].username, "user39");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
