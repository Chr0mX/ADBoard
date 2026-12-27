//! Health events: a phone that is hot, nearly empty or nearly full, and a live picture that stops or crawls.
//!
//! Limits are in `config/monitoring.json` (`health`, see [`Thresholds`]); 0 turns one off. Each check raises one event
//! when a limit is passed and one when things are fine again. In between nothing is repeated, a value has to pass the
//! limit twice in a row, and "fine again" lies a little on the other side of it, so a value that wavers around the limit
//! cannot fill the history. The decisions are pure functions; [`spawn`] feeds them.
//!
//! Only phones on this computer are watched: another ADBoard agent watches its own and sends its events along.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use adboard_protocol::{Device, DeviceStatus};
use serde::{Deserialize, Serialize};

use crate::device_manager::AppState;
use crate::events::{record, Event, Severity};

const TICK: Duration = Duration::from_secs(5);
/// Battery values are read about every 15 s.
const PHONE_EVERY: Duration = Duration::from_secs(15);
const STORAGE_EVERY: Duration = Duration::from_secs(5 * 60);
/// The same alarm for the same phone is raised at most this often.
const RAISE_EVERY: Duration = Duration::from_secs(30 * 60);
const GB: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Thresholds {
    /// Battery temperature from which a phone counts as hot, in °C.
    pub battery_hot_c: u32,
    /// Battery level from which an uncharged phone counts as low, in percent.
    pub battery_low_pct: u32,
    /// Free storage at or under this share, or under this many GB, counts as low.
    pub storage_low_pct: u32,
    pub storage_low_gb: u32,
    /// Seconds without a new picture after a touch, on a stream somebody watches.
    pub stream_stall_secs: u32,
    /// Pictures per second under which a stream that was fluent counts as crawling.
    pub min_fps: u32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self { battery_hot_c: 42, battery_low_pct: 15, storage_low_pct: 10, storage_low_gb: 2, stream_stall_secs: 20, min_fps: 3 }
    }
}

impl Thresholds {
    pub fn check(&self) -> Result<(), String> {
        let limits = [
            ("The temperature limit", self.battery_hot_c, 30, 70, "°C"),
            ("The battery limit", self.battery_low_pct, 1, 50, "%"),
            ("The storage limit", self.storage_low_pct, 1, 50, "%"),
            ("The storage limit", self.storage_low_gb, 1, 100, "GB"),
            ("The picture limit", self.stream_stall_secs, 10, 600, "seconds"),
            ("The frame rate limit", self.min_fps, 1, 30, "pictures per second"),
        ];
        for (what, value, low, high, unit) in limits {
            if value != 0 && !(low..=high).contains(&value) {
                return Err(format!("{what} is {low} to {high} {unit}, or 0 for off"));
            }
        }
        Ok(())
    }
}

/* ------------------------------ one alarm ------------------------------ */

#[derive(Debug, PartialEq)]
enum Change {
    Raised,
    Cleared,
}

#[derive(Debug, Default)]
struct Alarm {
    on: bool,
    /// Raised without an event, because the last one was a short while ago.
    quiet: bool,
    streak: u32,
    raised_at: Option<Instant>,
}

impl Alarm {
    /// `over`: past the limit. `fine`: clearly back inside it. Neither: in between, where nothing changes.
    fn step(&mut self, over: bool, fine: bool, needed: u32, now: Instant) -> Option<Change> {
        if self.on {
            if !fine {
                return None;
            }
            self.on = false;
            self.streak = 0;
            return (!std::mem::take(&mut self.quiet)).then_some(Change::Cleared);
        }
        if !over {
            self.streak = 0;
            return None;
        }
        self.streak += 1;
        if self.streak < needed {
            return None;
        }
        self.on = true;
        self.quiet = self.raised_at.is_some_and(|at| now.saturating_duration_since(at) < RAISE_EVERY);
        if self.quiet {
            return None;
        }
        self.raised_at = Some(now);
        Some(Change::Raised)
    }
}

/* ------------------------------ phones ------------------------------ */

#[derive(Default)]
struct PhoneAlarms {
    hot: Alarm,
    low: Alarm,
    storage: Alarm,
}

fn event(kind: &str, severity: Severity, device: &Device, summary: String) -> Event {
    Event::new("health", kind, severity, summary).about(device).source("health")
}

/// "Fine again" belongs to an alarm that was sent, so it may be sent too.
fn over(kind: &str, device: &Device, summary: String) -> Event {
    event(kind, Severity::Info, device, summary).meta("alerted", true)
}

