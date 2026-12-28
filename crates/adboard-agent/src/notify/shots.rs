//! Pictures of a macro's screenshot steps, sent to the Discord webhook of the settings.
//!
//! They are wanted one by one, so they skip the batches and the cooldown per kind of event that alerts have. What holds
//! them back is their step's own cooldown, a hard cap per phone and in all, and quiet hours. A run never waits here: it
//! gets an answer at once, and the outcome of the upload is written into the picture's event later.

use super::discord::{self, embed};
use super::http::Backoff;
use super::{clip, lock, minute_of_day, note_result, settings, Channel, Settings};
use crate::events::{self, now_ms, redact, Event, Severity};
use crate::flow::ports::{DiscordAsk, Fate};
use adboard_protocol::FlowScreenshot;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;

/// Pictures waiting to be sent. Only their paths wait, so this bounds nothing large.
const QUEUE: usize = 32;
/// However a macro is written: pictures a minute, of one phone and of all. Discord takes 30 a minute on one webhook.
const PER_PHONE: usize = 6;
const IN_ALL: usize = 20;
const MINUTE_MS: u64 = 60_000;
/// Under Discord's limit for a file. A larger picture is sent smaller; the one in Files stays as it is.
const MAX_UPLOAD: usize = 7 * 1024 * 1024 + 512 * 1024;
/// No screenshot is this large: somebody put another file in its place.
const MAX_FILE: u64 = 64 * 1024 * 1024;
/// A picture takes longer than an alert, which has 10 s.
const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CAPTION: usize = 1000;
/// Outcomes remembered for the run list.
const REMEMBERED: usize = 1000;

/// A kept picture, on its way to Discord.
pub struct Shot {
    pub id: String,
    pub file: PathBuf,
    pub event: Event,
}

/// A place in the queue, held while the picture's event is written.
pub type Place = mpsc::OwnedPermit<Shot>;

/// A caption as Discord gets it: one line, no secrets, not too long.
pub fn caption(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect::<String>();
    clip(&redact(&line), MAX_CAPTION)
}

/* ------------------------------ may it go ------------------------------ */

/// What the settings alone say about a picture now.
fn allowed(s: &Settings, ask: &DiscordAsk, on_agent: bool, minute: u32) -> Result<(), Fate> {
    if !s.complete(Channel::Discord) {
        return Err(if on_agent {
            Fate::new("remote_agent_unsupported", "this ADBoard is in Agent mode and has no Discord of its own; pictures are not passed on to the controller".to_string())
        } else {
            Fate::new("skipped", "Discord is not set up".to_string())
        });
    }
    if !s.active(Channel::Discord) {
        return Err(Fate::new("skipped", "Discord is turned off".to_string()));
    }
    let probe = Event::new("macro", "macro.screenshot", Severity::Info, "");
    if !ask.ignore_quiet_hours && s.quiet_hours.holds(&probe, minute) {
        return Err(Fate::new("quiet_hours", None));
    }
    Ok(())
}

/// Remembers what was let through.
#[derive(Default)]
struct Gate {
    /// Step and phone → when its last picture went.
    last: HashMap<String, u64>,
    /// Phone and time of every picture of the last minute.
    recent: VecDeque<(String, u64)>,
}

impl Gate {
    fn pass(&mut self, step: &str, phone: &str, cooldown_secs: u64, now: u64) -> Result<(), String> {
        while self.recent.front().is_some_and(|(_, at)| at + MINUTE_MS <= now) {
            self.recent.pop_front();
        }
        if self.last.get(step).is_some_and(|at| now < at + cooldown_secs * 1000) {
            return Err(format!("the step's cooldown of {cooldown_secs} s"));
        }
        if self.recent.iter().filter(|(p, _)| p == phone).count() >= PER_PHONE {
            return Err(format!("at most {PER_PHONE} pictures of a phone a minute"));
        }
        if self.recent.len() >= IN_ALL {
            return Err(format!("at most {IN_ALL} pictures a minute"));
        }
        self.last.retain(|_, at| now < *at + crate::flow::schema::MAX_DISCORD_COOLDOWN_SECS * 1000);
        self.last.insert(step.to_string(), now);
        self.recent.push_back((phone.to_string(), now));
        Ok(())
    }
}

