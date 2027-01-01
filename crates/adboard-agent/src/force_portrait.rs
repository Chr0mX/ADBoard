//! Force portrait: the phone itself is kept upright, so its picture, touches, screenshots and macros all agree.
//!
//! - **lock**: `accelerometer_rotation 0` and `user_rotation 0`. An app that asks for landscape can still turn the screen.
//! - **strict**: the same, and Android's "fixed to user rotation", which makes the window manager ignore what apps ask for.
//!
//! Strict by Android version, from AOSP's `WindowManagerShellCommand.java`:
//! - 12 and newer: `wm fixed-to-user-rotation [-d ID] [enabled|disabled|default|...]`; without a value it prints the value.
//! - 10 and 11: `wm set-fix-to-user-rotation [-d ID] enabled|disabled|default`. Nothing there can read it back.
//! - 9 and older: no such command.
//!
//! What a phone had before is kept in `config/portrait-state.json` until Force portrait is turned off, so it can be put back
//! after ADBoard restarted too. The first saved state wins: going from lock to strict does not replace it.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

pub const ANDROID_ONLY: &str = "Force portrait is for Android phones only: an iPhone's orientation lock cannot be changed from here";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Status,
    Off,
    Lock,
    Strict,
}

/// `on` / `off` / `status` (or none), and for `on`: `lock` (or none) / `strict`.
pub fn parse_args(arg: Option<&str>, arg2: Option<&str>) -> Result<Want, String> {
    match arg.map(str::trim).unwrap_or("status") {
        "status" | "" => Ok(Want::Status),
        "off" => Ok(Want::Off),
        "on" => match arg2.map(str::trim).unwrap_or("lock") {
            "lock" | "" => Ok(Want::Lock),
            "strict" => Ok(Want::Strict),
            _ => Err("forcePortrait on takes lock or strict".into()),
        },
        _ => Err("forcePortrait takes on, off or status".into()),
    }
}

/// A request that changes nothing: it is not written to the audit log.
pub fn only_reads(arg: Option<&str>) -> bool {
    matches!(arg.map(str::trim), None | Some("" | "status"))
}

/// Runs one command in a phone's shell.
pub trait PhoneShell: Sync {
    fn run(&self, args: &[&str]) -> impl Future<Output = Result<String, String>> + Send;
}

pub struct AdbShell<'a> {
    pub adb: &'a Path,
    pub serial: &'a str,
}

impl PhoneShell for AdbShell<'_> {
    async fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut all = vec!["-s".to_string(), self.serial.to_string(), "shell".to_string()];
        all.extend(args.iter().map(|a| (*a).to_string()));
        crate::device_ops::adb_text(self.adb, &all).await
    }
}

/* ------------------------------ what a phone had before ------------------------------ */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    accelerometer_rotation: u8,
    user_rotation: u8,
    /// None where the phone cannot say (Android 10 and 11) or has no such setting.
    #[serde(default)]
    fixed_to_user_rotation: Option<String>,
    /// ADBoard turned strict on. Android 10 and 11 cannot be asked.
    #[serde(default)]
    strict: bool,
}

#[derive(Default)]
pub struct Store {
    phones: Mutex<HashMap<String, Saved>>,
    file: OnceLock<PathBuf>,
}

impl Store {
    fn phones(&self) -> MutexGuard<'_, HashMap<String, Saved>> {
        self.phones.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Read `path` and keep writing there. Entries that make no sense are left out: they are sent to a phone.
    pub fn open(&self, path: PathBuf) {
        let loaded: HashMap<String, Saved> = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        let valid = |s: &Saved| s.accelerometer_rotation <= 1 && s.user_rotation <= 3 && s.fixed_to_user_rotation.as_deref().is_none_or(is_fixed_value);
        if self.file.set(path).is_ok() {
            *self.phones() = loaded.into_iter().filter(|(_, s)| valid(s)).collect();
        }
    }

    fn get(&self, serial: &str) -> Option<Saved> {
        self.phones().get(serial).cloned()
    }

    fn change<T>(&self, change: impl FnOnce(&mut HashMap<String, Saved>) -> T) -> T {
        let mut phones = self.phones();
        let result = change(&mut phones);
        if let Some(path) = self.file.get() {
            if let Err(error) = crate::private_file::write_json(path, &*phones) {
                tracing::warn!(%error, "cannot save what the phones had before Force portrait");
            }
        }
        result
    }

