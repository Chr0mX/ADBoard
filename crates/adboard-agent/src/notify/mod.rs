//! Notifications for recorded events: Discord, a generic webhook, ntfy, Telegram and browsers.
//!
//! Settings live in `config/monitoring.json` in the data folder, not in the
//! shared store: the store is sent to every browser, and webhook URLs, tokens
//! and topics are secrets. The API only ever says whether one is set (and a
//! short hint); a value is never returned, logged or put in an event.
//!
//! `offer` is called for every new event and never blocks: it applies the
//! rules (per-category level, quiet hours, cooldown per kind and phone) once,
//! then puts the event on a bounded queue per channel that is set up. Each
//! channel has its own worker, which sends its queue in batches with timeouts
//! and bounded retries that honour rate limits, so a channel that is down
//! never delays another. A full queue drops events (counted); an outage only
//! fails notifications, never the event history, device operations or macro
//! runs.
//!
//! `discord.rs`, `channels.rs` and `push.rs` know the formats; `http.rs` sends.

mod channels;
mod discord;
mod http;
mod push;
pub mod shots;

pub(crate) use discord::{validate_webhook, webhook_hint};
pub(crate) use http::{parse_reply, tls_config, Reply};
pub use push::{NewSubscription, PushStore};

use crate::events::{self, now_ms, Event, Retention, Severity};
use crate::health::Thresholds;
use channels::{Channels, ChannelsUpdate};
use discord::{deliver_discord, discord_payloads};
use http::Backoff;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::Duration;

const FILE_NAME: &str = "monitoring.json";
/// The browsers that get notifications, and the key pair they are sent with.
const PUSH_FILE: &str = "push.json";
const QUEUE: usize = 256;
/// Events arriving this soon after the first one go in the same message.
const BATCH_WAIT: Duration = Duration::from_millis(1500);
pub const MAX_COOLDOWN_SECS: u64 = 86_400;
pub const MAX_OFFLINE_ALERT_MINS: u64 = 1440;
/// A failing channel is reported in the history at most this often.
const FAILURE_EVENT_EVERY_MS: u64 = 10 * 60_000;

pub(crate) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// RFC 3339 UTC time of an event.
pub fn iso_time(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, (rem % 3600) / 60, rem % 60, ms % 1000)
}

/* ------------------------------ settings ------------------------------ */

/// Notification level per category: `off`, or the lowest severity sent.
pub const LEVELS: &[&str] = &["off", "info", "warning", "error", "critical"];

fn default_levels() -> BTreeMap<String, String> {
    [("device", "warning"), ("macro", "warning"), ("app", "error"), ("scrcpy", "off"), ("adb", "warning"), ("health", "warning"), ("system", "warning")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Where a notification can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Discord,
    Webhook,
    Ntfy,
    Telegram,
    Browsers,
}

impl Channel {
    const ALL: [Channel; 5] = [Channel::Discord, Channel::Webhook, Channel::Ntfy, Channel::Telegram, Channel::Browsers];

    fn id(self) -> &'static str {
        match self {
            Channel::Discord => "discord",
            Channel::Webhook => "webhook",
            Channel::Ntfy => "ntfy",
            Channel::Telegram => "telegram",
            Channel::Browsers => "browsers",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Channel::Discord => "Discord",
            Channel::Webhook => "Webhook",
            Channel::Ntfy => "ntfy",
            Channel::Telegram => "Telegram",
            Channel::Browsers => "Browser",
        }
    }
}

/// Hours in which only serious events are sent. The rest is in the history as always.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct QuietHours {
    pub enabled: bool,
    /// `HH:MM` on this computer's clock; an end before the start is the next morning.
    pub start: String,
    pub end: String,
    /// The lowest severity still sent: `warning`, `error`, `critical`, or `off` for nothing at all.
    pub allow: String,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self { enabled: false, start: "22:00".into(), end: "07:00".into(), allow: "critical".into() }
    }
}