impl PhoneAlarms {
    fn battery(&mut self, limits: &Thresholds, device: &Device, discharging: bool, now: Instant) -> Vec<Event> {
        let mut out = Vec::new();
        let name = &device.name;
        if let Some(temperature) = device.temperature_c.filter(|t| t.is_finite()) {
            let limit = limits.battery_hot_c as f32;
            let on = limits.battery_hot_c > 0;
            match self.hot.step(on && temperature >= limit, !on || temperature <= limit - 3.0, 2, now) {
                Some(Change::Raised) => {
                    let severity = if temperature >= limit + 5.0 { Severity::Error } else { Severity::Warning };
                    out.push(
                        event("health.battery_hot", severity, device, format!("{name} is hot: {temperature:.1} °C"))
                            .detail(format!("The limit is {} °C. Take it off the charger, lower the stream quality, or let it cool down.", limits.battery_hot_c))
                            .meta("temperatureC", f64::from((temperature * 10.0).round()) / 10.0),
                    );
                }
                Some(Change::Cleared) => out.push(over("health.battery_cooled", device, format!("{name} has cooled down to {temperature:.1} °C"))),
                None => {}
            }
        }
        if let Some(level) = device.battery.map(u32::from) {
            let limit = limits.battery_low_pct;
            match self.low.step(limit > 0 && level <= limit && discharging, limit == 0 || !discharging || level >= limit + 5, 2, now) {
                Some(Change::Raised) => out.push(
                    event("health.battery_low", Severity::Warning, device, format!("{name}'s battery is at {level} % and not charging")).meta("battery", level),
                ),
                Some(Change::Cleared) => {
                    out.push(over("health.battery_ok", device, if discharging { format!("{name}'s battery is back at {level} %") } else { format!("{name} is charging again ({level} %)") }))
                }
                None => {}
            }
        }
        out
    }

    /// `total` and `free` in bytes.
    fn storage(&mut self, limits: &Thresholds, device: &Device, total: u64, free: u64, now: Instant) -> Option<Event> {
        if total == 0 {
            return None;
        }
        let share = free as f64 * 100.0 / total as f64;
        let (pct, gb) = (f64::from(limits.storage_low_pct), f64::from(limits.storage_low_gb));
        let free_gb = free as f64 / GB as f64;
        let low = (pct > 0.0 && share <= pct) || (gb > 0.0 && free_gb < gb);
        let fine = (pct == 0.0 || share > pct + 2.0) && (gb == 0.0 || free_gb > gb + 0.5);
        let name = &device.name;
        match self.storage.step(low, fine, 1, now)? {
            Change::Raised => Some(
                event("health.storage_low", Severity::Warning, device, format!("{name} is nearly full: {free_gb:.1} GB free ({share:.0} %)"))
                    .meta("freeBytes", free)
                    .meta("totalBytes", total),
            ),
            Change::Cleared => Some(over("health.storage_ok", device, format!("{name} has space again: {free_gb:.1} GB free"))),
        }
    }
}

/// Whether the battery is running down, as `dumpsys battery` last said. Kept here because no page needs it.
fn charging() -> &'static Mutex<HashMap<String, bool>> {
    static MAP: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    MAP.get_or_init(Mutex::default)
}

/// The phone poll read this phone's battery.
pub fn note_discharging(serial: &str, discharging: Option<bool>) {
    let mut map = charging().lock().unwrap_or_else(|e| e.into_inner());
    match discharging {
        Some(value) => {
            map.insert(serial.to_string(), value);
        }
        None => {
            map.remove(serial);
        }
    }
}

/* ------------------------------ streams ------------------------------ */

/// Frame rate that counts as fluent: only a stream that got this far can "drop".
const FLUENT_FPS: f64 = 15.0;
const FPS_WINDOW: Duration = Duration::from_secs(10);
/// How long the best rate is remembered.
const BEST_FOR: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct StreamWatch {
    stalled: Alarm,
    crawling: Alarm,
    /// Frames counted at each look, for the last window.
    looks: VecDeque<(Instant, u64)>,
    best: Option<(Instant, f64)>,
}

struct StreamSeen {
    input_at: Option<Instant>,
    frame_at: Option<Instant>,
    frames: u64,
}