fn gate() -> &'static Mutex<Gate> {
    static GATE: OnceLock<Mutex<Gate>> = OnceLock::new();
    GATE.get_or_init(Mutex::default)
}

fn queue() -> &'static OnceLock<mpsc::Sender<Shot>> {
    static SENDER: OnceLock<mpsc::Sender<Shot>> = OnceLock::new();
    &SENDER
}

/// For a dry run: what the settings would do with the picture. Uses up nothing.
pub fn would_send(ask: &DiscordAsk, on_agent: bool) -> Fate {
    allowed(&settings(), ask, on_agent, minute_of_day()).err().unwrap_or_else(|| Fate::new("would_send", None))
}

/// May this picture go? With a place in the queue when it may. `step` names the step on that phone, for its cooldown.
pub fn ask(ask: &DiscordAsk, step: &str, phone: &str, on_agent: bool) -> (Fate, Option<Place>) {
    if let Err(fate) = allowed(&settings(), ask, on_agent, minute_of_day()) {
        return (fate, None);
    }
    let Some(place) = queue().get().and_then(|q| q.clone().try_reserve_owned().ok()) else {
        lock(&super::notifier().status).entry(Channel::Discord).or_default().dropped += 1;
        return (Fate::new("rate_limited", "too many pictures are waiting already".to_string()), None);
    };
    match lock(gate()).pass(step, phone, ask.cooldown_secs, now_ms()) {
        Ok(()) => (Fate::new("queued", None), Some(place)),
        Err(why) => (Fate::new("rate_limited", why), None),
    }
}

pub fn send(place: Place, shot: Shot) {
    place.send(shot);
}

/* ------------------------------ outcomes ------------------------------ */

#[derive(Default)]
struct Outcomes {
    by_id: HashMap<String, Fate>,
    order: VecDeque<String>,
}

fn outcomes() -> &'static Mutex<Outcomes> {
    static ALL: OnceLock<Mutex<Outcomes>> = OnceLock::new();
    ALL.get_or_init(Mutex::default)
}

/// The upload is over: into the picture's event, and for the run list.
pub(super) fn settle(id: &str, fate: Fate) {
    let failed = fate.status == "failed";
    events::log().amend(
        |e| e.kind == "macro.screenshot" && e.meta.get("shotId").and_then(Value::as_str) == Some(id),
        |e| {
            e.meta.insert("discordStatus".into(), fate.status.as_str().into());
            match &fate.reason {
                Some(reason) => e.meta.insert("discordReason".into(), reason.as_str().into()),
                None => e.meta.remove("discordReason"),
            };
            if failed {
                e.severity = e.severity.max(Severity::Warning);
            }
        },
    );
    let mut all = lock(outcomes());
    if all.by_id.insert(id.to_string(), fate).is_none() {
        all.order.push_back(id.to_string());
    }
    while all.order.len() > REMEMBERED {
        if let Some(old) = all.order.pop_front() {
            all.by_id.remove(&old);
        }
    }
}

/// Put in what became of a picture that was waiting.
pub fn refresh(shot: &mut FlowScreenshot) {
    if shot.discord_status.as_deref() != Some("queued") {
        return;
    }
    if let Some(fate) = lock(outcomes()).by_id.get(&shot.id) {
        (shot.discord_status, shot.discord_reason) = (Some(fate.status.clone()), fate.reason.clone());
    }
}

/* ------------------------------ sending ------------------------------ */

/// Start the sender (once per process).
pub(super) fn start(host: String) {
    let (tx, rx) = mpsc::channel::<Shot>(QUEUE);
    if queue().set(tx).is_ok() {
        tokio::spawn(work(rx, host, settings, Backoff { timeout: TIMEOUT, ..Backoff::default() }));
    }
}

/// One picture after the other, each with the settings of that moment.
async fn work(mut rx: mpsc::Receiver<Shot>, host: String, settings: impl Fn() -> Settings, backoff: Backoff) {
    while let Some(shot) = rx.recv().await {
        let s = settings();
        if !s.active(Channel::Discord) {
            settle(&shot.id, Fate::new("skipped", "Discord was turned off".to_string()));
            continue;
        }
        let result = deliver(&s.webhook_url, &shot, &host, MAX_UPLOAD, &backoff).await;
        note_result(Channel::Discord, &result, 1, true);
        settle(&shot.id, result.err().map_or_else(|| Fate::new("sent", None), |why| Fate::new("failed", why)));
    }
}