    /// Keep `saved` unless this phone already has an entry. True when it was new.
    fn remember(&self, serial: &str, saved: Saved) -> bool {
        self.change(|phones| {
            let new = !phones.contains_key(serial);
            phones.entry(serial.to_string()).or_insert(saved);
            new
        })
    }

    fn set_strict(&self, serial: &str, strict: bool) {
        self.change(|phones| {
            if let Some(saved) = phones.get_mut(serial) {
                saved.strict = strict;
            }
        });
    }

    fn forget(&self, serial: &str) {
        self.change(|phones| phones.remove(serial));
    }
}

/// The real phones' store. Only the running program gives it a file; tests stay in memory.
pub fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(Store::default)
}

/* ------------------------------ reading a phone ------------------------------ */

fn is_fixed_value(text: &str) -> bool {
    matches!(text, "enabled" | "disabled" | "default" | "enabled_if_no_auto_rotation")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fixed {
    Value(String),
    /// Android 10 and 11: it can be set and not read.
    WriteOnly,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    auto_rotate: bool,
    user_rotation: u8,
    fixed: Fixed,
}

impl Reading {
    fn upright(&self) -> bool {
        !self.auto_rotate && self.user_rotation == 0
    }

    fn strict(&self, saved: Option<&Saved>) -> bool {
        match &self.fixed {
            Fixed::Value(value) => value == "enabled",
            Fixed::WriteOnly => saved.is_some_and(|s| s.strict),
            Fixed::Unsupported => false,
        }
    }

    fn words(&self) -> String {
        format!("auto-rotate is {}, rotation is {}", if self.auto_rotate { "on" } else { "off" }, self.user_rotation)
    }
}

/// A `settings get` answer. `null` (never set) counts as 0, as Android's window manager reads it.
fn setting_value(name: &str, raw: &str, max: u8) -> Result<u8, String> {
    match raw.trim() {
        "null" => Ok(0),
        text => text.parse::<u8>().ok().filter(|n| *n <= max).ok_or_else(|| format!("the phone did not report {name} (it said {:?})", first_line(text))),
    }
}

/// The part of a phone's answer worth showing: a refused setting prints a whole Java stack.
fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no answer").chars().take(200).collect()
}

async fn read(phone: &impl PhoneShell) -> Result<Reading, String> {
    let auto = phone.run(&["settings", "get", "system", "accelerometer_rotation"]).await?;
    let user = phone.run(&["settings", "get", "system", "user_rotation"]).await?;
    let fixed = match phone.run(&["wm", "fixed-to-user-rotation", "-d", "0"]).await {
        // Only the exact words count: an older phone prints its help, some with exit code 0.
        Ok(text) if is_fixed_value(text.trim()) => Fixed::Value(text.trim().to_string()),
        _ => match phone.run(&["getprop", "ro.build.version.sdk"]).await?.trim() {
            "29" | "30" => Fixed::WriteOnly,
            _ => Fixed::Unsupported,
        },
    };
    Ok(Reading {
        auto_rotate: setting_value("accelerometer_rotation", &auto, 1)? == 1,
        user_rotation: setting_value("user_rotation", &user, 3)?,
        fixed,
    })
}

/* ------------------------------ changing a phone ------------------------------ */

async fn put(phone: &impl PhoneShell, name: &str, value: u8) -> Result<(), String> {
    phone.run(&["settings", "put", "system", name, &value.to_string()]).await.map(|_| ()).map_err(|why| format!("the phone refused {name}: {}", first_line(&why)))
}

async fn set_fixed(phone: &impl PhoneShell, known: &Fixed, value: &str) -> Result<(), String> {
    let command = match known {
        Fixed::Value(_) => "fixed-to-user-rotation",
        Fixed::WriteOnly => "set-fix-to-user-rotation",
        Fixed::Unsupported => return Err("this Android version has no such setting".into()),
    };
    let said = phone.run(&["wm", command, "-d", "0", value]).await.map_err(|why| first_line(&why))?;
    // It prints nothing when it worked. Some adb versions lose the exit code, so any words are a refusal.
    if said.trim().is_empty() { Ok(()) } else { Err(first_line(&said)) }
}

