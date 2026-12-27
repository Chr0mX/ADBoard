//! Notifications to browsers (Web Push), also when no page is open.
//!
//! A browser that says yes gets an address at its own push service (Google, Mozilla, Apple, Microsoft). ADBoard posts
//! there: encrypted for that browser (RFC 8291, aes128gcm), so the service cannot read the text, and signed with a key
//! pair made here (VAPID, RFC 8292), so nobody else can use the address. Browsers offer this on https and on localhost
//! only. `config/push.json` (owner-only) holds the key pair and the addresses; an address counts as a secret and is never
//! sent to a page or a log.
//!
//! Events are for Global Admins, so a subscription belongs to the account that made it and ends when that account is no
//! longer an active Global Admin.

use std::path::PathBuf;
use std::sync::Mutex;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use ring::{aead, agreement, hmac};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::channels::text_body;
use super::clip;
use super::http::{deliver, Backoff, Request};
use crate::events::{Event, Severity};
use crate::private_file;
use crate::users::sha256_hex;

const MAX_SUBSCRIPTIONS: usize = 50;
/// Undelivered messages are dropped after this long: an old alert is noise.
const TTL_SECS: u32 = 6 * 3600;
/// More events than this in one go become one message.
const SINGLE: usize = 3;
/// Push services want a way to reach the sender: the project's page, nothing about this ADBoard.
const CONTACT: &str = "https://github.com/Chr0mX/ADBoard";

/// What the browser's `PushSubscription` says.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSubscription {
    pub endpoint: String,
    pub keys: Keys,
    /// "Chrome on Windows", for the list.
    #[serde(default)]
    pub label: String,
    /// `desktop` or `mobile`: which app opens when the notification is tapped.
    #[serde(default)]
    pub app: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Subscription {
    id: String,
    /// The account's id, or `local` for the ADBoard computer itself.
    owner: String,
    endpoint: String,
    keys: Keys,
    label: String,
    app: String,
    created: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PushFile {
    version: u32,
    /// The VAPID key pair (PKCS#8, base64url).
    key: String,
    subscriptions: Vec<Subscription>,
}

/// A subscription as the page sees it: no address and no keys.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    /// SHA-256 of the address, so a browser recognises itself.
    pub id: String,
    pub owner: String,
    pub label: String,
    pub app: String,
    pub created: String,
}

pub struct PushStore {
    path: Option<PathBuf>,
    data: Mutex<PushFile>,
}

fn b64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

pub fn subscription_id(endpoint: &str) -> String {
    sha256_hex(endpoint)[..32].to_string()
}