/// A name Discord keeps as it is, so that `attachment://` finds the file: it changes anything but these characters.
fn attachment_name(event: &Event) -> String {
    let tag = event.meta.get("tag").and_then(Value::as_str).unwrap_or_default();
    let safe: String = tag.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(80).collect();
    format!("{}.png", if safe.trim_matches('_').is_empty() { "screenshot" } else { &safe })
}

/// The message with the picture in its embed.
fn message(event: &Event, host: &str, file: &str) -> Value {
    let mut embed = embed(event, "full", host);
    if let Some(fields) = embed["fields"].as_array_mut() {
        for (name, key) in [("Step", "step"), ("File", "path")] {
            if let Some(value) = event.meta.get(key).and_then(Value::as_str) {
                fields.push(json!({ "name": name, "value": clip(value, 300), "inline": key == "step" }));
            }
        }
    }
    embed["image"] = json!({ "url": format!("attachment://{file}") });
    json!({ "username": "ADBoard", "allowed_mentions": { "parse": [] }, "embeds": [embed] })
}

/// Read the picture, make it small enough and send it.
pub(super) async fn deliver(url: &str, shot: &Shot, host: &str, max_bytes: usize, backoff: &Backoff) -> Result<(), String> {
    let gone = |_| "the picture is no longer in Files".to_string();
    if tokio::fs::metadata(&shot.file).await.map_err(gone)?.len() > MAX_FILE {
        return Err("the file is too large to be a screenshot".into());
    }
    let png = tokio::fs::read(&shot.file).await.map_err(gone)?;
    let png = if png.len() <= max_bytes {
        png
    } else {
        tokio::task::spawn_blocking(move || crate::imaging::fit(png, u32::MAX, max_bytes)).await.map_err(|e| e.to_string())??.png
    };
    let name = attachment_name(&shot.event);
    discord::deliver_picture(url, &message(&shot.event, host, &name), &name, &png, backoff).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(ignore_quiet_hours: bool) -> DiscordAsk {
        DiscordAsk { caption: String::new(), cooldown_secs: 0, ignore_quiet_hours }
    }

    #[test]
    fn the_settings_decide_first() {
        let status = |s: &Settings, ignore: bool, agent: bool, minute: u32| allowed(s, &asks(ignore), agent, minute).map_or_else(|f| f.status, |()| "ok".into());
        let mut s = Settings::default();
        assert_eq!(status(&s, false, false, 0), "skipped");
        assert_eq!(status(&s, false, true, 0), "remote_agent_unsupported");
        s.webhook_url = "https://discord.com/api/webhooks/1/x".into();
        assert_eq!((status(&s, false, false, 0), status(&s, false, true, 0)), ("ok".into(), "ok".into()), "an agent with its own Discord uses it");
        s.quiet_hours.enabled = true;
        // 23:00 is inside 22:00 to 07:00.
        assert_eq!((status(&s, false, false, 23 * 60), status(&s, true, false, 23 * 60), status(&s, false, false, 12 * 60)), ("quiet_hours".into(), "ok".into(), "ok".into()));
        s.enabled = false;
        assert_eq!(status(&s, true, false, 0), "skipped");
    }

    #[test]
    fn a_loop_cannot_flood_the_channel() {
        let mut gate = Gate::default();
        let now = 1_000_000;
        assert!(gate.pass("a|p1", "p1", 30, now).is_ok());
        assert!(gate.pass("a|p1", "p1", 30, now + 29_999).unwrap_err().contains("30 s"));
        assert!(gate.pass("a|p2", "p2", 30, now + 1).is_ok(), "another phone has its own cooldown");
        assert!(gate.pass("a|p1", "p1", 30, now + 30_000).is_ok());
        // Without any cooldown the caps hold.
        let mut gate = Gate::default();
        assert_eq!((0..100).filter(|n| gate.pass("s", "p", 0, now + n).is_ok()).count(), PER_PHONE);
        assert_eq!((0..100).filter(|n| gate.pass("s", &format!("q{n}"), 0, now + n).is_ok()).count(), IN_ALL - PER_PHONE);
        assert!(gate.pass("s", "p", 0, now + MINUTE_MS + 100).is_ok(), "a minute later there is room again");
    }

    #[test]
    fn the_outcome_reaches_the_event_and_the_run() {
        let id = format!("shot-{}", uuid::Uuid::new_v4().simple());
        let event = || Event::new("macro", "macro.screenshot", Severity::Info, "Farm saved a screenshot").run("run-shots").meta("shotId", id.as_str()).meta("discordStatus", "queued");
        events::log().record(event()).unwrap();
        assert!(events::log().record(Event { summary: "Farm saved a screenshot".into(), ..event().meta("shotId", "other") }).is_some(), "each picture is an event of its own");
        let mut kept = FlowScreenshot { id: id.clone(), discord_status: Some("queued".into()), ..Default::default() };
        refresh(&mut kept);
        assert_eq!(kept.discord_status.as_deref(), Some("queued"));
        let url = "https://discord.com/api/webhooks/123456/abcdefghijklmnopqrstuvwxyz";
        settle(&id, Fate::new("failed", format!("no answer from {url}")));
        refresh(&mut kept);
        assert_eq!(kept.discord_status.as_deref(), Some("failed"));
        let page = events::log().query(&events::Query { run: Some("run-shots".into()), ..Default::default() });
        let found = page.events.iter().find(|e| e.meta["shotId"] == id.as_str()).unwrap();
        assert_eq!((found.severity, &found.meta["discordStatus"]), (Severity::Warning, &json!("failed")));
        assert!(!serde_json::to_string(found).unwrap().contains("abcdefghij"));
    }

    #[tokio::test]
    async fn a_waiting_picture_is_sent_and_its_event_says_so() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/webhooks/123456/token", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for answer in ["HTTP/1.1 204 No Content\r\n\r\n", "HTTP/1.1 404 Not Found\r\n\r\n"] {
                let (mut socket, _) = listener.accept().await.unwrap();
                // The whole message is in once its last boundary is.
                let mut seen = Vec::new();
                while !seen.ends_with(b"--\r\n") && socket.read_buf(&mut seen).await.unwrap() > 0 {}
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let file = std::env::temp_dir().join(format!("adboard-waiting-{}.png", uuid::Uuid::new_v4().simple()));
        std::fs::write(&file, b"\x89PNG small").unwrap();
        let run = format!("run-{}", uuid::Uuid::new_v4().simple());
        let (tx, rx) = mpsc::channel(QUEUE);
        for id in ["one", "two"].map(|n| format!("{run}-{n}")) {
            let event = Event::new("macro", "macro.screenshot", Severity::Info, "x").run(&run).meta("shotId", id.as_str()).meta("discordStatus", "queued");
            events::log().record(event.clone()).unwrap();
            send(tx.clone().try_reserve_owned().unwrap(), Shot { id, file: file.clone(), event });
        }
        drop(tx);
        let quick = Backoff { attempts: 1, base: Duration::ZERO, max_wait: Duration::ZERO, timeout: Duration::from_secs(10) };
        work(rx, "PC".into(), || Settings { webhook_url: url.clone(), ..Settings::default() }, quick).await;
        let page = events::log().query(&events::Query { run: Some(run), ..Default::default() });
        let said: Vec<_> = page.events.iter().map(|e| (e.severity, e.meta["discordStatus"].as_str().unwrap())).collect();
        assert_eq!(said, [(Severity::Warning, "failed"), (Severity::Info, "sent")], "newest first");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn captions_and_names_are_safe() {
        assert_eq!(caption("  level\n 7\u{7} "), "level 7");
        assert!(!caption("https://discord.com/api/webhooks/123456/abcdefghijklmnopqrstuvwxyz").contains("abcdef"));
        let named = |tag: &str| attachment_name(&Event::new("macro", "macro.screenshot", Severity::Info, "x").meta("tag", tag));
        assert_eq!(named("SM-G935F level 7.5"), "SM-G935F_level_7_5.png");
        assert_eq!(named("日本"), "screenshot.png");
    }
}