/// Put back `to`, as far as the phone lets us.
async fn undo(phone: &impl PhoneShell, to: &Reading, strict_before: bool) {
    let fixed = match &to.fixed {
        Fixed::Value(value) => value.as_str(),
        _ if strict_before => "enabled",
        _ => "default",
    };
    if to.fixed != Fixed::Unsupported {
        let _ = set_fixed(phone, &to.fixed, fixed).await;
    }
    let _ = put(phone, "user_rotation", to.user_rotation).await;
    let _ = put(phone, "accelerometer_rotation", u8::from(to.auto_rotate)).await;
}

async fn turn_on(phone: &impl PhoneShell, store: &Store, serial: &str, strict: bool) -> Result<(Reading, String), String> {
    let before = read(phone).await?;
    let fixed_before = match &before.fixed {
        Fixed::Value(value) => Some(value.clone()),
        _ => None,
    };
    let new = store.remember(
        serial,
        Saved { accelerometer_rotation: u8::from(before.auto_rotate), user_rotation: before.user_rotation, fixed_to_user_rotation: fixed_before, strict: false },
    );
    let saved = store.get(serial);
    let strict_before = before.strict(saved.as_ref());

    let changed = async {
        put(phone, "accelerometer_rotation", 0).await?;
        put(phone, "user_rotation", 0).await?;
        let mut note = String::new();
        if strict && !strict_before {
            match set_fixed(phone, &before.fixed, "enabled").await {
                Ok(()) => store.set_strict(serial, true),
                Err(why) => note = format!("Strict is not supported on this phone ({why}). The standard lock is on."),
            }
        } else if !strict && strict_before {
            // Back to what it had, unless that was strict as well.
            let had = saved.as_ref().and_then(|s| s.fixed_to_user_rotation.as_deref()).filter(|v| *v != "enabled").unwrap_or("default");
            match set_fixed(phone, &before.fixed, had).await {
                Ok(()) => store.set_strict(serial, false),
                Err(why) => note = format!("The phone did not turn Strict off: {why}"),
            }
        }
        let after = read(phone).await?;
        if !after.upright() {
            return Err(format!("the phone did not keep the portrait lock: {}", after.words()));
        }
        if strict && note.is_empty() && !after.strict(store.get(serial).as_ref()) {
            store.set_strict(serial, false);
            note = "Strict is not supported on this phone (it took the command and did not keep it). The standard lock is on.".into();
        }
        Ok((after, note))
    }
    .await;

    if changed.is_err() {
        undo(phone, &before, strict_before).await;
        store.set_strict(serial, strict_before);
        // The entry stays when the phone is not as it was, so that Off can still put it back.
        if new && read(phone).await.is_ok_and(|now| now == before) {
            store.forget(serial);
        }
    }
    changed
}

async fn turn_off(phone: &impl PhoneShell, store: &Store, serial: &str) -> Result<(Reading, String), String> {
    let now = read(phone).await?;
    let saved = store.get(serial);
    let strict = now.strict(saved.as_ref());
    let fixed = saved.as_ref().and_then(|s| s.fixed_to_user_rotation.clone()).unwrap_or_else(|| "default".into());
    let differs = match &now.fixed {
        Fixed::Value(value) => *value != fixed,
        Fixed::WriteOnly => strict || saved.is_none(),
        Fixed::Unsupported => false,
    };
    if differs {
        let cleared = set_fixed(phone, &now.fixed, &fixed).await;
        // Only strict keeps a phone stuck; the other values behave alike.
        if let (Err(why), true) = (cleared, strict) {
            return Err(format!("the phone did not turn Strict off: {why}"));
        }
    }
    let user_rotation = saved.as_ref().map_or(now.user_rotation, |s| s.user_rotation);
    let auto_rotate = saved.as_ref().is_none_or(|s| s.accelerometer_rotation == 1);
    if user_rotation != now.user_rotation {
        put(phone, "user_rotation", user_rotation).await?;
    }
    put(phone, "accelerometer_rotation", u8::from(auto_rotate)).await?;

    let after = read(phone).await?;
    // With auto-rotate on, Android may write its own user_rotation again at once.
    if after.auto_rotate != auto_rotate || (!auto_rotate && after.user_rotation != user_rotation) {
        return Err(format!("the phone did not take its earlier rotation back: {}", after.words()));
    }
    if fixed != "enabled" && matches!(&after.fixed, Fixed::Value(value) if value == "enabled") {
        return Err("the phone did not turn Strict off".into());
    }
    store.forget(serial);
    let note = match (&saved, auto_rotate) {
        (None, _) => "ADBoard had no earlier state for this phone, so auto-rotate was turned on.",
        (Some(_), true) => "Auto-rotate is on again, as before.",
        (Some(_), false) => "Auto-rotate stays off: this phone had it off before.",
    };
    Ok((after, note.into()))
}

