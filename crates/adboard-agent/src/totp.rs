//! Two-step sign-in: codes from an authenticator app (RFC 6238: SHA-1, 6 digits, 30 seconds) and one-time recovery
//! codes, next to the password (docs/auth.md, "Two-step sign-in").
//!
//! Secrets live in `config/auth.totp.json`, sealed with AES-256-GCM under a key kept in a file of its own
//! (`auth.totp.key`), each bound to its account's id. So a copy of the JSON alone gives nobody a code; somebody who can
//! read the whole folder has both. A secret leaves this module once, to the person setting it up. Recovery codes are
//! random 80-bit values of which only a SHA-256 is kept.
//!
//! A code counts once: the time step it belongs to is remembered, and no step at or before it is accepted again.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::rand::SecureRandom;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::api::tokens_match;
use crate::private_file;
use crate::users::{from_hex, random_hex, sha256_hex, to_hex};

const STEP_SECS: u64 = 30;
/// Steps before and after the current one that still count, for clocks that differ a little.
const SKEW_STEPS: u64 = 1;
const SECRET_BYTES: usize = 20;
pub const RECOVERY_CODES: usize = 10;
/// How long a started set-up, and a sign-in waiting for its code, stay open.
const SETUP_TTL: Duration = Duration::from_secs(10 * 60);
pub const CHALLENGE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_PENDING: usize = 256;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    /// Nonce and sealed secret, in hex.
    secret: String,
    enabled: String,
    /// The newest time step a code was accepted for.
    #[serde(default)]
    last_step: u64,
    /// SHA-256 of the recovery codes that are still unused.
    #[serde(default)]
    recovery: Vec<String>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct TotpFile {
    #[serde(default)]
    version: u32,
    /// Keyed by the account's id.
    #[serde(default)]
    users: HashMap<String, Entry>,
}

struct Setup {
    expires: Instant,
    /// The session that started it; only that one can finish it.
    owner: String,
    user_id: String,
    secret: Vec<u8>,
}

struct Challenge {
    expires: Instant,
    user_id: String,
    /// Says which password the person proved; a new password ends the challenge.
    stamp: String,
}

/// What the page may know about an account's two-step sign-in.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub enabled: bool,
    pub since: Option<String>,
    pub recovery_codes_left: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Code,
    /// A recovery code, now used up; this many are left.
    Recovery(usize),
    /// The right code, but it (or a newer one) was used already.
    Reused,
    Wrong,
}

pub struct TotpStore {
    file: Option<PathBuf>,
    data: Mutex<TotpFile>,
    /// Loaded from its file, or made when the first account turns this on.
    key: Mutex<Option<[u8; 32]>>,
    setups: Mutex<HashMap<String, Setup>>,
    challenges: Mutex<HashMap<String, Challenge>>,
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    ring::rand::SystemRandom::new().fill(&mut bytes).expect("system randomness");
    bytes
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The code for a secret at a moment (seconds since 1970): what an authenticator app shows.
#[cfg(test)]
pub fn code_at(secret: &[u8], unix_secs: u64) -> String {
    code_for_step(secret, unix_secs / STEP_SECS)
}

fn code_for_step(secret: &[u8], step: u64) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let tag = ring::hmac::sign(&key, &step.to_be_bytes());
    let mac = tag.as_ref();
    let at = usize::from(mac[mac.len() - 1] & 0x0f);
    let number = u32::from_be_bytes([mac[at] & 0x7f, mac[at + 1], mac[at + 2], mac[at + 3]]);
    format!("{:06}", number % 1_000_000)
}

/// RFC 4648 base32 without padding, as authenticator apps take it.
pub fn base32(bytes: &[u8]) -> String {
    encode_base32(bytes, b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
}

fn encode_base32(bytes: &[u8], alphabet: &[u8; 32]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(alphabet[(buffer >> bits) as usize & 31] as char);
        }
    }
    if bits > 0 {
        out.push(alphabet[(buffer << (5 - bits)) as usize & 31] as char);
    }
    out
}