impl StreamWatch {
    fn step(&mut self, limits: &Thresholds, device: &Device, seen: &StreamSeen, now: Instant) -> Vec<Event> {
        let mut out = Vec::new();
        let name = &device.name;
        // A still screen sends nothing, so only a touch tells a stall from a pause.
        let waiting = seen.input_at.filter(|input| seen.frame_at.is_none_or(|frame| frame < *input)).map(|input| now.saturating_duration_since(input));
        let limit = Duration::from_secs(u64::from(limits.stream_stall_secs));
        let stalled = !limit.is_zero() && waiting.is_some_and(|w| w >= limit && w < limit * 10);
        match self.stalled.step(stalled, limit.is_zero() || waiting.is_none(), 1, now) {
            Some(Change::Raised) => out.push(
                event("health.stream_stalled", Severity::Warning, device, format!("No new picture from {name} for {} s", limits.stream_stall_secs))
                    .detail("It was touched, but its screen did not change. ADBoard already asked the phone for a new picture. The phone's screen may be off or locked; if not, use Reconnect video."),
            ),
            Some(Change::Cleared) => out.push(over("health.stream_ok", device, format!("The picture of {name} moves again"))),
            None => {}
        }

        if self.looks.back().is_some_and(|(_, frames)| *frames > seen.frames) {
            // Another stream: counting starts again.
            self.looks.clear();
            self.best = None;
        }
        self.looks.push_back((now, seen.frames));
        while self.looks.len() > 1 && now.saturating_duration_since(self.looks[1].0) >= FPS_WINDOW {
            self.looks.pop_front();
        }
        let (first_at, first) = self.looks[0];
        let span = now.saturating_duration_since(first_at);
        if span < FPS_WINDOW {
            return out;
        }
        let fps = (seen.frames - first) as f64 / span.as_secs_f64();
        if self.best.is_none_or(|(at, best)| fps >= best || now.saturating_duration_since(at) > BEST_FOR) {
            self.best = Some((now, fps));
        }
        let touched = seen.input_at.is_some_and(|input| now.saturating_duration_since(input) <= FPS_WINDOW);
        let fluent_before = self.best.is_some_and(|(_, best)| best >= FLUENT_FPS);
        let min = f64::from(limits.min_fps);
        // Two looks per window: six of them are half a minute.
        match self.crawling.step(min > 0.0 && touched && fluent_before && fps < min, min == 0.0 || fps >= min * 2.0, 6, now) {
            Some(Change::Raised) => out.push(
                event("health.fps_low", Severity::Warning, device, format!("The picture of {name} dropped to {fps:.1} pictures per second"))
                    .detail("It was fluent a few minutes ago and is being touched. The phone may be hot or busy; a lower quality in Settings, Stream helps."),
            ),
            Some(Change::Cleared) => out.push(over("health.fps_ok", device, format!("The picture of {name} is fluent again"))),
            None => {}
        }
        out
    }
}

/* ------------------------------ the watch ------------------------------ */

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut phones: HashMap<String, PhoneAlarms> = HashMap::new();
        let mut streams: HashMap<String, StreamWatch> = HashMap::new();
        let mut phones_at: Option<Instant> = None;
        let mut storage_at: Option<Instant> = None;
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let limits = crate::notify::settings().health;
            let devices: Vec<Device> = state
                .list_local_devices()
                .await
                .into_iter()
                .filter(|d| d.status == DeviceStatus::Online && crate::virtual_display::parse_display_key(&d.serial).is_none())
                .collect();
            let now = Instant::now();
            // A phone that went away starts afresh, but keeps when it was last reported.
            for (id, alarms) in &mut phones {
                if !devices.iter().any(|d| d.id == *id) {
                    for alarm in [&mut alarms.hot, &mut alarms.low, &mut alarms.storage] {
                        *alarm = Alarm { raised_at: alarm.raised_at, ..Alarm::default() };
                    }
                }
            }
            if phones_at.is_none_or(|at| now.saturating_duration_since(at) >= PHONE_EVERY) {
                phones_at = Some(now);
                let power = charging().lock().unwrap_or_else(|e| e.into_inner()).clone();
                for device in &devices {
                    let discharging = power.get(&device.serial).copied().unwrap_or(false);
                    for event in phones.entry(device.id.clone()).or_default().battery(&limits, device, discharging, now) {
                        record(event);
                    }
                }
            }
            if storage_at.is_none_or(|at| now.saturating_duration_since(at) >= STORAGE_EVERY) {
                storage_at = Some(now);
                for (device, total, free) in read_storage(&state, &devices).await {
                    if let Some(event) = phones.entry(device.id.clone()).or_default().storage(&limits, &device, total, free, Instant::now()) {
                        record(event);
                    }
                }
            }
            let hub = state.video_hub();
            let watched = hub.watched_serials().await;
            streams.retain(|serial, _| watched.contains(serial));
            for serial in watched {
                let Some(device) = devices.iter().find(|d| d.serial == serial) else { continue };
                let live = state.inner.sessions.get_session(&serial).await.is_some_and(|s| s.stream == adboard_protocol::StreamState::Streaming && s.backend == "scrcpy");
                if !live {
                    streams.remove(&serial);
                    continue;
                }
                let stats = hub.source_stats(&serial).await;
                let seen = StreamSeen { input_at: stats.input_at, frame_at: stats.frame_at, frames: stats.frames };
                for event in streams.entry(serial).or_default().step(&limits, device, &seen, Instant::now()) {
                    record(event);
                }
            }
        }
    });
}