/// What the phone is doing now. The first line is `on` or `off`, like Stay awake and mute; the rest is `name: value`.
/// A phone whose own rotation lock is on is `off` here: that lock is its owner's, not Force portrait.
fn report(reading: &Reading, saved: Option<&Saved>, note: &str) -> String {
    let strict = reading.strict(saved);
    let on = reading.upright() && (saved.is_some() || strict);
    let mode = match (on, strict) {
        (false, _) => "off",
        (true, true) => "strict",
        (true, false) => "lock",
    };
    let note = if note.is_empty() && saved.is_some() && !on {
        format!("The phone was turned after Force portrait was switched on: {}. Turn it on again, or off to put back what it had.", reading.words())
    } else {
        note.to_string()
    };
    let mut lines = vec![
        if on { "on" } else { "off" }.to_string(),
        format!("mode: {mode}"),
        format!("user_rotation: {}", reading.user_rotation),
        format!("auto_rotate: {}", if reading.auto_rotate { "on" } else { "off" }),
        format!("strict: {}", if reading.fixed == Fixed::Unsupported { "unsupported" } else { "supported" }),
        format!("saved: {}", if saved.is_some() { "yes" } else { "no" }),
    ];
    if !note.is_empty() {
        lines.push(format!("note: {note}"));
    }
    lines.join("\n")
}

pub async fn run(phone: &impl PhoneShell, store: &Store, serial: &str, arg: Option<&str>, arg2: Option<&str>) -> Result<String, String> {
    let (reading, note) = match parse_args(arg, arg2)? {
        Want::Status => (read(phone).await?, String::new()),
        Want::Off => turn_off(phone, store, serial).await?,
        Want::Lock => turn_on(phone, store, serial, false).await?,
        Want::Strict => turn_on(phone, store, serial, true).await?,
    };
    Ok(report(&reading, store.get(serial).as_ref(), &note))
}

/* ------------------------------ the mock fleet ------------------------------ */

pub mod mock {
    use super::*;

    /// A phone that answers these commands the way Android's source says it does. The mock fleet and the tests use it.
    #[derive(Debug, Clone)]
    pub struct MockPhone {
        pub auto_rotate: u8,
        pub user_rotation: u8,
        pub fixed: String,
        pub sdk: u32,
        /// `settings put` is refused, as on a phone that guards its settings.
        pub refuses: bool,
        /// `settings put` says nothing and changes nothing.
        pub ignores: bool,
        /// The phone maker took `fixed-to-user-rotation` out.
        pub no_strict: bool,
        pub ran: Vec<String>,
    }

    impl MockPhone {
        pub fn new(android_version: &str) -> Self {
            let major: u32 = android_version.split('.').next().and_then(|v| v.parse().ok()).unwrap_or(14);
            // 12 has two API levels (31 and 32); every later version has one.
            let sdk = if major >= 13 { major + 20 } else { major + 19 };
            Self { auto_rotate: 1, user_rotation: 0, fixed: "default".into(), sdk, refuses: false, ignores: false, no_strict: false, ran: Vec::new() }
        }

