//! Signed-in browsers across a restart: `config/auth.sessions.json`, readable by the owner only.
//!
//! It holds the SHA-256 of each session cookie, never a cookie, so the file signs nobody in. Each entry names its account
//! and carries a stamp of the password it was made under (`User::password_stamp`): when the two no longer fit, the
//! session is not taken up again. `web_auth.rs` decides what is still good.

use std::collections::BTreeMap;
use std::path::Path;

use crate::private_file;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredSession {
    /// Account id.
    pub user: String,
    pub stamp: String,
    /// `password` or `passkey`.
    pub method: String,
    /// Milliseconds since 1970.
    pub created: u64,
    pub used: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SessionFile {
    version: u32,
    /// Keyed by the SHA-256 of the cookie value.
    sessions: BTreeMap<String, StoredSession>,
}

/// The saved sessions. A file that is missing gives none; one that cannot be read gives none and a warning.
pub fn read(path: &Path) -> BTreeMap<String, StoredSession> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "the signed-in browsers could not be read; everyone signs in again");
            return BTreeMap::new();
        }
    };
    match serde_json::from_str::<SessionFile>(&text) {
        Ok(mut file) => {
            file.sessions.retain(|key, _| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()));
            file.sessions
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "the file of signed-in browsers is damaged; everyone signs in again");
            BTreeMap::new()
        }
    }
}

pub fn write(path: &Path, sessions: BTreeMap<String, StoredSession>) -> std::io::Result<()> {
    private_file::write_json(path, &SessionFile { version: 1, sessions })
}