/// `HH:MM` as minutes since midnight.
fn minutes(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let part = |t: &str| (t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u32>().ok()).flatten();
    let (h, m) = (part(h)?, part(m)?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl QuietHours {
    fn check(&self) -> Result<(), String> {
        let (Some(start), Some(end)) = (minutes(&self.start), minutes(&self.end)) else {
            return Err("Quiet hours need times like 22:00".into());
        };
        if start == end {
            return Err("Quiet hours start and end at the same time".into());
        }
        if !matches!(self.allow.as_str(), "off" | "warning" | "error" | "critical") {
            return Err(format!("“{}” is not a level for quiet hours", self.allow));
        }
        Ok(())
    }

    /// Is `event` held back at this minute of the day?
    pub fn holds(&self, event: &Event, minute: u32) -> bool {
        let (true, Some(start), Some(end)) = (self.enabled, minutes(&self.start), minutes(&self.end)) else { return false };
        let inside = if start < end { (start..end).contains(&minute) } else { minute >= start || minute < end };
        inside && parse_level(&self.allow).is_none_or(|lowest| event.severity < lowest)
    }
}

fn parse_level(level: &str) -> Option<Severity> {
    match level {
        "debug" => Some(Severity::Debug),
        "info" => Some(Severity::Info),
        "warning" => Some(Severity::Warning),
        "error" => Some(Severity::Error),
        "critical" => Some(Severity::Critical),
        _ => None,
    }
}

fn minute_of_day() -> u32 {
    use chrono::Timelike;
    let now = chrono::Local::now();
    now.hour() * 60 + now.minute()
}

/// Host part of an address, or nothing.
fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_string)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Discord on or off (the URL is kept when off).
    pub enabled: bool,
    pub webhook_url: String,
    pub channels: Channels,
    /// Category → level (see [`LEVELS`]).
    pub categories: BTreeMap<String, String>,
    /// `brief` (title, phone, time) or `full` (also the details).
    pub detail: String,
    /// The same kind of event for the same phone is sent at most once per cooldown.
    pub cooldown_secs: u64,
    /// 0 sends every drop. Otherwise a phone going offline is only sent once
    /// it has stayed offline this long (`device.offline_long`), and its return
    /// after such an alert is sent too.
    pub offline_alert_mins: u64,
    pub quiet_hours: QuietHours,
    /// When a phone's battery, storage or stream becomes an event.
    pub health: Thresholds,
    /// How much event history is kept.
    pub history: Retention,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            webhook_url: String::new(),
            channels: Channels::default(),
            categories: default_levels(),
            detail: "full".into(),
            cooldown_secs: 120,
            offline_alert_mins: 0,
            quiet_hours: QuietHours::default(),
            health: Thresholds::default(),
            history: Retention::default(),
        }
    }
}

impl Settings {
    /// The lowest severity sent for a category. A category newer than the saved settings has its default.
    fn level(&self, category: &str) -> Option<Severity> {
        match self.categories.get(category) {
            Some(level) => parse_level(level),
            None => default_levels().get(category).and_then(|level| parse_level(level)),
        }
    }

    /// Does this channel have everything it needs to send?
    fn complete(&self, channel: Channel) -> bool {
        let c = &self.channels;
        match channel {
            Channel::Discord => !self.webhook_url.is_empty(),
            Channel::Webhook => !c.webhook.url.is_empty(),
            Channel::Ntfy => !c.ntfy.topic.is_empty(),
            Channel::Telegram => !c.telegram.bot_token.is_empty() && !c.telegram.chat_id.is_empty(),
            Channel::Browsers => !push().is_empty(),
        }
    }

    /// Complete, and turned on.
    fn active(&self, channel: Channel) -> bool {
        let c = &self.channels;
        let on = match channel {
            Channel::Discord => self.enabled,
            Channel::Webhook => c.webhook.enabled,
            Channel::Ntfy => c.ntfy.enabled,
            Channel::Telegram => c.telegram.enabled,
            Channel::Browsers => c.browsers.enabled,
        };
        on && self.complete(channel)
    }