        fn answer(&mut self, args: &[&str]) -> Result<String, String> {
            self.ran.push(args.join(" "));
            let unknown = || Err(format!("Unknown command: {}\nWindow manager (window) commands:\n  help", args.get(1).unwrap_or(&"")));
            match args {
                ["settings", "get", "system", "accelerometer_rotation"] => Ok(self.auto_rotate.to_string()),
                ["settings", "get", "system", "user_rotation"] => Ok(self.user_rotation.to_string()),
                ["settings", "put", "system", ..] if self.refuses => {
                    Err("java.lang.SecurityException: Permission denial: writing to settings requires:android.permission.WRITE_SECURE_SETTINGS\n\tat android.os.Parcel".into())
                }
                ["settings", "put", "system", ..] if self.ignores => Ok(String::new()),
                ["settings", "put", "system", name, value] => {
                    let value = value.parse().map_err(|_| "bad value".to_string())?;
                    match *name {
                        "accelerometer_rotation" => self.auto_rotate = value,
                        "user_rotation" => self.user_rotation = value,
                        _ => return Err("unexpected setting".into()),
                    }
                    Ok(String::new())
                }
                ["getprop", "ro.build.version.sdk"] => Ok(self.sdk.to_string()),
                ["wm", "fixed-to-user-rotation", "-d", "0", ..] if self.sdk < 31 || self.no_strict => unknown(),
                ["wm", "set-fix-to-user-rotation", "-d", "0", _] if !matches!(self.sdk, 29 | 30) || self.no_strict => unknown(),
                ["wm", "fixed-to-user-rotation", "-d", "0"] => Ok(self.fixed.clone()),
                ["wm", "fixed-to-user-rotation" | "set-fix-to-user-rotation", "-d", "0", value] if is_fixed_value(value) => {
                    self.fixed = (*value).to_string();
                    Ok(String::new())
                }
                _ => unknown(),
            }
        }
    }

    impl PhoneShell for Mutex<MockPhone> {
        async fn run(&self, args: &[&str]) -> Result<String, String> {
            self.lock().unwrap_or_else(|e| e.into_inner()).answer(args)
        }
    }

    fn fleet() -> &'static Mutex<HashMap<String, std::sync::Arc<Mutex<MockPhone>>>> {
        static FLEET: OnceLock<Mutex<HashMap<String, std::sync::Arc<Mutex<MockPhone>>>>> = OnceLock::new();
        FLEET.get_or_init(Mutex::default)
    }

    /// The mock phone behind `serial`, made the first time it is asked for.
    pub fn phone(serial: &str, android_version: &str) -> std::sync::Arc<Mutex<MockPhone>> {
        let mut fleet = fleet().lock().unwrap_or_else(|e| e.into_inner());
        fleet.entry(serial.to_string()).or_insert_with(|| std::sync::Arc::new(Mutex::new(MockPhone::new(android_version)))).clone()
    }

    /// Mock phones start afresh with the program, so what they had before is not written to a file.
    pub async fn run(serial: &str, android_version: &str, arg: Option<&str>, arg2: Option<&str>) -> Result<String, String> {
        static STORE: OnceLock<Store> = OnceLock::new();
        super::run(&*phone(serial, android_version), STORE.get_or_init(Store::default), serial, arg, arg2).await
    }
}

#[cfg(test)]
mod tests {
    use super::mock::MockPhone;
    use super::*;

    const S: &str = "SERIAL1";

    struct Bench {
        phone: Mutex<MockPhone>,
        store: Store,
    }

    impl Bench {
        fn new(android: &str, set: impl FnOnce(&mut MockPhone)) -> Self {
            let mut phone = MockPhone::new(android);
            set(&mut phone);
            Self { phone: Mutex::new(phone), store: Store::default() }
        }
        async fn ask(&self, arg: &str, arg2: Option<&str>) -> Result<String, String> {
            run(&self.phone, &self.store, S, Some(arg), arg2).await
        }
        fn has(&self) -> (u8, u8, String) {
            let p = self.phone.lock().unwrap();
            (p.auto_rotate, p.user_rotation, p.fixed.clone())
        }
        fn changes(&self) -> Vec<String> {
            let mut p = self.phone.lock().unwrap();
            let ran = std::mem::take(&mut p.ran);
            ran.into_iter().filter(|c| c.contains(" put ") || c.starts_with("wm set-") || c.split(' ').count() == 5 && c.starts_with("wm ")).collect()
        }
    }