/// What the QR code holds. The account name is all it says about this ADBoard.
pub fn setup_uri(username: &str, secret: &str) -> String {
    let name = crate::api::percent_encode(username);
    format!("otpauth://totp/ADBoard:{name}?secret={secret}&issuer=ADBoard&algorithm=SHA1&digits=6&period=30")
}

/// `k7qm-2x9d-...`: 16 characters without the ones people mix up (i, l, o, u).
fn new_recovery_code() -> String {
    let text = encode_base32(&random_bytes::<10>(), b"0123456789abcdefghjkmnpqrstvwxyz");
    text.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).expect("ascii")).collect::<Vec<_>>().join("-")
}

/// Typed by hand: spaces, dashes and capitals do not matter, and o, i, l are read as 0, 1, 1.
fn tidy_recovery(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_lowercase() {
            'o' => '0',
            'i' | 'l' => '1',
            other => other,
        })
        .collect()
}

fn recovery_hash(tidy: &str) -> String {
    sha256_hex(&format!("adboard-recovery:{tidy}"))
}

fn new_recovery_set() -> (Vec<String>, Vec<String>) {
    let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| new_recovery_code()).collect();
    let hashes = codes.iter().map(|c| recovery_hash(&tidy_recovery(c))).collect();
    (codes, hashes)
}

fn make_room<T>(map: &mut HashMap<String, T>, expires: impl Fn(&T) -> Instant) {
    let now = Instant::now();
    map.retain(|_, item| expires(item) > now);
    if map.len() >= MAX_PENDING {
        if let Some(oldest) = map.iter().min_by_key(|(_, item)| expires(item)).map(|(key, _)| key.clone()) {
            map.remove(&oldest);
        }
    }
}

fn seal(key: &[u8; 32], user_id: &str, secret: &[u8]) -> String {
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).expect("32-byte key"));
    let nonce: [u8; NONCE_LEN] = random_bytes();
    let mut data = secret.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(user_id.as_bytes()), &mut data).expect("sealing 20 bytes");
    format!("{}{}", to_hex(&nonce), to_hex(&data))
}

fn open(key: &[u8; 32], user_id: &str, sealed: &str) -> Option<Vec<u8>> {
    let bytes = from_hex(sealed)?;
    let (nonce, data) = bytes.split_at_checked(NONCE_LEN)?;
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let mut data = data.to_vec();
    let plain = key.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::from(user_id.as_bytes()), &mut data).ok()?;
    Some(plain.to_vec())
}

impl TotpStore {
    pub fn with(file: Option<PathBuf>) -> Self {
        let data = file.as_deref().and_then(read_file).unwrap_or_default();
        let key = file.as_deref().and_then(|f| read_key(&key_path(f)));
        if key.is_none() && !data.users.is_empty() {
            tracing::error!("the key for two-step sign-in (config/auth.totp.key) is missing or unreadable: codes cannot be checked. Recovery codes still work, and a Global Admin can turn two-step sign-in off for a person under Users");
        }
        Self { file, data: Mutex::new(data), key: Mutex::new(key), setups: Mutex::default(), challenges: Mutex::default() }
    }

    fn save(&self, data: &TotpFile) -> Result<(), String> {
        let Some(path) = &self.file else { return Ok(()) };
        private_file::write_json(path, &TotpFileRef { version: 1, users: &data.users })
            .map_err(|e| format!("Could not save the two-step sign-in settings to {}: {e}", path.display()))
    }

    /// The sealing key, made and stored on first use.
    fn key_or_new(&self) -> Result<[u8; 32], String> {
        let mut key = self.key.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(key) = *key {
            return Ok(key);
        }
        let fresh: [u8; 32] = random_bytes();
        if let Some(path) = self.file.as_deref().map(key_path) {
            private_file::write(&path, to_hex(&fresh).as_bytes()).map_err(|e| format!("Could not save {}: {e}", path.display()))?;
        }
        *key = Some(fresh);
        Ok(fresh)
    }