    fn configured(&self, channel: Channel) -> Value {
        match channel {
            Channel::Discord => json!(self.webhook_url),
            Channel::Webhook => json!([self.channels.webhook.url, self.channels.webhook.headers, self.channels.webhook.secret]),
            Channel::Ntfy => json!([self.channels.ntfy.server, self.channels.ntfy.topic, self.channels.ntfy.token]),
            Channel::Telegram => json!([self.channels.telegram.bot_token, self.channels.telegram.chat_id]),
            Channel::Browsers => Value::Null,
        }
    }

    /// Do the rules let `event` out (before quiet hours and the cooldown)?
    pub fn wants(&self, event: &Event) -> bool {
        if event.category == "notification" {
            return false;
        }
        // A picture is saved because a macro was told to: it goes to Discord when its step says so (`shots`). One that
        // could not be saved is an alert like any other.
        if event.kind == "macro.screenshot" && event.severity < Severity::Warning {
            return false;
        }
        // The end of an alarm goes out whenever its start (a warning) did.
        if event.category == "health" && event.meta.get("alerted") == Some(&Value::Bool(true)) {
            return self.level("health").is_some_and(|min| min <= Severity::Warning);
        }
        if self.offline_alert_mins > 0 {
            match event.kind.as_str() {
                // Short drops stay in the history only.
                "device.disconnected" => return false,
                // "Back online" closes an outage that was alerted.
                "device.reconnected" if event.meta.get("alerted") == Some(&Value::Bool(true)) => return self.level("device").is_some(),
                _ => {}
            }
        }
        self.level(&event.category).is_some_and(|min| event.severity >= min)
    }
}

/// Settings as the browser sees them: never a URL, token or topic.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicSettings {
    pub enabled: bool,
    pub webhook_set: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_hint: Option<String>,
    pub categories: BTreeMap<String, String>,
    pub detail: String,
    pub cooldown_secs: u64,
    pub offline_alert_mins: u64,
    pub quiet_hours: QuietHours,
    /// Quiet hours are on and running now.
    pub quiet_now: bool,
    pub health: Thresholds,
    /// What the limits are until somebody changes them.
    pub health_defaults: Thresholds,
    pub history: Retention,
    /// Discord's delivery, as always; the other channels have theirs in `channels`.
    pub status: Status,
    pub channels: Value,
    /// This computer's clock, which quiet hours go by.
    pub clock: String,
}

/// A change from the Settings page; missing fields stay as they are.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub enabled: Option<bool>,
    /// `""` removes the webhook.
    pub webhook_url: Option<String>,
    pub categories: Option<BTreeMap<String, String>>,
    pub detail: Option<String>,
    pub cooldown_secs: Option<u64>,
    pub offline_alert_mins: Option<u64>,
    pub channels: Option<ChannelsUpdate>,
    pub quiet_hours: Option<QuietHours>,
    pub health: Option<Thresholds>,
    pub history: Option<Retention>,
}

