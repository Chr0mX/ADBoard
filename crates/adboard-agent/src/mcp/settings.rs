//! The MCP server's settings: what the web page saves (`config/mcp.settings.json`) and what the environment says.
//! **The environment wins**, field by field: a value set there is shown read-only. A saved change applies to the
//! next request, with no restart.

use crate::access_settings::Source;
use crate::api::tokens_match;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

pub const VAR_ENABLED: &str = "ADBOARD_MCP";
pub const VAR_CONTROL: &str = "ADBOARD_MCP_CONTROL";
pub const VAR_REMOTE: &str = "ADBOARD_MCP_REMOTE";
pub const VAR_USER: &str = "ADBOARD_MCP_USER";
pub const VAR_TOKEN: &str = "ADBOARD_MCP_TOKEN";

/// Shortest token accepted from the environment: a short one can be guessed. The page makes 64-character ones.
pub const MIN_TOKEN_CHARS: usize = 16;

/// What the web page saves. The token itself is never stored, only its SHA-256.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub enabled: bool,
    pub control: bool,
    pub remote: bool,
    /// The account the token acts as.
    pub user_id: String,
    pub token_sha256: String,
    /// When the token was made (ms since 1970).
    pub token_created_at: Option<u64>,
}

/// Sizes a client may ask for. From the environment only.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Screenshots are scaled down until neither side is longer than this.
    pub snapshot_max_px: u32,
    pub snapshot_max_bytes: usize,
    pub max_file_bytes: u64,
    /// Most bytes of a file one `read_file` answer carries.
    pub max_inline_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            snapshot_max_px: 2048,
            snapshot_max_bytes: 4 * 1024 * 1024,
            max_file_bytes: 256 * 1024 * 1024,
            max_inline_bytes: 4 * 1024 * 1024,
        }
    }
}

/// The environment's say (`ADBOARD_MCP*`), read once at start.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub enabled: Option<bool>,
    pub control: Option<bool>,
    pub remote: Option<bool>,
    pub user: Option<String>,
    pub token: Option<String>,
    pub limits: Limits,
}