    pub fn has(&self, user_id: &str) -> bool {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).users.contains_key(user_id)
    }

    pub fn view(&self, user_id: &str) -> View {
        let data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        match data.users.get(user_id) {
            Some(entry) => View { enabled: true, since: Some(entry.enabled.clone()), recovery_codes_left: entry.recovery.len() },
            None => View { enabled: false, since: None, recovery_codes_left: 0 },
        }
    }

    // ---- turning it on and off ----

    /// Start a set-up: a fresh secret that counts for nothing until [`enable`](Self::enable) proves the app has it.
    /// Returns (set-up id, secret in base32).
    pub fn start_setup(&self, user_id: &str, owner: &str) -> (String, String) {
        let secret = random_bytes::<SECRET_BYTES>().to_vec();
        let text = base32(&secret);
        let id = random_hex(24);
        let mut setups = self.setups.lock().unwrap_or_else(|e| e.into_inner());
        setups.retain(|_, s| s.user_id != user_id || s.owner != owner);
        make_room(&mut setups, |s| s.expires);
        setups.insert(id.clone(), Setup { expires: Instant::now() + SETUP_TTL, owner: owner.into(), user_id: user_id.into(), secret });
        (id, text)
    }

    /// Finish a set-up with a code from the app. Returns the recovery codes, which are shown this once.
    pub fn enable(&self, setup_id: &str, owner: &str, code: &str) -> Result<(String, Vec<String>), String> {
        self.enable_at(setup_id, owner, code, unix_now())
    }

    fn enable_at(&self, setup_id: &str, owner: &str, code: &str, now: u64) -> Result<(String, Vec<String>), String> {
        let (user_id, secret) = {
            let setups = self.setups.lock().unwrap_or_else(|e| e.into_inner());
            let setup = setups.get(setup_id).filter(|s| s.owner == owner && s.expires > Instant::now()).ok_or("This set-up expired. Start again.")?;
            (setup.user_id.clone(), setup.secret.clone())
        };
        let Some(step) = matching_step(&secret, code, now) else {
            return Err(format!(
                "That code did not match. Type the code the app shows now, and check that both clocks are right (this computer says {} UTC).",
                chrono::DateTime::from_timestamp(now as i64, 0).map(|t| t.format("%H:%M:%S").to_string()).unwrap_or_default()
            ));
        };
        let sealed = seal(&self.key_or_new()?, &user_id, &secret);
        let (codes, recovery) = new_recovery_set();
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        if data.users.contains_key(&user_id) {
            return Err("Two-step sign-in is already on. Turn it off first to set it up again.".into());
        }
        let enabled = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        data.users.insert(user_id.clone(), Entry { secret: sealed, enabled, last_step: step, recovery });
        if let Err(error) = self.save(&data) {
            data.users.remove(&user_id);
            return Err(error);
        }
        drop(data);
        self.setups.lock().unwrap_or_else(|e| e.into_inner()).remove(setup_id);
        Ok((user_id, codes))
    }

    /// A new set of recovery codes; the old ones stop working.
    pub fn renew_recovery(&self, user_id: &str) -> Result<Vec<String>, String> {
        let (codes, hashes) = new_recovery_set();
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let entry = data.users.get_mut(user_id).ok_or("Two-step sign-in is off.")?;
        let old = std::mem::replace(&mut entry.recovery, hashes);
        if let Err(error) = self.save(&data) {
            if let Some(entry) = data.users.get_mut(user_id) {
                entry.recovery = old;
            }
            return Err(error);
        }
        Ok(codes)
    }

    /// Turn it off. `false` when it was not on.
    pub fn remove(&self, user_id: &str) -> Result<bool, String> {
        self.challenges.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, c| c.user_id != user_id);
        self.setups.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, s| s.user_id != user_id);
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = data.users.remove(user_id) else { return Ok(false) };
        if let Err(error) = self.save(&data) {
            data.users.insert(user_id.to_string(), entry);
            return Err(error);
        }
        Ok(true)
    }

    // ---- signing in ----

    /// The password was right: remember that while the person looks up the code.
    pub fn start_challenge(&self, user_id: &str, stamp: &str) -> String {
        let id = random_hex(32);
        let mut challenges = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        make_room(&mut challenges, |c| c.expires);
        challenges.insert(id.clone(), Challenge { expires: Instant::now() + CHALLENGE_TTL, user_id: user_id.into(), stamp: stamp.into() });
        id
    }

    /// Whose sign-in this is and which password it was started with. It stays open, so a mistyped code can be corrected.
    pub fn challenge(&self, id: &str) -> Option<(String, String)> {
        let challenges = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        challenges.get(id).filter(|c| c.expires > Instant::now()).map(|c| (c.user_id.clone(), c.stamp.clone()))
    }

    pub fn end_challenge(&self, id: &str) {
        self.challenges.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// Check a code from the app, or a recovery code, and use it up.
    pub fn verify(&self, user_id: &str, input: &str) -> Check {
        self.verify_at(user_id, input, unix_now())
    }

    fn verify_at(&self, user_id: &str, input: &str, now: u64) -> Check {
        let key = *self.key.lock().unwrap_or_else(|e| e.into_inner());
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = data.users.get_mut(user_id) else { return Check::Wrong };
        let check = if is_app_code(input) {
            let Some(secret) = key.and_then(|key| open(&key, user_id, &entry.secret)) else {
                tracing::error!("a two-step sign-in secret cannot be read (config/auth.totp.key does not fit); a recovery code or a reset under Users is needed");
                return Check::Wrong;
            };
            match matching_step(&secret, input, now) {
                None => return Check::Wrong,
                Some(step) if step <= entry.last_step => return Check::Reused,
                Some(step) => entry.last_step = step,
            }
            Check::Code
        } else {
            let hash = recovery_hash(&tidy_recovery(input));
            let Some(index) = entry.recovery.iter().position(|h| tokens_match(h, &hash)) else { return Check::Wrong };
            entry.recovery.remove(index);
            Check::Recovery(entry.recovery.len())
        };
        if let Err(error) = self.save(&data) {
            tracing::error!(%error, "a used sign-in code could not be noted on disk; it would count again after a restart");
        }
        check
    }

    #[cfg(test)]
    pub fn code_now(&self, user_id: &str, steps_ahead: u64) -> String {
        let key = self.key.lock().unwrap().expect("a key");
        let secret = open(&key, user_id, &self.data.lock().unwrap().users[user_id].secret).expect("readable");
        code_at(&secret, unix_now() + steps_ahead * STEP_SECS)
    }

    /// Let the next code count again without waiting half a minute (tests).
    #[cfg(test)]
    pub fn forget_last_step(&self, user_id: &str) {
        self.data.lock().unwrap().users.get_mut(user_id).expect("enabled").last_step = 0;
    }
}