impl Settings {
    pub fn apply(&self, update: Update) -> Result<Settings, String> {
        let mut next = self.clone();
        if let Some(enabled) = update.enabled {
            next.enabled = enabled;
        }
        if let Some(url) = update.webhook_url {
            let url = url.trim().to_string();
            if !url.is_empty() {
                validate_webhook(&url)?;
            }
            next.webhook_url = url;
        }
        if let Some(categories) = update.categories {
            for (category, level) in categories {
                if !events::CATEGORIES.contains(&category.as_str()) || category == "notification" {
                    return Err(format!("Unknown event category “{category}”"));
                }
                if !LEVELS.contains(&level.as_str()) {
                    return Err(format!("“{level}” is not a notification level"));
                }
                next.categories.insert(category, level);
            }
        }
        if let Some(detail) = update.detail {
            if detail != "brief" && detail != "full" {
                return Err("Detail is brief or full".into());
            }
            next.detail = detail;
        }
        if let Some(cooldown) = update.cooldown_secs {
            if cooldown > MAX_COOLDOWN_SECS {
                return Err("The cooldown is at most 24 hours".into());
            }
            next.cooldown_secs = cooldown;
        }
        if let Some(mins) = update.offline_alert_mins {
            if mins > MAX_OFFLINE_ALERT_MINS {
                return Err("Offline alerts wait at most 24 hours".into());
            }
            next.offline_alert_mins = mins;
        }
        if let Some(channels) = update.channels {
            next.channels = next.channels.apply(channels)?;
        }
        if let Some(quiet) = update.quiet_hours {
            quiet.check()?;
            next.quiet_hours = quiet;
        }
        if let Some(health) = update.health {
            health.check()?;
            next.health = health;
        }
        if let Some(history) = update.history {
            next.history = history.clamped();
        }
        Ok(next)
    }
}

/* ------------------------------ status ------------------------------ */

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_attempt_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ok_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_at: Option<u64>,
    /// Events sent, failed after every retry, and dropped (queue full or the
    /// channel turned off meanwhile).
    pub sent: u64,
    pub failed: u64,
    pub dropped: u64,
    /// Held back for every channel alike: by the cooldown, and by quiet hours.
    pub suppressed: u64,
    pub quiet: u64,
    pub queued: usize,
}

struct Notifier {
    settings: RwLock<Settings>,
    /// Set by `init` in the real process; tests keep settings in memory.
    path: OnceLock<PathBuf>,
    push: OnceLock<PushStore>,
    status: Mutex<HashMap<Channel, Status>>,
    /// Held back by the cooldown and by quiet hours.
    held: Mutex<(u64, u64)>,
    /// kind|phone → (last sent, held back since).
    cooldowns: Mutex<HashMap<String, (u64, u32)>>,
    queues: OnceLock<HashMap<Channel, tokio::sync::mpsc::Sender<Event>>>,
    last_offered: Mutex<u64>,
    last_failure_event: Mutex<HashMap<Channel, u64>>,
}

fn notifier() -> &'static Notifier {
    static N: OnceLock<Notifier> = OnceLock::new();
    N.get_or_init(|| Notifier {
        settings: RwLock::new(Settings::default()),
        path: OnceLock::new(),
        push: OnceLock::new(),
        status: Mutex::default(),
        held: Mutex::default(),
        cooldowns: Mutex::default(),
        queues: OnceLock::new(),
        last_offered: Mutex::new(0),
        last_failure_event: Mutex::default(),
    })
}

/// The browsers that asked for notifications. In memory only before `init` (tests).
pub fn push() -> &'static PushStore {
    notifier().push.get_or_init(|| PushStore::open(None))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn settings_path() -> PathBuf {
    crate::data_dir::config_dir().join(FILE_NAME)
}

/// Load the settings file (before the event history opens, for its retention).
pub fn init() -> Settings {
    let path = settings_path();
    let _ = notifier().push.set(PushStore::open(Some(crate::data_dir::config_dir().join(PUSH_FILE))));
    let loaded = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(mut settings) => {
                // A hand-edited file with a bad URL turns Discord off rather than posting elsewhere.
                if !settings.webhook_url.is_empty() && validate_webhook(&settings.webhook_url).is_err() {
                    tracing::warn!("the Discord webhook in {FILE_NAME} is not a Discord webhook URL; ignoring it");
                    settings.webhook_url.clear();
                }
                settings.channels = settings.channels.checked();
                if settings.quiet_hours.check().is_err() {
                    settings.quiet_hours = QuietHours::default();
                }
                if settings.health.check().is_err() {
                    settings.health = Thresholds::default();
                }
                settings.history = settings.history.clamped();
                settings
            }
            Err(error) => {
                tracing::warn!(%error, "cannot read {FILE_NAME}; using defaults");
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    };
    if notifier().path.set(path).is_ok() {
        *notifier().settings.write().unwrap_or_else(|e| e.into_inner()) = loaded.clone();
    }
    loaded
}