    fn line<'a>(answer: &'a str, name: &str) -> &'a str {
        answer.lines().find_map(|l| l.strip_prefix(name)).unwrap_or("").trim_start_matches(':').trim()
    }

    #[test]
    fn arguments() {
        assert_eq!(parse_args(None, None), Ok(Want::Status));
        assert_eq!(parse_args(Some("status"), Some("junk")), Ok(Want::Status));
        assert_eq!(parse_args(Some("on"), None), Ok(Want::Lock));
        assert_eq!(parse_args(Some("on"), Some("lock")), Ok(Want::Lock));
        assert_eq!(parse_args(Some(" on "), Some("strict")), Ok(Want::Strict));
        assert_eq!(parse_args(Some("off"), None), Ok(Want::Off));
        assert!(parse_args(Some("on"), Some("hard; reboot")).is_err());
        assert!(parse_args(Some("yes"), None).is_err());
        assert!(only_reads(None) && only_reads(Some("status")) && !only_reads(Some("on")) && !only_reads(Some("off")));
    }

    #[tokio::test]
    async fn lock_turns_auto_rotate_off_and_sets_upright() {
        let b = Bench::new("14", |p| p.user_rotation = 1);
        let said = b.ask("on", None).await.unwrap();
        assert_eq!(said.lines().next(), Some("on"));
        assert_eq!((line(&said, "mode"), line(&said, "user_rotation"), line(&said, "auto_rotate"), line(&said, "strict"), line(&said, "note")), ("lock", "0", "off", "supported", ""));
        assert_eq!(b.changes(), ["settings put system accelerometer_rotation 0", "settings put system user_rotation 0"]);
        assert_eq!(b.has(), (0, 0, "default".into()));
    }

    #[tokio::test]
    async fn strict_also_ignores_what_apps_ask_for() {
        let b = Bench::new("14", |_| {});
        let said = b.ask("on", Some("strict")).await.unwrap();
        assert_eq!((line(&said, "mode"), line(&said, "note")), ("strict", ""));
        assert_eq!(b.changes().last().unwrap(), "wm fixed-to-user-rotation -d 0 enabled");
        assert_eq!(b.has(), (0, 0, "enabled".into()));
    }

    #[tokio::test]
    async fn android_10_and_11_use_the_older_command_and_are_remembered() {
        let b = Bench::new("11", |_| {});
        assert_eq!(line(&b.ask("status", None).await.unwrap(), "strict"), "supported");
        assert_eq!(line(&b.ask("on", Some("strict")).await.unwrap(), "mode"), "strict");
        assert_eq!(b.changes().last().unwrap(), "wm set-fix-to-user-rotation -d 0 enabled");
        assert_eq!(line(&b.ask("status", None).await.unwrap(), "mode"), "strict", "the phone cannot be asked, so ADBoard remembers");
        assert_eq!(line(&b.ask("on", Some("lock")).await.unwrap(), "mode"), "lock");
        assert_eq!(b.has().2, "default");
        b.ask("on", Some("strict")).await.unwrap();
        b.ask("off", None).await.unwrap();
        assert_eq!(b.has(), (1, 0, "default".into()));
    }

    #[tokio::test]
    async fn without_strict_the_standard_lock_stays_and_says_so() {
        for b in [Bench::new("9", |_| {}), Bench::new("14", |p| p.no_strict = true), Bench::new("11", |p| p.no_strict = true)] {
            let said = b.ask("on", Some("strict")).await.unwrap();
            assert_eq!((said.lines().next(), line(&said, "mode")), (Some("on"), "lock"), "{said}");
            assert!(line(&said, "note").contains("Strict is not supported"), "{said}");
            assert_eq!(b.has(), (0, 0, "default".into()));
            assert!(b.ask("status", None).await.unwrap().contains("mode: lock"));
            b.ask("off", None).await.unwrap();
            assert_eq!(b.has().0, 1);
        }
    }

    #[tokio::test]
    async fn off_restores_what_the_phone_had_before_adboard() {
        // lock, strict, lock again: the state from before the first one comes back.
        let b = Bench::new("15", |p| (p.auto_rotate, p.user_rotation, p.fixed) = (0, 3, "disabled".into()));
        for mode in ["lock", "strict", "lock", "strict"] {
            assert_eq!(line(&b.ask("on", Some(mode)).await.unwrap(), "mode"), mode);
        }
        let said = b.ask("off", None).await.unwrap();
        assert_eq!(b.has(), (0, 3, "disabled".into()));
        assert_eq!((said.lines().next(), line(&said, "saved")), (Some("off"), "no"));
        // The next time starts from what it has then.
        b.phone.lock().unwrap().auto_rotate = 1;
        b.ask("on", None).await.unwrap();
        b.ask("off", None).await.unwrap();
        assert_eq!(b.has().0, 1);
    }

    #[tokio::test]
    async fn a_phone_with_its_own_lock_is_off_before_and_after() {
        let b = Bench::new("14", |p| p.auto_rotate = 0);
        assert_eq!(b.ask("status", None).await.unwrap().lines().next(), Some("off"));
        assert_eq!(b.ask("on", None).await.unwrap().lines().next(), Some("on"));
        let said = b.ask("off", None).await.unwrap();
        assert_eq!(said.lines().next(), Some("off"));
        assert!(line(&said, "note").contains("had it off before"), "{said}");
        assert_eq!(b.has(), (0, 0, "default".into()));
    }

    #[tokio::test]
    async fn off_without_a_saved_state_frees_the_phone() {
        let b = Bench::new("14", |p| (p.auto_rotate, p.fixed) = (0, "enabled".into()));
        assert_eq!(line(&b.ask("status", None).await.unwrap(), "mode"), "strict");
        let said = b.ask("off", None).await.unwrap();
        assert_eq!(b.has(), (1, 0, "default".into()));
        assert!(line(&said, "note").contains("no earlier state"), "{said}");
    }

    #[tokio::test]
    async fn a_refusal_is_an_error_and_leaves_nothing_behind() {
        for strict in [None, Some("strict")] {
            let b = Bench::new("14", |p| (p.refuses, p.user_rotation) = (true, 1));
            let why = b.ask("on", strict).await.unwrap_err();
            assert!(why.contains("refused accelerometer_rotation") && why.contains("Permission denial") && !why.contains("android.os.Parcel"), "{why}");
            assert_eq!(b.has(), (1, 1, "default".into()));
            assert_eq!(b.store.get(S), None);
        }
        let quiet = Bench::new("14", |p| p.ignores = true);
        let why = quiet.ask("on", Some("strict")).await.unwrap_err();
        assert!(why.contains("did not keep the portrait lock: auto-rotate is on"), "{why}");
        assert_eq!(quiet.has(), (1, 0, "default".into()), "strict is taken back too");
        assert_eq!(quiet.store.get(S), None);
    }

    #[tokio::test]
    async fn a_refused_off_keeps_the_saved_state_for_another_try() {
        let b = Bench::new("14", |_| {});
        b.ask("on", Some("strict")).await.unwrap();
        b.phone.lock().unwrap().refuses = true;
        assert!(b.ask("off", None).await.is_err());
        assert!(b.store.get(S).is_some());
        b.phone.lock().unwrap().refuses = false;
        b.ask("off", None).await.unwrap();
        assert_eq!((b.has(), b.store.get(S)), ((1, 0, "default".into()), None));
    }

    #[tokio::test]
    async fn rotate_while_locked_is_reported_and_keeps_the_saved_state() {
        let b = Bench::new("14", |_| {});
        b.ask("on", None).await.unwrap();
        b.phone.lock().unwrap().user_rotation = 1;
        let said = b.ask("status", None).await.unwrap();
        assert_eq!((said.lines().next(), line(&said, "saved")), (Some("off"), "yes"));
        assert!(line(&said, "note").contains("turned after"), "{said}");
        b.ask("on", None).await.unwrap();
        b.ask("off", None).await.unwrap();
        assert_eq!(b.has().0, 1);
    }

    #[tokio::test]
    async fn the_saved_state_survives_a_restart_and_is_private() {
        let dir = std::env::temp_dir().join(format!("adboard-portrait-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("portrait-state.json");
        let b = Bench::new("14", |p| p.user_rotation = 1);
        b.store.open(path.clone());
        b.ask("on", Some("strict")).await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let again = Store::default();
        again.open(path.clone());
        run(&b.phone, &again, S, Some("off"), None).await.unwrap();
        assert_eq!(b.has(), (1, 1, "default".into()));
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "{}");
        // A file somebody edited by hand is never sent to a phone.
        std::fs::write(&path, r#"{"A":{"accelerometerRotation":0,"userRotation":9},"B":{"accelerometerRotation":1,"userRotation":0,"fixedToUserRotation":"x; reboot"}}"#).unwrap();
        let odd = Store::default();
        odd.open(path);
        assert!(odd.phones().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn odd_answers_are_not_taken_for_a_rotation() {
        assert_eq!(setting_value("x", "null\n", 1), Ok(0));
        assert_eq!(setting_value("x", "1", 1), Ok(1));
        assert!(setting_value("x", "7", 3).is_err());
        assert!(setting_value("x", "", 3).is_err());
        assert!(setting_value("x", "error: closed", 3).is_err());
    }
}