impl Env {
    pub fn from_env() -> Self {
        let text = |name: &str| {
            crate::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let flag = |name: &str| text(name).map(|_| crate::env::truthy(name));
        let number = |name: &str, default: u64, low: u64, high: u64| {
            text(name)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(default)
                .clamp(low, high)
        };
        let defaults = Limits::default();
        Self {
            enabled: flag("MCP"),
            control: flag("MCP_CONTROL"),
            remote: flag("MCP_REMOTE"),
            user: text("MCP_USER"),
            token: text("MCP_TOKEN"),
            limits: Limits {
                snapshot_max_px: number(
                    "MCP_SNAPSHOT_MAX_PX",
                    u64::from(defaults.snapshot_max_px),
                    320,
                    4096,
                ) as u32,
                snapshot_max_bytes: number(
                    "MCP_SNAPSHOT_MAX_BYTES",
                    defaults.snapshot_max_bytes as u64,
                    64 * 1024,
                    16 * 1024 * 1024,
                ) as usize,
                max_file_bytes: number(
                    "MCP_MAX_FILE_BYTES",
                    defaults.max_file_bytes,
                    1,
                    crate::uploads::MAX_UPLOAD_BYTES,
                ),
                max_inline_bytes: number(
                    "MCP_MAX_INLINE_DOWNLOAD_BYTES",
                    defaults.max_inline_bytes,
                    1024,
                    16 * 1024 * 1024,
                ),
            },
        }
    }
}

/// How a presented token is checked. Never printed.
#[derive(Clone)]
pub enum Token {
    /// From the environment.
    Plain(String),
    /// Made on the web page: only its hash is kept.
    Sha256(String),
}

impl Token {
    pub fn matches(&self, presented: &str) -> bool {
        match self {
            Token::Plain(token) => tokens_match(presented, token),
            Token::Sha256(hash) => tokens_match(&crate::users::sha256_hex(presented), hash),
        }
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(…)")
    }
}

/// The account the token acts as: by name from the environment, by id from the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Account {
    Name(String),
    Id(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Sources {
    pub enabled: Source,
    pub control: Source,
    pub remote: Source,
    pub account: Source,
    pub token: Source,
}

/// The saved values and the environment put together.
#[derive(Clone, Debug)]
pub struct Effective {
    pub enabled: bool,
    pub control: bool,
    pub remote: bool,
    pub account: Option<Account>,
    pub token: Option<Token>,
    /// Why the configured token cannot be used.
    pub token_problem: Option<String>,
    pub sources: Sources,
}

pub fn resolve(env: &Env, saved: &Saved) -> Effective {
    let flag = |var: &'static str, env: Option<bool>, saved: bool| match env {
        Some(value) => (value, Source::Env(var)),
        None => (
            saved,
            if saved {
                Source::Saved
            } else {
                Source::Default
            },
        ),
    };
    let (enabled, enabled_source) = flag(VAR_ENABLED, env.enabled, saved.enabled);
    let (control, control_source) = flag(VAR_CONTROL, env.control, saved.control);
    let (remote, remote_source) = flag(VAR_REMOTE, env.remote, saved.remote);
    let (account, account_source) = match &env.user {
        Some(name) => (Some(Account::Name(name.clone())), Source::Env(VAR_USER)),
        None if !saved.user_id.is_empty() => {
            (Some(Account::Id(saved.user_id.clone())), Source::Saved)
        }
        None => (None, Source::Default),
    };
    let (token, token_problem, token_source) = match &env.token {
        Some(token) if token.chars().count() >= MIN_TOKEN_CHARS => (
            Some(Token::Plain(token.clone())),
            None,
            Source::Env(VAR_TOKEN),
        ),
        Some(_) => (
            None,
            Some(format!(
                "{VAR_TOKEN} must be at least {MIN_TOKEN_CHARS} characters."
            )),
            Source::Env(VAR_TOKEN),
        ),
        None if !saved.token_sha256.is_empty() => (
            Some(Token::Sha256(saved.token_sha256.clone())),
            None,
            Source::Saved,
        ),
        None => (None, Some("No token yet.".to_string()), Source::Default),
    };
    Effective {
        enabled,
        control,
        remote,
        account,
        token,
        token_problem,
        sources: Sources {
            enabled: enabled_source,
            control: control_source,
            remote: remote_source,
            account: account_source,
            token: token_source,
        },
    }
}

/// What a request is served with, taken when it arrives.
#[derive(Clone, Debug)]
pub struct Settings {
    pub token: Token,
    pub account: Option<Account>,
    /// Allow input, live macro runs and file transfers.
    pub control: bool,
    /// Accept clients other than this computer.
    pub remote: bool,
    pub limits: Limits,
}

/// The settings in force, swapped whole when the page saves. `None` means `/mcp` is off.
pub struct McpConfig {
    env: Env,
    file: Option<PathBuf>,
    saved: Mutex<Saved>,
    current: RwLock<Option<Arc<Settings>>>,
}

impl Default for McpConfig {
    /// Off, and nothing on disk.
    fn default() -> Self {
        Self::new(Env::default(), None)
    }
}

impl McpConfig {
    pub fn new(env: Env, file: Option<PathBuf>) -> Self {
        let saved = match file.as_deref().map(std::fs::read) {
            Some(Ok(bytes)) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(target: "mcp", %error, "the saved MCP settings cannot be read; MCP stays off until saved again");
                Saved::default()
            }),
            _ => Saved::default(),
        };
        let config = Self {
            env,
            file,
            saved: Mutex::new(saved),
            current: RwLock::new(None),
        };
        config.apply(&config.saved());
        config
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    pub fn saved(&self) -> Saved {
        self.saved.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn effective(&self) -> Effective {
        resolve(&self.env, &self.saved())
    }

    pub fn current(&self) -> Option<Arc<Settings>> {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn apply(&self, saved: &Saved) {
        let effective = resolve(&self.env, saved);
        let next = effective.token.filter(|_| effective.enabled).map(|token| {
            Arc::new(Settings {
                token,
                account: effective.account,
                control: effective.control,
                remote: effective.remote,
                limits: self.env.limits,
            })
        });
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = next;
    }

    /// Change the saved values: the file first, so a failed write changes nothing, then what requests are served.
    pub fn update(&self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = saved.clone();
        change(&mut next);
        if let Some(file) = &self.file {
            crate::access_settings::save(file, &next)
                .map_err(|e| format!("Could not save the settings to {}: {e}", file.display()))?;
        }
        *saved = next;
        self.apply(&saved);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz";

    #[test]
    fn mcp_is_off_until_it_is_switched_on_and_has_a_token() {
        let config = McpConfig::default();
        assert!(config.current().is_none());
        config.update(|s| s.enabled = true).unwrap();
        assert!(config.current().is_none(), "on, but with no token");
        config
            .update(|s| s.token_sha256 = crate::users::sha256_hex(TOKEN))
            .unwrap();
        let running = config.current().expect("running");
        assert!(running.token.matches(TOKEN) && !running.token.matches("something else entirely"));
        assert!(!running.control && !running.remote);
        config.update(|s| s.enabled = false).unwrap();
        assert!(config.current().is_none());
    }

    #[test]
    fn the_environment_wins_field_by_field() {
        let env = Env {
            enabled: Some(true),
            control: Some(false),
            user: Some("ops".into()),
            token: Some(TOKEN.into()),
            ..Env::default()
        };
        let saved = Saved {
            control: true,
            remote: true,
            user_id: "u1".into(),
            token_sha256: crate::users::sha256_hex("other"),
            ..Saved::default()
        };
        let effective = resolve(&env, &saved);
        assert!(effective.enabled && !effective.control && effective.remote);
        assert_eq!(effective.account, Some(Account::Name("ops".into())));
        assert!(effective.token.unwrap().matches(TOKEN));
        assert_eq!(effective.sources.control, Source::Env(VAR_CONTROL));
        assert_eq!(effective.sources.remote, Source::Saved);

        // Switched off in the environment stays off, and a short token is no token.
        assert!(
            !resolve(
                &Env {
                    enabled: Some(false),
                    ..Env::default()
                },
                &Saved {
                    enabled: true,
                    ..Saved::default()
                }
            )
            .enabled
        );
        let short = resolve(
            &Env {
                token: Some("short".into()),
                ..Env::default()
            },
            &saved,
        );
        assert!(short.token.is_none() && short.token_problem.unwrap().contains("16"));
    }

    #[test]
    fn saved_settings_survive_a_restart_and_hold_no_token() {
        let dir =
            std::env::temp_dir().join(format!("adboard-mcp-cfg-{}", uuid::Uuid::new_v4().simple()));
        let file = dir.join("mcp.settings.json");
        let config = McpConfig::new(Env::default(), Some(file.clone()));
        config
            .update(|s| {
                *s = Saved {
                    enabled: true,
                    user_id: "u1".into(),
                    token_sha256: crate::users::sha256_hex(TOKEN),
                    ..Saved::default()
                }
            })
            .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(TOKEN), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let again = McpConfig::new(Env::default(), Some(file));
        assert!(again.current().expect("still on").token.matches(TOKEN));
        let _ = std::fs::remove_dir_all(dir);
    }
}