fn save(settings: &Settings) -> Result<(), String> {
    let Some(path) = notifier().path.get() else { return Ok(()) };
    crate::private_file::write_json(path, settings).map_err(|e| format!("cannot save the notification settings: {e}"))
}

pub fn settings() -> Settings {
    notifier().settings.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A channel's delivery figures, with what the shared rules held back.
fn status_of(channel: Channel) -> Status {
    let n = notifier();
    let mut status = lock(&n.status).get(&channel).cloned().unwrap_or_default();
    status.queued = n.queues.get().and_then(|q| q.get(&channel)).map(|q| QUEUE - q.capacity()).unwrap_or(0);
    (status.suppressed, status.quiet) = *lock(&n.held);
    status
}

/// How each alert channel has been doing, without addresses or error texts (those can quote an address).
pub fn delivery() -> Value {
    let s = settings();
    let channels = Channel::ALL.into_iter().map(|channel| {
        let status = status_of(channel);
        let figures = json!({
            "active": s.active(channel),
            "lastAttemptAt": status.last_attempt_at,
            "lastOkAt": status.last_ok_at,
            "lastErrorAt": status.last_error_at,
            "sent": status.sent,
            "failed": status.failed,
            "dropped": status.dropped,
            "suppressed": status.suppressed,
            "quiet": status.quiet,
            "queued": status.queued,
        });
        (channel.id().to_string(), figures)
    });
    Value::Object(channels.collect())
}

pub fn public_settings() -> PublicSettings {
    let s = settings();
    let mut channels = json!(s.channels.public());
    for channel in Channel::ALL {
        if let Some(entry) = channels.get_mut(channel.id()) {
            entry["status"] = json!(status_of(channel));
        }
    }
    channels["browsers"]["count"] = json!(push().list().len());
    let quiet_now = s.quiet_hours.holds(&Event::new("system", "system.probe", Severity::Debug, ""), minute_of_day());
    PublicSettings {
        enabled: s.enabled,
        webhook_set: !s.webhook_url.is_empty(),
        webhook_hint: webhook_hint(&s.webhook_url),
        // With the categories that came after the file was saved.
        categories: default_levels().into_iter().chain(s.categories).collect(),
        detail: s.detail,
        cooldown_secs: s.cooldown_secs,
        offline_alert_mins: s.offline_alert_mins,
        quiet_hours: s.quiet_hours,
        quiet_now,
        health: s.health,
        health_defaults: Thresholds::default(),
        history: s.history,
        status: status_of(Channel::Discord),
        channels,
        clock: chrono::Local::now().format("%H:%M").to_string(),
    }
}

pub fn update(change: Update) -> Result<PublicSettings, String> {
    let n = notifier();
    let (before, next) = {
        let mut guard = n.settings.write().unwrap_or_else(|e| e.into_inner());
        let before = guard.clone();
        let next = guard.apply(change)?;
        save(&next)?;
        *guard = next.clone();
        (before, next)
    };
    if before.history != next.history {
        events::log().set_retention(next.history);
    }
    for channel in Channel::ALL {
        if before.configured(channel) == next.configured(channel) {
            continue;
        }
        // A new address starts with a clean slate.
        lock(&n.status).remove(&channel);
        lock(&n.cooldowns).clear();
        let what = match (channel, next.complete(channel)) {
            (Channel::Discord, true) => "Discord webhook changed".to_string(),
            (Channel::Discord, false) => "Discord webhook removed".to_string(),
            (_, true) => format!("{} notifications changed", channel.label()),
            (_, false) => format!("{} notifications removed or not complete", channel.label()),
        };
        events::record(Event::new("notification", "notification.configured", Severity::Info, what).source("settings"));
    }
    Ok(public_settings())
}

/* ------------------------------ queue ------------------------------ */

/// Offer a new event to every channel that is set up. Never blocks and never fails the caller.
pub fn offer(event: &Event) {
    let n = notifier();
    let Some(queues) = n.queues.get() else { return };
    {
        // Each event is offered once, even if a caller records it twice.
        let mut last = lock(&n.last_offered);
        if event.id != 0 && event.id <= *last {
            return;
        }
        *last = event.id;
    }
    let s = settings();
    let to: Vec<Channel> = Channel::ALL.into_iter().filter(|c| s.active(*c)).collect();
    if to.is_empty() || !s.wants(event) {
        return;
    }
    if s.quiet_hours.holds(event, minute_of_day()) {
        lock(&n.held).1 += 1;
        return;
    }
    let key = format!("{}|{}", event.kind, event.device_id.as_deref().unwrap_or(""));
    let now = now_ms();
    let held = {
        let mut cooldowns = lock(&n.cooldowns);
        let entry = cooldowns.entry(key).or_insert((0, 0));
        if entry.0 > 0 && now.saturating_sub(entry.0) < s.cooldown_secs * 1000 {
            entry.1 += 1;
            lock(&n.held).0 += 1;
            return;
        }
        let held = entry.1;
        *entry = (now, 0);
        held
    };
    let mut event = event.clone();
    if held > 0 {
        event.meta.insert("heldBack".into(), held.into());
    }
    for channel in to {
        if queues.get(&channel).is_none_or(|q| q.try_send(event.clone()).is_err()) {
            lock(&n.status).entry(channel).or_default().dropped += 1;
        }
    }
}

/// Start one sender per channel (once per process).
pub fn start(host: String) {
    let n = notifier();
    if n.queues.get().is_some() {
        return;
    }
    let mut queues = HashMap::new();
    let mut workers = Vec::new();
    for channel in Channel::ALL {
        let (tx, rx) = tokio::sync::mpsc::channel::<Event>(QUEUE);
        queues.insert(channel, tx);
        workers.push((channel, rx));
    }
    if n.queues.set(queues).is_err() {
        return;
    }
    shots::start(host.clone());
    for (channel, rx) in workers {
        tokio::spawn(work(channel, rx, host.clone()));
    }
}

async fn work(channel: Channel, mut rx: tokio::sync::mpsc::Receiver<Event>, host: String) {
    while let Some(first) = rx.recv().await {
        let mut batch = vec![first];
        tokio::time::sleep(BATCH_WAIT).await;
        while let Ok(more) = rx.try_recv() {
            batch.push(more);
            if batch.len() >= 50 {
                break;
            }
        }
        let s = settings();
        if !s.active(channel) {
            lock(&notifier().status).entry(channel).or_default().dropped += batch.len() as u64;
            continue;
        }
        for (result, count) in send(channel, &s, &batch, &host, &Backoff::default()).await {
            note_result(channel, &result, count, true);
        }
    }
}

/// Send a batch to one channel. One result per message, with how many events it held.
async fn send(channel: Channel, s: &Settings, batch: &[Event], host: &str, backoff: &Backoff) -> Vec<(Result<(), String>, u64)> {
    let count = batch.len() as u64;
    let result = match channel {
        Channel::Discord => {
            let mut results = Vec::new();
            for payload in discord_payloads(batch, &s.detail, host) {
                let count = payload["embeds"].as_array().map(Vec::len).unwrap_or(0) as u64;
                results.push((deliver_discord(&s.webhook_url, &payload, backoff).await, count));
            }
            return results;
        }
        Channel::Webhook => channels::send_webhook(&s.channels.webhook, batch, &s.detail, host, backoff).await,
        Channel::Ntfy => channels::send_ntfy(&s.channels.ntfy, batch, &s.detail, host, backoff).await,
        Channel::Telegram => channels::send_telegram(channels::TELEGRAM_API, &s.channels.telegram, batch, &s.detail, host, backoff).await,
        Channel::Browsers => push().send(batch, &s.detail, host, crate::web_auth::may_see_events, backoff).await,
    };
    vec![(result, count)]
}

/// Update the delivery status; `report` also notes failures and recovery in
/// the history (a test send reports its own result instead).
fn note_result(channel: Channel, result: &Result<(), String>, count: u64, report: bool) {
    let n = notifier();
    let now = now_ms();
    let was_failing = {
        let mut all = lock(&n.status);
        let status = all.entry(channel).or_default();
        let was_failing = status.last_error_at.is_some_and(|e| status.last_ok_at.is_none_or(|ok| e > ok));
        status.last_attempt_at = Some(now);
        match result {
            Ok(()) => {
                status.sent += count;
                status.last_ok_at = Some(now);
            }
            Err(error) => {
                status.failed += count;
                status.last_error = Some(error.clone());
                status.last_error_at = Some(now);
            }
        }
        was_failing
    };
    if !report {
        return;
    }
    match result {
        Ok(()) if was_failing => {
            events::record(Event::new("notification", "notification.recovered", Severity::Info, format!("{} notifications are being delivered again", channel.label())).source(channel.id()));
        }
        Err(error) => {
            let mut last = lock(&n.last_failure_event);
            if now.saturating_sub(last.get(&channel).copied().unwrap_or(0)) >= FAILURE_EVENT_EVERY_MS {
                last.insert(channel, now);
                drop(last);
                events::record(
                    Event::new("notification", "notification.failed", Severity::Warning, format!("{count} {} notification(s) could not be sent", channel.label()))
                        .detail(error.clone())
                        .source(channel.id()),
                );
            }
        }
        _ => {}
    }
}

/// Send a test message on `channel`, with `draft` laid over the saved settings when there is one (nothing is saved).
pub async fn send_test(channel: Channel, draft: Option<Update>, host: &str) -> Result<String, String> {
    let saved = settings();
    let typed = draft.is_some();
    let mut s = match draft {
        // Only what belongs to the channels can be tried out.
        Some(draft) => saved.apply(Update { webhook_url: draft.webhook_url.filter(|u| !u.trim().is_empty()), channels: draft.channels, ..Update::default() })?,
        None => saved.clone(),
    };
    s.detail = "full".into();
    // A channel can be tested while it is turned off.
    if !s.complete(channel) {
        return Err(match channel {
            Channel::Discord => "Add a Discord webhook URL first",
            Channel::Webhook => "Add the webhook's address first",
            Channel::Ntfy => "Add an ntfy topic first",
            Channel::Telegram => "Add the bot token and the chat ID first",
            Channel::Browsers => "Turn notifications on in a browser first",
        }
        .into());
    }
    let event = Event::new("notification", "notification.test", Severity::Info, "Test notification from ADBoard")
        .detail("If you can read this, ADBoard's notifications arrive here.")
        .source("settings");
    let results = send(channel, &s, &[event], host, &Backoff { attempts: 2, ..Backoff::default() }).await;
    let result = results.into_iter().map(|(r, _)| r).find(Result::is_err).unwrap_or(Ok(()));
    // Values that are not saved yet do not change the saved channel's status.
    if !typed || s.configured(channel) == saved.configured(channel) {
        note_result(channel, &result, 1, false);
    }
    let label = channel.label();
    match result {
        Ok(()) => {
            events::record(Event::new("notification", "notification.test", Severity::Info, format!("Test notification sent ({label})")).source("settings"));
            Ok(match channel {
                Channel::Discord => "Sent. Check the Discord channel.".into(),
                Channel::Browsers => "Sent. It can take a few seconds to appear.".into(),
                _ => format!("Sent with {label}. Check that it arrived."),
            })
        }
        Err(error) => {
            events::record(Event::new("notification", "notification.test_failed", Severity::Warning, format!("Test notification failed ({label})")).detail(error.clone()).source("settings"));
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests;