/// Six digits, with the space some apps show in the middle.
pub fn is_app_code(input: &str) -> bool {
    let digits: Vec<char> = input.chars().filter(|c| !c.is_whitespace()).collect();
    digits.len() == 6 && digits.iter().all(char::is_ascii_digit)
}

fn matching_step(secret: &[u8], input: &str, now: u64) -> Option<u64> {
    if !is_app_code(input) {
        return None;
    }
    let typed: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    let current = now / STEP_SECS;
    // Every step is computed, whichever matches. The newest one wins, so a used code cannot hide behind it.
    (current.saturating_sub(SKEW_STEPS)..=current + SKEW_STEPS).filter(|step| tokens_match(&code_for_step(secret, *step), &typed)).max()
}

#[derive(serde::Serialize)]
struct TotpFileRef<'a> {
    version: u32,
    users: &'a HashMap<String, Entry>,
}

fn key_path(file: &Path) -> PathBuf {
    file.with_extension("key")
}

fn read_key(path: &Path) -> Option<[u8; 32]> {
    from_hex(std::fs::read_to_string(path).ok()?.trim())?.try_into().ok()
}

/// An unreadable file is put aside, not overwritten. The accounts it was for still ask for a code (`User::two_step`).
fn read_file(path: &Path) -> Option<TotpFile> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<TotpFile>(&text) {
        Ok(file) => Some(file),
        Err(error) => {
            let aside = path.with_extension("json.unreadable");
            let _ = std::fs::rename(path, &aside);
            tracing::error!(path = %aside.display(), %error, "the two-step sign-in file is not readable and was put aside. The people who use it need a Global Admin to turn it off for them under Users");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("adboard-totp-{}", uuid::Uuid::new_v4().simple())).join("auth.totp.json")
    }

    /// A store with two-step sign-in on for `user`, its secret and its recovery codes. The set-up code is step 100.
    fn enabled(file: Option<PathBuf>, user: &str) -> (TotpStore, Vec<u8>, Vec<String>) {
        let store = TotpStore::with(file);
        let (id, _) = store.start_setup(user, "session");
        let secret = store.setups.lock().unwrap()[&id].secret.clone();
        let (who, codes) = store.enable_at(&id, "session", &code_at(&secret, 3000), 3000).unwrap();
        assert_eq!(who, user);
        (store, secret, codes)
    }

    #[test]
    fn codes_match_the_rfc_6238_table() {
        // Appendix B, SHA-1 (the last six of the eight digits it lists).
        let secret = b"12345678901234567890";
        for (at, code) in [(59, "287082"), (1111111109, "081804"), (1111111111, "050471"), (1234567890, "005924"), (2000000000, "279037"), (20000000000, "353130")] {
            assert_eq!(code_at(secret, at), code, "{at}");
        }
        assert_eq!(base32(secret), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(base32(b"foob"), "MZXW6YQ");
    }

    #[test]
    fn a_set_up_counts_only_after_a_code_proves_it() {
        let store = TotpStore::with(None);
        let (id, text) = store.start_setup("alice", "session");
        assert_eq!(text.len(), 32);
        assert!(!store.has("alice"), "nothing changes until it is confirmed");
        let secret = store.setups.lock().unwrap()[&id].secret.clone();
        let wrong = store.enable_at(&id, "session", "000000", 3000);
        assert!(wrong.is_err() || code_at(&secret, 3000) == "000000");
        assert!(store.enable_at(&id, "another session", &code_at(&secret, 3000), 3000).unwrap_err().contains("expired"));
        let (_, codes) = store.enable_at(&id, "session", &code_at(&secret, 3000), 3000).unwrap();
        assert_eq!(codes.len(), RECOVERY_CODES);
        assert!(store.enable_at(&id, "session", &code_at(&secret, 3030), 3030).is_err(), "a set-up works once");
        assert_eq!(store.verify_at("alice", &code_at(&secret, 3000), 3000), Check::Reused, "the set-up code does not also sign in");
    }

    #[test]
    fn one_step_of_clock_difference_is_fine_and_two_are_not() {
        for (at, expected) in [(3060, Check::Code), (3090, Check::Code), (3120, Check::Code), (3150, Check::Wrong), (3059, Check::Wrong)] {
            let (store, secret, _) = enabled(None, "alice");
            assert_eq!(store.verify_at("alice", &code_at(&secret, 3090), at), expected, "a code of 3090 typed at {at}");
        }
    }

    #[test]
    fn a_code_is_accepted_once_and_so_is_every_older_one() {
        let (store, secret, _) = enabled(None, "alice");
        let (older, code) = (code_at(&secret, 3060), code_at(&secret, 3090));
        assert_eq!(store.verify_at("alice", &format!(" {} {}", &code[..3], &code[3..]), 3090), Check::Code, "the space apps show is fine");
        assert_eq!(store.verify_at("alice", &code, 3090), Check::Reused);
        assert_eq!(store.verify_at("alice", &code, 3115), Check::Reused, "still inside the window");
        assert_eq!(store.verify_at("alice", &older, 3090), Check::Reused, "seen over a shoulder a moment ago");
        assert_eq!(store.verify_at("alice", &code_at(&secret, 3120), 3120), Check::Code);
        assert_eq!(store.verify_at("bob", &code_at(&secret, 3150), 3150), Check::Wrong);
    }

    #[test]
    fn a_recovery_code_works_once_however_it_is_typed() {
        let (store, _, codes) = enabled(None, "alice");
        assert_eq!(codes[0].len(), 19, "{}", codes[0]);
        assert_eq!(store.verify_at("alice", &codes[0].to_uppercase().replace('-', " "), 3000), Check::Recovery(9));
        assert_eq!(store.verify_at("alice", &codes[0], 3000), Check::Wrong);
        assert_eq!(store.verify_at("alice", "", 3000), Check::Wrong);
        let fresh = store.renew_recovery("alice").unwrap();
        assert_eq!(store.verify_at("alice", &codes[1], 3000), Check::Wrong, "a new set replaces the old one");
        assert_eq!(store.verify_at("alice", &fresh[1], 3000), Check::Recovery(9));
        assert_eq!(tidy_recovery("OIL-0"), "0110");
    }

    #[test]
    fn a_restart_keeps_used_codes_used_and_the_file_gives_nothing_away() {
        let file = temp();
        let (store, secret, codes) = enabled(Some(file.clone()), "alice");
        assert_eq!(store.verify_at("alice", &code_at(&secret, 3090), 3090), Check::Code);
        assert_eq!(store.verify_at("alice", &codes[0], 3090), Check::Recovery(9));
        let text = std::fs::read_to_string(&file).unwrap();
        for private in [base32(&secret), to_hex(&secret), codes[1].clone(), tidy_recovery(&codes[1])] {
            assert!(!text.contains(&private));
        }
        let restarted = TotpStore::with(Some(file.clone()));
        assert_eq!(restarted.verify_at("alice", &code_at(&secret, 3090), 3090), Check::Reused);
        assert_eq!(restarted.verify_at("alice", &codes[0], 3090), Check::Wrong);
        assert_eq!(restarted.verify_at("alice", &code_at(&secret, 3120), 3120), Check::Code);
        assert_eq!(restarted.view("alice").recovery_codes_left, 9);
        #[cfg(unix)]
        for path in [file.clone(), key_path(&file)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn a_lost_key_or_a_swapped_entry_never_accepts_a_code_but_recovery_codes_still_work() {
        let file = temp();
        let (_, secret, codes) = enabled(Some(file.clone()), "alice");
        // Alice's sealed secret filed under Bob: it is bound to her id.
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("\"alice\"", "\"bob\"")).unwrap();
        assert_eq!(TotpStore::with(Some(file.clone())).verify_at("bob", &code_at(&secret, 3090), 3090), Check::Wrong);
        std::fs::write(&file, text).unwrap();
        std::fs::remove_file(key_path(&file)).unwrap();
        let store = TotpStore::with(Some(file.clone()));
        assert!(store.has("alice"), "still asked for");
        assert_eq!(store.verify_at("alice", &code_at(&secret, 3090), 3090), Check::Wrong);
        assert_eq!(store.verify_at("alice", &codes[3], 3090), Check::Recovery(9));
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn an_unreadable_file_is_put_aside() {
        let file = temp();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{\"users\": [oops").unwrap();
        let store = TotpStore::with(Some(file.clone()));
        assert!(!store.has("alice") && !file.exists() && file.with_extension("json.unreadable").exists());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn a_challenge_knows_whose_it_is_until_it_ends() {
        let (store, _, _) = enabled(None, "alice");
        let id = store.start_challenge("alice", "stamp");
        assert_eq!(store.challenge(&id), Some(("alice".into(), "stamp".into())));
        assert_eq!(store.challenge("nonsense"), None);
        store.end_challenge(&id);
        assert_eq!(store.challenge(&id), None);
        let id = store.start_challenge("alice", "stamp");
        assert!(store.remove("alice").unwrap() && !store.has("alice"));
        assert_eq!(store.challenge(&id), None, "turning it off ends the sign-ins that wait for a code");
        assert!(!store.remove("alice").unwrap());
        assert!(setup_uri("a b", "XYZ").starts_with("otpauth://totp/ADBoard:a%20b?secret=XYZ&"));
    }
}