impl PushStore {
    pub fn open(path: Option<PathBuf>) -> Self {
        let data = path.as_deref().and_then(|p| std::fs::read(p).ok()).map(|bytes| {
            serde_json::from_slice::<PushFile>(&bytes).unwrap_or_else(|error| {
                tracing::warn!(%error, "the list of browsers for notifications is not readable; they have to be added again");
                PushFile::default()
            })
        });
        Self { path, data: Mutex::new(data.unwrap_or_default()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PushFile> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, data: &PushFile) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        private_file::write_json(path, data).map_err(|e| format!("Could not save the browsers for notifications: {e}"))
    }

    /// The signing key pair, made on first use.
    fn key(&self) -> Result<EcdsaKeyPair, String> {
        let rng = SystemRandom::new();
        let read = |text: &str| b64(text).and_then(|der| EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng).ok());
        let mut data = self.lock();
        if let Some(pair) = read(&data.key) {
            return Ok(pair);
        }
        let der = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).map_err(|_| "could not make a key pair".to_string())?;
        data.version = 1;
        data.key = URL_SAFE_NO_PAD.encode(der.as_ref());
        // Addresses made for another key pair do not work with this one.
        data.subscriptions.clear();
        self.save(&data)?;
        read(&data.key).ok_or_else(|| "could not read the new key pair".into())
    }

    /// The key a browser subscribes with (`applicationServerKey`).
    pub fn public_key(&self) -> Result<String, String> {
        Ok(URL_SAFE_NO_PAD.encode(self.key()?.public_key().as_ref()))
    }

    pub fn list(&self) -> Vec<Listed> {
        self.lock()
            .subscriptions
            .iter()
            .map(|s| Listed { id: s.id.clone(), owner: s.owner.clone(), label: s.label.clone(), app: s.app.clone(), created: s.created.clone() })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().subscriptions.is_empty()
    }

    pub fn add(&self, owner: &str, new: NewSubscription) -> Result<Listed, String> {
        let url = url::Url::parse(&new.endpoint).ok().filter(|u| u.scheme() == "https" && new.endpoint.len() <= 1024 && matches!(u.host(), Some(url::Host::Domain(_))) && u.username().is_empty());
        if url.is_none() {
            return Err("The browser gave an address that is not a push service".into());
        }
        if b64(&new.keys.p256dh).is_none_or(|k| k.len() != 65 || k[0] != 4) || b64(&new.keys.auth).is_none_or(|k| k.len() != 16) {
            return Err("The browser gave keys that cannot be used".into());
        }
        let line = |text: &str, max: usize| clip(text.chars().filter(|c| !c.is_control()).collect::<String>().trim(), max);
        let entry = Subscription {
            id: subscription_id(&new.endpoint),
            owner: owner.to_string(),
            endpoint: new.endpoint,
            keys: new.keys,
            label: Some(line(&new.label, 60)).filter(|l| !l.is_empty()).unwrap_or_else(|| "A browser".into()),
            app: if new.app == "mobile" { "mobile" } else { "desktop" }.into(),
            created: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        };
        let mut data = self.lock();
        data.subscriptions.retain(|s| s.id != entry.id);
        if data.subscriptions.len() >= MAX_SUBSCRIPTIONS {
            return Err(format!("At most {MAX_SUBSCRIPTIONS} browsers can get notifications. Remove one first"));
        }
        data.subscriptions.push(entry.clone());
        self.save(&data)?;
        Ok(Listed { id: entry.id, owner: entry.owner, label: entry.label, app: entry.app, created: entry.created })
    }

    /// The label of what was removed.
    pub fn remove(&self, id: &str) -> Result<Option<String>, String> {
        let mut data = self.lock();
        let Some(index) = data.subscriptions.iter().position(|s| s.id == id) else { return Ok(None) };
        let gone = data.subscriptions.remove(index);
        self.save(&data)?;
        Ok(Some(gone.label))
    }

    /// Send a batch to every browser whose owner may still see events. `allowed` says so for an owner. Ends
    /// subscriptions the service no longer knows. Fails only when no browser could be reached.
    pub async fn send(&self, batch: &[Event], detail: &str, host: &str, allowed: impl Fn(&str) -> bool, backoff: &Backoff) -> Result<(), String> {
        let key = self.key()?;
        let all = self.lock().subscriptions.clone();
        let (targets, ended): (Vec<_>, Vec<_>) = all.into_iter().partition(|s| allowed(&s.owner));
        for subscription in &ended {
            self.drop_quietly(&subscription.id, "its account is no longer an active Global Admin");
        }
        let messages = messages(batch, detail, host);
        let mut problem = None;
        let mut reached = false;
        for subscription in &targets {
            for (text, urgent) in &messages {
                let request = match push_request(&key, subscription, text, *urgent, crate::events::now_ms() / 1000) {
                    Ok(request) => request,
                    Err(error) => {
                        problem = Some(error);
                        break;
                    }
                };
                match deliver("The browser's push service", &request, backoff).await {
                    Ok(()) => reached = true,
                    Err(failure) if matches!(failure.status, Some(404 | 410)) => {
                        self.drop_quietly(&subscription.id, "the browser no longer wants them");
                        reached = true;
                        break;
                    }
                    Err(failure) => {
                        problem = Some(format!("{}: {}", subscription.label, failure.reason));
                        break;
                    }
                }
            }
        }
        match problem {
            Some(problem) if !reached => Err(problem),
            Some(problem) => {
                tracing::warn!(%problem, "a browser could not be notified");
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn drop_quietly(&self, id: &str, why: &str) {
        match self.remove(id) {
            Ok(Some(label)) => tracing::info!(%label, why, "a browser gets no more notifications"),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "could not remove a browser from the notification list"),
        }
    }
}

/// What the service worker shows: (JSON, urgent).
fn messages(batch: &[Event], detail: &str, host: &str) -> Vec<(String, bool)> {
    let message = |title: String, body: String, tag: String, severity: Severity| {
        (json!({ "title": title, "body": body, "tag": tag, "severity": severity }).to_string(), severity >= Severity::Error)
    };
    if batch.len() > SINGLE {
        let worst = batch.iter().map(|e| e.severity).max().unwrap_or_default();
        let lines: Vec<String> = batch.iter().take(6).map(|e| clip(&e.summary, 120)).collect();
        return vec![message(format!("{} new events", batch.len()), lines.join("\n"), "adboard-events".into(), worst)];
    }
    batch
        .iter()
        .map(|e| message(clip(&e.summary, 200), clip(&text_body(e, detail, host), 1200), format!("adboard-{}-{}", e.kind, e.device_id.as_deref().unwrap_or("")), e.severity))
        .collect()
}

fn push_request(key: &EcdsaKeyPair, to: &Subscription, text: &str, urgent: bool, now: u64) -> Result<Request, String> {
    let bad = || "a browser's push address cannot be used".to_string();
    let body = encrypt(&b64(&to.keys.p256dh).ok_or_else(bad)?, &b64(&to.keys.auth).ok_or_else(bad)?, text.as_bytes())?;
    let origin = url::Url::parse(&to.endpoint).map_err(|_| bad())?.origin().ascii_serialization();
    Ok(Request {
        url: to.endpoint.clone(),
        headers: vec![
            ("Content-Type".into(), "application/octet-stream".into()),
            ("Content-Encoding".into(), "aes128gcm".into()),
            ("TTL".into(), TTL_SECS.to_string()),
            ("Urgency".into(), if urgent { "high" } else { "normal" }.into()),
            ("Authorization".into(), vapid(key, &origin, now)?),
        ],
        body,
    })
}

/// `vapid t=<signed token>, k=<public key>` for one push service, good for twelve hours.
fn vapid(key: &EcdsaKeyPair, origin: &str, now: u64) -> Result<String, String> {
    let part = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!("{}.{}", part(json!({ "typ": "JWT", "alg": "ES256" })), part(json!({ "aud": origin, "exp": now + 12 * 3600, "sub": CONTACT })));
    let signature = key.sign(&SystemRandom::new(), signed.as_bytes()).map_err(|_| "could not sign the message".to_string())?;
    Ok(format!("vapid t={signed}.{}, k={}", URL_SAFE_NO_PAD.encode(signature.as_ref()), URL_SAFE_NO_PAD.encode(key.public_key().as_ref())))
}

/// RFC 8291 with a fresh key pair and salt per message.
fn encrypt(browser_key: &[u8], auth: &[u8], text: &[u8]) -> Result<Vec<u8>, String> {
    let failed = || "could not encrypt the message for a browser".to_string();
    let rng = SystemRandom::new();
    let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).map_err(|_| failed())?;
    let public = private.compute_public_key().map_err(|_| failed())?;
    let mut salt = [0u8; 16];
    ring::rand::SecureRandom::fill(&rng, &mut salt).map_err(|_| failed())?;
    agreement::agree_ephemeral(private, &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, browser_key), |shared| {
        seal(shared, public.as_ref(), browser_key, auth, &salt, text)
    })
    .map_err(|_| failed())?
}

