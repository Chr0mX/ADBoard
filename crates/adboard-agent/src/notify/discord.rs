//! Discord: events as embeds, posted to a channel's webhook.

use std::sync::OnceLock;

use serde_json::{json, Value};

use super::http::{deliver, Backoff, Request};
use super::{clip, iso_time};
use crate::events::{self, redact, Event, Severity};

pub const MAX_EMBEDS: usize = 10;
/// Discord allows 6000 characters of embeds per message; stay under it.
const EMBED_BUDGET: usize = 5500;

/// Discord's webhook hosts. Anything else is refused, so the setting cannot
/// be used to make ADBoard post to arbitrary addresses.
const DISCORD_HOSTS: &[&str] = &["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"];
const URL_HELP: &str = "Paste the webhook URL from Discord: channel settings → Integrations → Webhooks → Copy Webhook URL";

/// Checks a webhook URL. Errors never repeat the URL.
pub fn validate_webhook(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.len() > 512 {
        return Err("That webhook URL is too long".into());
    }
    let rest = url.strip_prefix("https://").ok_or_else(|| format!("Not a Discord webhook URL. {URL_HELP}"))?;
    let (host, path) = rest.split_once('/').ok_or_else(|| format!("Not a Discord webhook URL. {URL_HELP}"))?;
    if !DISCORD_HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
        return Err(format!("Only Discord webhooks are supported. {URL_HELP}"));
    }
    static PATH: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = PATH.get_or_init(|| regex::Regex::new(r"^api(?:/v\d{1,2})?/webhooks/\d{5,30}/[A-Za-z0-9_\-]{20,200}$").expect("regex"));
    if !pattern.is_match(path) {
        return Err(format!("That is not a complete webhook URL. {URL_HELP}"));
    }
    Ok(())
}

/// "…1234": the last digits of the webhook id, so users can tell webhooks apart.
pub fn webhook_hint(url: &str) -> Option<String> {
    let id = url.split("/webhooks/").nth(1)?.split('/').next()?;
    let tail: String = id.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    (!tail.is_empty()).then(|| format!("…{tail}"))
}

fn color(severity: Severity) -> u32 {
    match severity {
        Severity::Debug => 0x95a5a6,
        Severity::Info => 0x3498db,
        Severity::Warning => 0xf1c40f,
        Severity::Error => 0xe74c3c,
        Severity::Critical => 0x8e44ad,
    }
}

pub(super) fn embed(event: &Event, detail: &str, host: &str) -> Value {
    let full = detail == "full";
    let mut fields = Vec::new();
    if let Some(name) = &event.device_name {
        let model = event.meta.get("model").and_then(Value::as_str);
        let phone = match model {
            Some(model) if !model.is_empty() => format!("{name} ({model})"),
            _ => name.clone(),
        };
        fields.push(json!({ "name": "Phone", "value": clip(&phone, 200), "inline": true }));
    }
    if let Some(tab) = event.meta.get("macro").and_then(Value::as_str) {
        fields.push(json!({ "name": "Macro", "value": clip(tab, 200), "inline": true }));
    }
    fields.push(json!({ "name": "Severity", "value": event.severity.as_str(), "inline": true }));
    if full {
        if let Some(seconds) = event.meta.get("durationSeconds").and_then(Value::as_u64) {
            fields.push(json!({ "name": "Duration", "value": events::duration_label(seconds), "inline": true }));
        }
        if let Some(run) = &event.run_id {
            fields.push(json!({ "name": "Run", "value": clip(run, 100), "inline": true }));
        }
        if let Some(phone_host) = event.meta.get("host").and_then(Value::as_str) {
            fields.push(json!({ "name": "Host", "value": clip(phone_host, 100), "inline": true }));
        }
    }
    let mut footer = format!("ADBoard · {} · {}", event.host_name.as_deref().unwrap_or(host), event.kind);
    if event.repeats > 0 {
        footer.push_str(&format!(" · seen {} more time(s)", event.repeats));
    }
    if let Some(held) = event.meta.get("heldBack").and_then(Value::as_u64) {
        footer.push_str(&format!(" · {held} similar held back by the cooldown"));
    }
    let mut out = json!({
        "title": clip(&event.summary, 256),
        "color": color(event.severity),
        "timestamp": iso_time(event.at),
        "fields": fields,
        "footer": { "text": clip(&footer, 2000) },
    });
    if full {
        if let Some(text) = &event.detail {
            out["description"] = Value::String(clip(&redact(text), 1500));
        }
    }
    out
}

pub fn embed_size(embed: &Value) -> usize {
    let s = |v: &Value| v.as_str().map(|t| t.chars().count()).unwrap_or(0);
    s(&embed["title"])
        + s(&embed["description"])
        + s(&embed["footer"]["text"])
        + embed["fields"].as_array().map(|f| f.iter().map(|x| s(&x["name"]) + s(&x["value"])).sum()).unwrap_or(0)
}

/// Messages for a batch: up to 10 embeds and Discord's size limit each.
/// Mentions are switched off so event text can never ping anyone.
pub fn discord_payloads(batch: &[Event], detail: &str, host: &str) -> Vec<Value> {
    let mut messages: Vec<Vec<Value>> = vec![Vec::new()];
    let mut used = 0;
    for event in batch {
        let embed = embed(event, detail, host);
        let size = embed_size(&embed);
        let current = messages.last_mut().expect("one message");
        if !current.is_empty() && (current.len() >= MAX_EMBEDS || used + size > EMBED_BUDGET) {
            messages.push(Vec::new());
            used = 0;
        }
        used += size;
        messages.last_mut().expect("one message").push(embed);
    }
    messages
        .into_iter()
        .filter(|m| !m.is_empty())
        .map(|embeds| json!({ "username": "ADBoard", "allowed_mentions": { "parse": [] }, "embeds": embeds }))
        .collect()
}

/// Post one message. The reasons never contain the URL.
pub async fn deliver_discord(url: &str, payload: &Value, backoff: &Backoff) -> Result<(), String> {
    post(&Request::json(url, payload), backoff).await
}

/// Post one message with a picture, which its embed shows as `attachment://<name>`.
pub async fn deliver_picture(url: &str, payload: &Value, name: &str, png: &[u8], backoff: &Backoff) -> Result<(), String> {
    post(&Request::with_file(url, payload, name, "image/png", png), backoff).await
}

async fn post(request: &Request, backoff: &Backoff) -> Result<(), String> {
    deliver("Discord", request, backoff).await.map_err(|failure| match failure.status {
        Some(404) => "The webhook was deleted or the URL is wrong (HTTP 404)".into(),
        Some(status @ (401 | 403)) => format!("Discord refused the webhook (HTTP {status})"),
        Some(413) => "The picture is too large for this Discord channel (HTTP 413)".into(),
        _ => failure.reason,
    })
}
