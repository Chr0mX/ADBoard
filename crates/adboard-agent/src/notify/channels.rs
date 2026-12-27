//! Where notifications can go besides Discord: a generic webhook, ntfy and Telegram. Each has its settings (with secrets,
//! so they are never sent to a browser: see the `Public*` types), its checks and its message format.

use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::http::{deliver, Backoff, Request};
use super::{clip, iso_time};
use crate::events::{self, redact, Event, Severity};

const MAX_HEADERS: usize = 10;
/// Telegram takes 4096 characters after parsing.
const TELEGRAM_TEXT: usize = 3900;
/// More events than this in one go become one ntfy message.
const NTFY_SINGLE: usize = 3;
pub const NTFY_SERVER: &str = "https://ntfy.sh";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Header {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Webhook {
    pub enabled: bool,
    pub url: String,
    /// Signs every message when set.
    pub secret: String,
    pub headers: Vec<Header>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Ntfy {
    pub enabled: bool,
    pub server: String,
    /// On a public server the topic is what keeps others out, so it is treated as a secret.
    pub topic: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Telegram {
    pub enabled: bool,
    pub bot_token: String,
    pub chat_id: String,
}

/// Browsers that asked for notifications (the list is in `push.rs`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Browsers {
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Channels {
    pub webhook: Webhook,
    pub ntfy: Ntfy,
    pub telegram: Telegram,
    pub browsers: Browsers,
}

impl Default for Webhook {
    fn default() -> Self {
        Self { enabled: true, url: String::new(), secret: String::new(), headers: Vec::new() }
    }
}

impl Default for Ntfy {
    fn default() -> Self {
        Self { enabled: true, server: NTFY_SERVER.into(), topic: String::new(), token: String::new() }
    }
}

impl Default for Telegram {
    fn default() -> Self {
        Self { enabled: true, bot_token: String::new(), chat_id: String::new() }
    }
}

impl Default for Browsers {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/* ------------------------------ changes from the page ------------------------------ */

/// Missing fields stay as they are; `""` removes a value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelsUpdate {
    pub webhook: Option<WebhookUpdate>,
    pub ntfy: Option<NtfyUpdate>,
    pub telegram: Option<TelegramUpdate>,
    pub browsers: Option<BrowsersUpdate>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookUpdate {
    pub enabled: Option<bool>,
    pub url: Option<String>,
    pub secret: Option<String>,
    /// The whole list. A header without a value keeps the one it has.
    pub headers: Option<Vec<HeaderUpdate>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HeaderUpdate {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NtfyUpdate {
    pub enabled: Option<bool>,
    pub server: Option<String>,
    pub topic: Option<String>,
    pub token: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramUpdate {
    pub enabled: Option<bool>,
    pub bot_token: Option<String>,
    pub chat_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrowsersUpdate {
    pub enabled: Option<bool>,
}

/// An address messages may be posted to: https anywhere, plain http only on a private network (as for agents: a secret
/// must not cross the internet readable). Errors never repeat it.
fn check_url(url: &str) -> Result<(), String> {
    let bad = || "That is not a web address. It starts with https:// (or http:// on your own network)".to_string();
    if url.len() > 1024 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(bad());
    }
    let parsed = url::Url::parse(url).map_err(|_| bad())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none_or(str::is_empty) {
        return Err(bad());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Leave the name and password out of the address; add an Authorization header instead".into());
    }
    if parsed.scheme() == "http" && crate::mesh::check_mesh_transport(url).is_err() {
        return Err("Use https:// for an address outside your own network: plain http would show the message and its secrets to everyone on the way".into());
    }
    Ok(())
}

/// Headers ADBoard writes itself, or that change how the request is framed.
const RESERVED_HEADERS: &[&str] = &["host", "content-length", "content-type", "connection", "transfer-encoding", "te", "trailer", "upgrade", "expect", "user-agent"];

fn check_header(name: &str, value: &str) -> Result<(), String> {
    let token = !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    if !token {
        return Err("A header name holds letters, digits and dashes only".into());
    }
    if RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) || name.to_ascii_lowercase().starts_with("x-adboard-") {
        return Err(format!("ADBoard sets the header {name} itself"));
    }
    if value.is_empty() || value.len() > 1024 || !value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err(format!("The value of {name} is empty, too long, or has characters a header cannot hold"));
    }
    Ok(())
}

fn check_secret(what: &str, value: &str, max: usize) -> Result<(), String> {
    if value.len() > max || !value.bytes().all(|b| (0x21..0x7f).contains(&b)) {
        return Err(format!("That does not look like {what}"));
    }
    Ok(())
}

impl Channels {
    pub fn apply(&self, update: ChannelsUpdate) -> Result<Channels, String> {
        let mut next = self.clone();
        if let Some(change) = update.webhook {
            let to = &mut next.webhook;
            to.enabled = change.enabled.unwrap_or(to.enabled);
            if let Some(url) = change.url.map(|u| u.trim().to_string()) {
                if !url.is_empty() {
                    check_url(&url)?;
                }
                if url.is_empty() || super::host_of(&url) != super::host_of(&to.url) {
                    // Another receiver must not get the old one's secrets.
                    to.secret.clear();
                    to.headers.clear();
                }
                to.url = url;
            }
            if let Some(secret) = change.secret.map(|s| s.trim().to_string()) {
                if secret.len() > 256 || secret.chars().any(char::is_control) {
                    return Err("The signing secret is at most 256 characters on one line".into());
                }
                to.secret = secret;
            }
            if let Some(headers) = change.headers {
                if headers.len() > MAX_HEADERS {
                    return Err(format!("At most {MAX_HEADERS} headers"));
                }
                let mut list: Vec<Header> = Vec::new();
                for header in headers {
                    let name = header.name.trim().to_string();
                    let value = match header.value.map(|v| v.trim().to_string()) {
                        Some(value) => value,
                        None => to.headers.iter().find(|h| h.name.eq_ignore_ascii_case(&name)).map(|h| h.value.clone()).unwrap_or_default(),
                    };
                    check_header(&name, &value)?;
                    if list.iter().any(|h| h.name.eq_ignore_ascii_case(&name)) {
                        return Err(format!("The header {name} is there twice"));
                    }
                    list.push(Header { name, value });
                }
                to.headers = list;
            }
        }
        if let Some(change) = update.ntfy {
            let to = &mut next.ntfy;
            to.enabled = change.enabled.unwrap_or(to.enabled);
            if let Some(server) = change.server.map(|s| s.trim().trim_end_matches('/').to_string()) {
                let server = if server.is_empty() { NTFY_SERVER.to_string() } else { server };
                check_url(&server)?;
                if !matches!(url::Url::parse(&server).map(|u| (u.path().to_string(), u.query().is_some())), Ok((path, false)) if path == "/") {
                    return Err("Enter only the server's address; the topic goes in its own field".into());
                }
                if super::host_of(&server) != super::host_of(&to.server) {
                    to.token.clear();
                }
                to.server = server;
            }
            if let Some(topic) = change.topic.map(|t| t.trim().to_string()) {
                if topic.len() > 64 || !topic.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
                    return Err("An ntfy topic has up to 64 letters, digits, dashes and underscores".into());
                }
                to.topic = topic;
            }
            if let Some(token) = change.token.map(|t| t.trim().to_string()) {
                check_secret("an ntfy access token", &token, 256)?;
                to.token = token;
            }
        }
        if let Some(change) = update.telegram {
            let to = &mut next.telegram;
            to.enabled = change.enabled.unwrap_or(to.enabled);
            if let Some(token) = change.bot_token.map(|t| t.trim().to_string()) {
                if !token.is_empty() && !valid_bot_token(&token) {
                    return Err("That is not a bot token. @BotFather gives you one like 123456789:AAE…".into());
                }
                to.bot_token = token;
            }
            if let Some(chat) = change.chat_id.map(|c| c.trim().to_string()) {
                let digits = chat.strip_prefix('-').unwrap_or(&chat);
                let number = !digits.is_empty() && digits.len() <= 20 && digits.bytes().all(|b| b.is_ascii_digit());
                let name = chat.strip_prefix('@').is_some_and(|n| (4..=64).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
                if !chat.is_empty() && !number && !name {
                    return Err("A chat ID is a number (groups start with -), or @name for a public channel".into());
                }
                to.chat_id = chat;
            }
        }
        if let Some(enabled) = update.browsers.and_then(|b| b.enabled) {
            next.browsers.enabled = enabled;
        }
        Ok(next)
    }

    /// Drop what a hand-edited file got wrong, rather than post somewhere unexpected.
    pub fn checked(mut self) -> Self {
        let mut dropped = Vec::new();
        if !self.webhook.url.is_empty() && check_url(&self.webhook.url).is_err() {
            dropped.push("webhook");
            self.webhook.url.clear();
        }
        if self.webhook.headers.iter().any(|h| check_header(&h.name, &h.value).is_err()) {
            dropped.push("webhook headers");
            self.webhook.headers.retain(|h| check_header(&h.name, &h.value).is_ok());
        }
        if check_url(&self.ntfy.server).is_err() {
            dropped.push("ntfy");
            self.ntfy = Ntfy::default();
        }
        if !self.telegram.bot_token.is_empty() && !valid_bot_token(&self.telegram.bot_token) {
            dropped.push("Telegram");
            self.telegram.bot_token.clear();
        }
        if !dropped.is_empty() {
            tracing::warn!(what = %dropped.join(", "), "ignoring notification settings that are not valid");
        }
        self
    }
}

fn valid_bot_token(token: &str) -> bool {
    token.split_once(':').is_some_and(|(id, key)| {
        (5..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) && (30..=80).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}

/* ------------------------------ what the page may see ------------------------------ */

/// "…1234": enough to tell two values apart. Short values show nothing.
pub fn tail_hint(value: &str) -> Option<String> {
    let chars: Vec<char> = value.chars().collect();
    (chars.len() >= 12).then(|| format!("…{}", chars[chars.len() - 4..].iter().collect::<String>()))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicChannels {
    pub webhook: Value,
    pub ntfy: Value,
    pub telegram: Value,
    pub browsers: Value,
}

impl Channels {
    pub fn public(&self) -> PublicChannels {
        PublicChannels {
            webhook: json!({
                "enabled": self.webhook.enabled,
                "urlSet": !self.webhook.url.is_empty(),
                // The host only: the path often holds the key.
                "urlHint": super::host_of(&self.webhook.url),
                "secretSet": !self.webhook.secret.is_empty(),
                "headerNames": self.webhook.headers.iter().map(|h| h.name.clone()).collect::<Vec<_>>(),
            }),
            ntfy: json!({
                "enabled": self.ntfy.enabled,
                "server": self.ntfy.server,
                "topicSet": !self.ntfy.topic.is_empty(),
                "topicHint": tail_hint(&self.ntfy.topic),
                "tokenSet": !self.ntfy.token.is_empty(),
            }),
            telegram: json!({
                "enabled": self.telegram.enabled,
                "botTokenSet": !self.telegram.bot_token.is_empty(),
                "chatIdSet": !self.telegram.chat_id.is_empty(),
                "chatIdHint": self.telegram.chat_id.chars().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
            }),
            browsers: json!({ "enabled": self.browsers.enabled }),
        }
    }
}

/* ------------------------------ messages ------------------------------ */

/// The lines under the title: phone, macro, reason. `brief` keeps the phone only.
pub fn text_body(event: &Event, detail: &str, host: &str) -> String {
    let mut lines = Vec::new();
    if let Some(name) = &event.device_name {
        lines.push(match event.meta.get("model").and_then(Value::as_str).filter(|m| !m.is_empty() && m != name) {
            Some(model) => format!("Phone: {name} ({model})"),
            None => format!("Phone: {name}"),
        });
    }
    if detail == "full" {
        if let Some(name) = event.meta.get("macro").and_then(Value::as_str) {
            lines.push(format!("Macro: {name}"));
        }
        if let Some(seconds) = event.meta.get("durationSeconds").and_then(Value::as_u64) {
            lines.push(format!("Duration: {}", events::duration_label(seconds)));
        }
        if let Some(text) = &event.detail {
            lines.push(clip(&redact(text), 600));
        }
    }
    if let Some(held) = event.meta.get("heldBack").and_then(Value::as_u64) {
        lines.push(format!("{held} similar held back by the cooldown"));
    }
    lines.push(format!("ADBoard on {}", event.host_name.as_deref().unwrap_or(host)));
    lines.join("\n")
}

pub fn webhook_payload(batch: &[Event], detail: &str, host: &str, now: u64) -> Value {
    let events: Vec<Value> = batch
        .iter()
        .map(|event| {
            let mut out = json!({
                "id": event.id,
                "time": iso_time(event.at),
                "at": event.at,
                "category": event.category,
                "kind": event.kind,
                "severity": event.severity,
                "summary": event.summary,
                "deviceId": event.device_id,
                "deviceName": event.device_name,
                "host": event.host_name.as_deref().unwrap_or(host),
            });
            if detail == "full" {
                out["detail"] = json!(event.detail.as_deref().map(|d| clip(&redact(d), 1500)));
                out["runId"] = json!(event.run_id);
                out["meta"] = Value::Object(event.meta.clone());
            }
            out
        })
        .collect();
    json!({ "source": "ADBoard", "host": host, "sentAt": iso_time(now), "events": events })
}

/// The signature a receiver recomputes: HMAC-SHA256 over the timestamp, a dot and the body, in hex. The timestamp is in
/// the signature so a recorded message cannot be sent again later.
pub fn sign(secret: &str, timestamp: u64, body: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut context = hmac::Context::with_key(&key);
    context.update(format!("{timestamp}.").as_bytes());
    context.update(body);
    format!("sha256={}", crate::users::to_hex(context.sign().as_ref()))
}

fn webhook_request(to: &Webhook, batch: &[Event], detail: &str, host: &str, now: u64) -> Request {
    let mut request = Request::json(to.url.as_str(), &webhook_payload(batch, detail, host, now));
    if !to.secret.is_empty() {
        let signature = sign(&to.secret, now / 1000, &request.body);
        request = request.header("X-ADBoard-Timestamp", (now / 1000).to_string()).header("X-ADBoard-Signature", signature);
    }
    for header in &to.headers {
        request = request.header(&header.name, header.value.as_str());
    }
    request
}

fn ntfy_payloads(to: &Ntfy, batch: &[Event], detail: &str, host: &str) -> Vec<Value> {
    let priority = |severity: Severity| match severity {
        Severity::Debug => 1,
        Severity::Info => 2,
        Severity::Warning => 3,
        Severity::Error => 4,
        Severity::Critical => 5,
    };
    let tag = |severity: Severity| match severity {
        Severity::Debug | Severity::Info => "information_source",
        Severity::Warning => "warning",
        Severity::Error => "x",
        Severity::Critical => "rotating_light",
    };
    if batch.len() > NTFY_SINGLE {
        let worst = batch.iter().map(|e| e.severity).max().unwrap_or_default();
        return vec![json!({
            "topic": to.topic,
            "title": format!("ADBoard: {} events", batch.len()),
            "message": clip(&batch.iter().map(|e| format!("• {}", e.summary)).collect::<Vec<_>>().join("\n"), 3500),
            "priority": priority(worst),
            "tags": [tag(worst)],
        })];
    }
    batch
        .iter()
        .map(|event| {
            json!({
                "topic": to.topic,
                "title": clip(&event.summary, 200),
                "message": clip(&text_body(event, detail, host), 3500),
                "priority": priority(event.severity),
                "tags": [tag(event.severity)],
            })
        })
        .collect()
}

/// Plain text (no markup), so nothing in an event can change how it is shown.
fn telegram_payloads(to: &Telegram, batch: &[Event], detail: &str, host: &str) -> Vec<Value> {
    let mark = |severity: Severity| match severity {
        Severity::Debug | Severity::Info => "ℹ️",
        Severity::Warning => "⚠️",
        Severity::Error => "❌",
        Severity::Critical => "🚨",
    };
    let mut texts: Vec<(String, Severity)> = Vec::new();
    for event in batch {
        let block = format!("{} {}\n{}", mark(event.severity), event.summary, text_body(event, detail, host));
        match texts.last_mut() {
            Some((text, worst)) if text.chars().count() + block.chars().count() + 2 <= TELEGRAM_TEXT => {
                text.push_str("\n\n");
                text.push_str(&block);
                *worst = (*worst).max(event.severity);
            }
            _ => texts.push((clip(&block, TELEGRAM_TEXT), event.severity)),
        }
    }
    texts
        .into_iter()
        .map(|(text, worst)| {
            json!({ "chat_id": to.chat_id, "text": text, "disable_notification": worst < Severity::Warning, "link_preview_options": { "is_disabled": true } })
        })
        .collect()
}

/* ------------------------------ sending ------------------------------ */

pub async fn send_webhook(to: &Webhook, batch: &[Event], detail: &str, host: &str, backoff: &Backoff) -> Result<(), String> {
    deliver("The webhook", &webhook_request(to, batch, detail, host, events::now_ms()), backoff).await.map_err(|f| match f.status {
        Some(404 | 410) => format!("Nothing answers at that address (HTTP {})", f.status.unwrap_or(404)),
        _ => f.reason,
    })
}

pub async fn send_ntfy(to: &Ntfy, batch: &[Event], detail: &str, host: &str, backoff: &Backoff) -> Result<(), String> {
    for payload in ntfy_payloads(to, batch, detail, host) {
        // The whole message goes to the server's root; the topic is in it, not in an address a proxy would log.
        let mut request = Request::json(format!("{}/", to.server), &payload);
        if !to.token.is_empty() {
            request = request.header("Authorization", format!("Bearer {}", to.token));
        }
        deliver("ntfy", &request, backoff).await.map_err(|f| match f.status {
            Some(401 | 403) => "ntfy refused the message: the topic is protected, or the access token is wrong".to_string(),
            _ => f.reason,
        })?;
    }
    Ok(())
}

/// Telegram's address; tests use a local one.
pub const TELEGRAM_API: &str = "https://api.telegram.org";

pub async fn send_telegram(api: &str, to: &Telegram, batch: &[Event], detail: &str, host: &str, backoff: &Backoff) -> Result<(), String> {
    for payload in telegram_payloads(to, batch, detail, host) {
        let request = Request::json(format!("{api}/bot{}/sendMessage", to.bot_token), &payload);
        deliver("Telegram", &request, backoff).await.map_err(|f| match f.status {
            Some(401 | 404) => "Telegram does not know this bot token".to_string(),
            Some(400) if f.reason.contains("chat not found") => "Telegram does not find that chat: open the bot (or add it to the group) and send it a message first".to_string(),
            Some(403) => "The bot may not write to that chat: start it there, or add it to the group".to_string(),
            _ => f.reason,
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOT: &str = "123456789:AAEhBOweik6ad9r_QXMENQjcrGbqCr4K-bc";

    fn event(severity: Severity) -> Event {
        Event::new("macro", "macro.failed", severity, "Farm failed on S24").device("s24", "S24").detail("step 3: token=abc123 not found").meta("macro", "Farm").meta("model", "Galaxy S24")
    }

    fn full() -> Channels {
        Channels::default()
            .apply(ChannelsUpdate {
                webhook: Some(WebhookUpdate {
                    url: Some("https://hooks.example.com/in/SECRETPATH".into()),
                    secret: Some("SIGNINGSECRET".into()),
                    headers: Some(vec![HeaderUpdate { name: "Authorization".into(), value: Some("Bearer HEADERSECRET".into()) }]),
                    ..Default::default()
                }),
                ntfy: Some(NtfyUpdate { server: Some("https://ntfy.example.com/".into()), topic: Some("adboard-TOPICSECRET-x1y2".into()), token: Some("tk_NTFYSECRET".into()), ..Default::default() }),
                telegram: Some(TelegramUpdate { bot_token: Some(BOT.into()), chat_id: Some("-1001234567890".into()), ..Default::default() }),
                browsers: None,
            })
            .unwrap()
    }

    #[test]
    fn nothing_secret_reaches_the_page() {
        let public = serde_json::to_string(&full().public()).unwrap();
        for secret in ["SECRETPATH", "SIGNINGSECRET", "HEADERSECRET", "TOPICSECRET", "NTFYSECRET", BOT, "1001234567890", "123456789"] {
            assert!(!public.contains(secret), "{secret} in {public}");
        }
        for shown in ["hooks.example.com", "Authorization", "ntfy.example.com", "…x1y2"] {
            assert!(public.contains(shown), "{shown} in {public}");
        }
        assert_eq!(tail_hint("short"), None);
    }

    #[test]
    fn bad_values_are_refused_without_repeating_them() {
        let try_webhook = |url: &str| Channels::default().apply(ChannelsUpdate { webhook: Some(WebhookUpdate { url: Some(url.into()), ..Default::default() }), ..Default::default() });
        for good in ["https://example.com/x?y=z", "http://192.168.1.9:8123/api/webhook/abc", "http://homeassistant.local:8123/x", "http://localhost:9/x"] {
            assert!(try_webhook(good).is_ok(), "{good}");
        }
        for bad in ["http://example.com/HOOKKEY", "ftp://example.com/HOOKKEY", "https://user:HOOKKEY@example.com/", "https://example.com/HOOK KEY", "HOOKKEY"] {
            let error = try_webhook(bad).unwrap_err();
            assert!(!error.contains("HOOKKEY"), "{error}");
        }
        let header = |name: &str, value: &str| {
            full().apply(ChannelsUpdate { webhook: Some(WebhookUpdate { headers: Some(vec![HeaderUpdate { name: name.into(), value: Some(value.into()) }]), ..Default::default() }), ..Default::default() })
        };
        assert!(header("X-Key", "abc").is_ok());
        for (name, value) in [("X-Key", "a\r\nHost: evil"), ("Bad Name", "x"), ("Host", "x"), ("Content-Length", "1"), ("X-ADBoard-Signature", "x"), ("X-Key", "")] {
            assert!(header(name, value).is_err(), "{name}: {value:?}");
        }
        let telegram = |token: &str, chat: &str| Channels::default().apply(ChannelsUpdate { telegram: Some(TelegramUpdate { bot_token: Some(token.into()), chat_id: Some(chat.into()), ..Default::default() }), ..Default::default() });
        assert!(telegram(BOT, "@my_channel").is_ok() && telegram("", "").is_ok());
        assert!(telegram("123:abc", "1").is_err() && telegram(BOT, "https://t.me/x").is_err());
        let ntfy = |server: &str, topic: &str| Channels::default().apply(ChannelsUpdate { ntfy: Some(NtfyUpdate { server: Some(server.into()), topic: Some(topic.into()), ..Default::default() }), ..Default::default() });
        assert_eq!(ntfy("", "phones").unwrap().ntfy.server, NTFY_SERVER);
        assert!(ntfy("https://ntfy.sh/phones", "phones").is_err() && ntfy("https://ntfy.sh", "a/b").is_err());
    }

    #[test]
    fn another_receiver_never_gets_the_old_ones_secrets() {
        let moved = full().apply(ChannelsUpdate { webhook: Some(WebhookUpdate { url: Some("https://other.example.net/x".into()), ..Default::default() }), ntfy: Some(NtfyUpdate { server: Some("https://other.example.net".into()), ..Default::default() }), ..Default::default() }).unwrap();
        assert!(moved.webhook.secret.is_empty() && moved.webhook.headers.is_empty() && moved.ntfy.token.is_empty());
        let same = full().apply(ChannelsUpdate { webhook: Some(WebhookUpdate { url: Some("https://hooks.example.com/in/new".into()), headers: Some(vec![HeaderUpdate { name: "authorization".into(), value: None }]), ..Default::default() }), ..Default::default() }).unwrap();
        assert_eq!((same.webhook.secret.as_str(), same.webhook.headers[0].value.as_str()), ("SIGNINGSECRET", "Bearer HEADERSECRET"), "a header without a value keeps the one it has");
    }

    #[test]
    fn a_webhook_message_is_plain_json_and_its_signature_can_be_checked() {
        let to = full().webhook;
        let request = webhook_request(&to, &[event(Severity::Error)], "full", "pc", 1_792_906_636_769);
        let header = |name: &str| request.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default();
        assert_eq!(header("X-ADBoard-Timestamp"), "1792906636");
        assert_eq!(header("X-ADBoard-Signature"), sign("SIGNINGSECRET", 1_792_906_636, &request.body));
        assert_eq!(header("Authorization"), "Bearer HEADERSECRET");
        // The same as `printf '1.{}' | openssl dgst -sha256 -hmac key`.
        assert_eq!(sign("key", 1, b"{}"), "sha256=1ba6b8171186efc613e8bcc0cbdab2748f24984d7c5a84faa2637afa0e40d224");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["events"][0]["kind"], "macro.failed");
        assert_eq!(body["events"][0]["severity"], "error");
        assert_eq!(body["events"][0]["detail"], "step 3: token=[hidden] not found");
        assert!(webhook_payload(&[event(Severity::Error)], "brief", "pc", 0)["events"][0].get("meta").is_none());
        let unsigned = webhook_request(&Webhook { secret: String::new(), headers: vec![], ..to }, &[event(Severity::Error)], "full", "pc", 0);
        assert_eq!(unsigned.headers.len(), 1, "only the content type");
    }

    #[test]
    fn ntfy_and_telegram_messages_carry_the_severity_and_stay_in_their_limits() {
        let ntfy = full().ntfy;
        let one = ntfy_payloads(&ntfy, &[event(Severity::Critical)], "full", "pc");
        assert_eq!((one[0]["priority"].clone(), one[0]["title"].clone(), one[0]["topic"].clone()), (json!(5), json!("Farm failed on S24"), json!("adboard-TOPICSECRET-x1y2")));
        assert_eq!(one[0]["message"], "Phone: S24 (Galaxy S24)\nMacro: Farm\nstep 3: token=[hidden] not found\nADBoard on pc");
        let many = ntfy_payloads(&ntfy, &vec![event(Severity::Warning); 40], "full", "pc");
        assert_eq!((many.len(), many[0]["priority"].clone()), (1, json!(3)));
        assert!(many[0]["message"].as_str().unwrap().chars().count() <= 3500);

        let telegram = full().telegram;
        let messages = telegram_payloads(&telegram, &vec![event(Severity::Error); 80], "full", "pc");
        assert!(messages.len() > 1 && messages.iter().all(|m| m["text"].as_str().unwrap().chars().count() <= TELEGRAM_TEXT));
        assert_eq!(messages[0]["disable_notification"], false);
        assert!(messages[0].get("parse_mode").is_none());
        assert_eq!(telegram_payloads(&telegram, &[event(Severity::Info)], "brief", "pc")[0]["disable_notification"], true);
    }

    #[test]
    fn a_hand_edited_file_is_checked_when_it_is_read() {
        let mut channels = full();
        channels.webhook.url = "http://example.com/x".into();
        channels.webhook.headers.push(Header { name: "X".into(), value: "a\nb".into() });
        channels.telegram.bot_token = "nope".into();
        let checked = channels.checked();
        assert!(checked.webhook.url.is_empty() && checked.webhook.headers.len() == 1 && checked.telegram.bot_token.is_empty());
        assert_eq!(checked.ntfy, full().ntfy);
        // A file from before these channels existed.
        assert_eq!(serde_json::from_str::<Channels>("{}").unwrap(), Channels::default());
    }
}