/// `(phone, total, free)` of `/data`, for the phones that answer.
async fn read_storage(state: &AppState, devices: &[Device]) -> Vec<(Device, u64, u64)> {
    let Some(adb) = state.inner.adb_path.clone() else { return Vec::new() };
    let phones: Vec<Device> = devices.iter().filter(|d| !crate::device_manager::is_iphone(d)).cloned().collect();
    crate::device_manager::fan_out(phones, crate::device_manager::DEFAULT_LIMIT, |device| {
        let adb = adb.clone();
        async move {
            let args = ["-s", &device.serial, "shell", "df", "-k", "/data"].map(String::from);
            let used = crate::device_ops::adb_text(&adb, &args).await.ok().and_then(|out| crate::device_info::parse_df(&out));
            used.map(|(total, used)| (device, total, total.saturating_sub(used)))
        }
    })
    .await
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(battery: u8, temperature: f32) -> Device {
        let mut device = crate::mock::mock_fleet_of("pc", "pc", 1).remove(0);
        device.name = "S24".into();
        device.battery = Some(battery);
        device.temperature_c = Some(temperature);
        device
    }

    fn kinds(events: &[Event]) -> Vec<&str> {
        events.iter().map(|e| e.kind.as_str()).collect()
    }

    #[test]
    fn heat_is_reported_once_and_its_end_once() {
        let limits = Thresholds::default();
        let mut phone = PhoneAlarms::default();
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        assert!(phone.battery(&limits, &device(80, 43.0), false, at(0)).is_empty(), "one reading is not enough");
        let raised = phone.battery(&limits, &device(80, 43.2), false, at(15));
        assert_eq!(kinds(&raised), ["health.battery_hot"]);
        assert_eq!((raised[0].severity, raised[0].summary.as_str()), (Severity::Warning, "S24 is hot: 43.2 °C"));
        // Wavering around the limit says nothing.
        for (i, temperature) in [41.0, 42.5, 40.0, 43.0, 39.5].into_iter().enumerate() {
            assert!(phone.battery(&limits, &device(80, temperature), false, at(30 + i as u64 * 15)).is_empty(), "{temperature}");
        }
        let cleared = phone.battery(&limits, &device(80, 38.9), false, at(120));
        assert_eq!(kinds(&cleared), ["health.battery_cooled"]);
        assert_eq!(cleared[0].meta["alerted"], true);
        // Hot again a few minutes later: not a new alarm, and so no new "cooled down" either.
        phone.battery(&limits, &device(80, 44.0), false, at(300));
        assert!(phone.battery(&limits, &device(80, 44.0), false, at(315)).is_empty());
        assert!(phone.battery(&limits, &device(80, 35.0), false, at(330)).is_empty());
        // Half an hour later it counts again, and far over the limit is worse.
        phone.battery(&limits, &device(80, 48.0), false, at(2000));
        assert_eq!(phone.battery(&limits, &device(80, 48.0), false, at(2015))[0].severity, Severity::Error);
    }

    #[test]
    fn a_low_battery_matters_only_while_it_is_running_down() {
        let limits = Thresholds::default();
        let mut phone = PhoneAlarms::default();
        let t = Instant::now();
        for _ in 0..3 {
            assert!(phone.battery(&limits, &device(9, 30.0), false, t).is_empty(), "charging");
        }
        phone.battery(&limits, &device(15, 30.0), true, t);
        assert_eq!(kinds(&phone.battery(&limits, &device(14, 30.0), true, t)), ["health.battery_low"]);
        assert!(phone.battery(&limits, &device(17, 30.0), true, t).is_empty());
        let plugged = phone.battery(&limits, &device(17, 30.0), false, t);
        assert_eq!(plugged[0].summary, "S24 is charging again (17 %)");
        let off = Thresholds { battery_low_pct: 0, battery_hot_c: 0, ..limits };
        for _ in 0..3 {
            assert!(phone.battery(&off, &device(2, 60.0), true, t).is_empty(), "0 turns a check off");
        }
    }

    #[test]
    fn storage_is_low_by_share_or_by_size() {
        let limits = Thresholds::default();
        let t = Instant::now();
        let check = |total: u64, free: f64| {
            PhoneAlarms::default().storage(&limits, &device(50, 30.0), total * GB, (free * GB as f64) as u64, t).map(|e| e.summary)
        };
        assert_eq!(check(128, 12.0).as_deref(), Some("S24 is nearly full: 12.0 GB free (9 %)"));
        assert_eq!(check(16, 1.9).as_deref(), Some("S24 is nearly full: 1.9 GB free (12 %)"));
        assert_eq!(check(128, 40.0), None);
        assert_eq!(check(0, 0.0), None);
        let mut phone = PhoneAlarms::default();
        assert!(phone.storage(&limits, &device(50, 30.0), 128 * GB, 12 * GB, t).is_some());
        assert!(phone.storage(&limits, &device(50, 30.0), 128 * GB, 14 * GB, t).is_none(), "11 % is not clearly better");
        assert_eq!(phone.storage(&limits, &device(50, 30.0), 128 * GB, 30 * GB, t).unwrap().kind, "health.storage_ok");
    }

    #[test]
    fn a_stream_stalls_when_a_touch_gets_no_picture() {
        let limits = Thresholds::default();
        let phone = device(50, 30.0);
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut watch = StreamWatch::default();
        let seen = |input: Option<u64>, frame: Option<u64>| StreamSeen { input_at: input.map(|n| t + s(n)), frame_at: frame.map(|n| t + s(n)), frames: 100 };
        assert!(watch.step(&limits, &phone, &seen(None, Some(1)), t + s(600)).is_empty(), "a still screen is not a stall");
        assert!(watch.step(&limits, &phone, &seen(Some(700), Some(1)), t + s(715)).is_empty());
        assert_eq!(kinds(&watch.step(&limits, &phone, &seen(Some(700), Some(1)), t + s(721))), ["health.stream_stalled"]);
        assert!(watch.step(&limits, &phone, &seen(Some(700), Some(1)), t + s(726)).is_empty());
        assert_eq!(kinds(&watch.step(&limits, &phone, &seen(Some(700), Some(728)), t + s(731))), ["health.stream_ok"]);
    }

    #[test]
    fn a_frame_rate_drops_only_after_it_was_fluent_and_while_it_is_used() {
        let limits = Thresholds::default();
        let phone = device(50, 30.0);
        let t = Instant::now();
        // Frames per second in 5 s steps, touched or not; returns the events.
        let run = |plan: &[(u64, bool)]| {
            let mut watch = StreamWatch::default();
            let (mut frames, mut out, mut input) = (0, Vec::new(), None);
            for (i, (fps, touched)) in plan.iter().enumerate() {
                let now = t + Duration::from_secs(i as u64 * 5);
                frames += fps * 5;
                if *touched {
                    input = Some(now);
                }
                out.extend(watch.step(&limits, &phone, &StreamSeen { input_at: input, frame_at: Some(now), frames }, now));
            }
            out.into_iter().map(|e| e.kind).collect::<Vec<_>>()
        };
        let fluent = vec![(30, true); 6];
        let slow = vec![(1, true); 10];
        assert_eq!(run(&[fluent.clone(), slow.clone(), fluent.clone()].concat()), ["health.fps_low", "health.fps_ok"]);
        assert!(run(&slow).is_empty(), "a quiet app was never fluent");
        assert!(run(&[fluent.clone(), vec![(0, false); 20]].concat()).is_empty(), "nobody touches it: a still screen");
        assert!(run(&[fluent, vec![(1, true); 5]].concat()).is_empty(), "a few seconds do not count");
    }

    #[test]
    fn limits_are_checked_and_old_settings_get_the_defaults() {
        assert!(Thresholds::default().check().is_ok());
        assert!(Thresholds { battery_hot_c: 0, battery_low_pct: 0, storage_low_pct: 0, storage_low_gb: 0, stream_stall_secs: 0, min_fps: 0 }.check().is_ok());
        for bad in [Thresholds { battery_hot_c: 20, ..Default::default() }, Thresholds { stream_stall_secs: 5, ..Default::default() }, Thresholds { battery_low_pct: 90, ..Default::default() }] {
            assert!(bad.check().is_err());
        }
        assert_eq!(serde_json::from_str::<Thresholds>(r#"{"batteryHotC":45}"#).unwrap(), Thresholds { battery_hot_c: 45, ..Default::default() });
    }
}