fn mac(key: &[u8], parts: &[&[u8]]) -> hmac::Tag {
    let mut context = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key));
    for part in parts {
        context.update(part);
    }
    context.sign()
}

/// The part of RFC 8291 after the key agreement: derive the keys, encrypt one record, put the header in front.
fn seal(shared: &[u8], our_key: &[u8], browser_key: &[u8], auth: &[u8], salt: &[u8; 16], text: &[u8]) -> Result<Vec<u8>, String> {
    let failed = |_| "could not encrypt the message for a browser".to_string();
    let first = mac(auth, &[shared]);
    let input = mac(first.as_ref(), &[b"WebPush: info\0", browser_key, our_key, &[1]]);
    let second = mac(salt, &[input.as_ref()]);
    let content_key = mac(second.as_ref(), &[b"Content-Encoding: aes128gcm\0", &[1]]);
    let nonce = mac(second.as_ref(), &[b"Content-Encoding: nonce\0", &[1]]);
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &content_key.as_ref()[..16]).map_err(failed)?);
    // 2 marks the last (and only) record.
    let mut sealed = [text, &[2]].concat();
    key.seal_in_place_append_tag(aead::Nonce::try_assume_unique_for_key(&nonce.as_ref()[..12]).map_err(failed)?, aead::Aad::empty(), &mut sealed).map_err(failed)?;
    let mut out = salt.to_vec();
    out.extend_from_slice(&4096u32.to_be_bytes());
    out.push(our_key.len() as u8);
    out.extend_from_slice(our_key);
    out.extend_from_slice(&sealed);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subscription(endpoint: &str) -> NewSubscription {
        NewSubscription {
            endpoint: endpoint.into(),
            keys: Keys { p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(), auth: "BTBZMqHH6r4Tts7J_aSIgg".into() },
            label: "Chrome on\nWindows".into(),
            app: "mobile".into(),
        }
    }

    #[test]
    fn a_message_is_encrypted_as_in_rfc_8291_appendix_a() {
        let salt: [u8; 16] = b64("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();
        let out = seal(
            &b64("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs").unwrap(),
            &b64("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8").unwrap(),
            &b64("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap(),
            &b64("BTBZMqHH6r4Tts7J_aSIgg").unwrap(),
            &salt,
            b"When I grow up, I want to be a watermelon",
        )
        .unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(out),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn the_signed_token_can_be_checked_with_the_public_key() {
        let store = PushStore::open(None);
        let value = vapid(&store.key().unwrap(), "https://push.example.net", 1000).unwrap();
        let (token, public) = value.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(public, store.public_key().unwrap());
        let (signed, signature) = token.rsplit_once('.').unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, b64(public).unwrap()).verify(signed.as_bytes(), &b64(signature).unwrap()).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&b64(signed.split_once('.').unwrap().1).unwrap()).unwrap();
        assert_eq!((claims["aud"].as_str(), claims["exp"].as_u64()), (Some("https://push.example.net"), Some(1000 + 12 * 3600)));
    }

    #[test]
    fn browsers_are_remembered_and_their_addresses_are_not_shown() {
        let path = std::env::temp_dir().join(format!("adboard-push-{}", uuid::Uuid::new_v4().simple())).join("push.json");
        let store = PushStore::open(Some(path.clone()));
        let key = store.public_key().unwrap();
        let listed = store.add("alice", subscription("https://push.example.net/send/SECRET1")).unwrap();
        assert_eq!((listed.label.as_str(), listed.app.as_str()), ("Chrome onWindows", "mobile"));
        store.add("alice", subscription("https://push.example.net/send/SECRET1")).unwrap();
        store.add("bob", subscription("https://push.example.net/send/SECRET2")).unwrap();
        let again = PushStore::open(Some(path.clone()));
        assert_eq!(again.public_key().unwrap(), key, "the key pair lasts, or every browser would have to subscribe again");
        assert_eq!(again.list().len(), 2, "the same browser is there once");
        assert!(!serde_json::to_string(&again.list()).unwrap().contains("SECRET"));
        for bad in ["http://push.example.net/x", "https://10.0.0.1/x", "https://a:b@push.example.net/x", "nonsense"] {
            assert!(store.add("alice", subscription(bad)).is_err(), "{bad}");
        }
        assert_eq!(again.remove(&listed.id).unwrap().as_deref(), Some("Chrome onWindows"));
        assert_eq!(again.remove(&listed.id).unwrap(), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn an_account_that_may_not_see_events_any_more_gets_none() {
        let store = PushStore::open(None);
        store.key().unwrap();
        store.add("alice", subscription("https://push.example.net/1")).unwrap();
        let event = Event::new("macro", "macro.failed", Severity::Error, "x");
        store.send(&[event], "full", "pc", |_| false, &Backoff::default()).await.unwrap();
        assert!(store.is_empty(), "its browser is taken off the list, and nothing was sent");
    }

    #[test]
    fn a_flood_becomes_one_message() {
        let event = Event::new("macro", "macro.failed", Severity::Error, "Farm failed on S24").device("s24", "S24");
        let one = messages(std::slice::from_ref(&event), "full", "pc");
        assert!(one[0].1 && one[0].0.contains("Farm failed on S24"));
        let many = messages(&vec![event; 9], "full", "pc");
        assert_eq!(many.len(), 1);
        assert!(many[0].0.contains("9 new events") && many[0].0.len() < 3900);
    }
}
