//! Finds iPhones on USB and keeps one WebDriverAgent bring-up running per phone.
//!
//! `IosManager` holds the phones that are plugged in. `reconcile` is the pure core (start a runner
//! for a new phone, stop it for a phone that went); `spawn` is the polling loop around it.

use super::pmd3::{self, Pmd3, Problem, RealPmd3, UsbPhone};
use super::runner::{run_phone, PhoneHandle, PhoneState, Step, Timing};
use adboard_protocol::{ConnectionType, Device, DeviceResolution, DeviceStatus, Platform};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

type OnChange = Arc<dyn Fn() + Send + Sync>;

/// How a phone is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// Apple's own protocols from Rust (iOS 27 and later): HEVC screen stream and touch HID, no app on the phone.
    Native,
    /// pymobiledevice3 and WebDriverAgent (older iOS versions).
    Legacy,
}

/// Which backend drives `phone`: `ADBOARD_IOS_BACKEND=native|legacy` forces one; otherwise iOS 27 and later (or a
/// phone whose version is not known yet, so its message comes from the newer backend) is native.
pub fn choose_backend(phone: &UsbPhone) -> Backend {
    match crate::env::var("IOS_BACKEND").ok().as_deref().map(str::trim) {
        Some("native") => Backend::Native,
        Some("legacy") => Backend::Legacy,
        _ => {
            let (major, _) = phone.ios();
            if major == 0 || major >= 27 { Backend::Native } else { Backend::Legacy }
        }
    }
}

/// What restarts a phone's runner: the helper, the timing and the change callback.
type Restarter = (Arc<dyn Pmd3>, Timing, OnChange);

struct Entry {
    backend: Backend,
    phone: UsbPhone,
    handle: Arc<PhoneHandle>,
    cancel: watch::Sender<bool>,
    /// None for a phone that has not trusted this computer (no runner can start yet).
    #[allow(dead_code)]
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        let _ = self.cancel.send(true);
    }
}

#[derive(Default)]
pub struct IosManager {
    phones: Mutex<HashMap<String, Entry>>,
    /// Set by `spawn`: what restarts a phone's runner.
    restarter: Mutex<Option<Restarter>>,
    /// Why nothing is searched for (a tool is missing), for the iPhone card.
    idle_reason: Mutex<Option<String>>,
}

/// The id ADBoard gives an iPhone: short and URL-safe.
pub fn device_id(udid: &str) -> String {
    format!("ios-{}", udid.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>().to_ascii_lowercase())
}

/// "iPhone15,4" -> "iPhone 15". None for a model this list does not know (the raw model is shown instead).
pub fn marketing_name(product_type: &str) -> Option<&'static str> {
    Some(match product_type {
        "iPhone11,2" => "iPhone XS",
        "iPhone11,4" | "iPhone11,6" => "iPhone XS Max",
        "iPhone11,8" => "iPhone XR",
        "iPhone12,1" => "iPhone 11",
        "iPhone12,3" => "iPhone 11 Pro",
        "iPhone12,5" => "iPhone 11 Pro Max",
        "iPhone12,8" => "iPhone SE (2nd generation)",
        "iPhone13,1" => "iPhone 12 mini",
        "iPhone13,2" => "iPhone 12",
        "iPhone13,3" => "iPhone 12 Pro",
        "iPhone13,4" => "iPhone 12 Pro Max",
        "iPhone14,2" => "iPhone 13 Pro",
        "iPhone14,3" => "iPhone 13 Pro Max",
        "iPhone14,4" => "iPhone 13 mini",
        "iPhone14,5" => "iPhone 13",
        "iPhone14,6" => "iPhone SE (3rd generation)",
        "iPhone14,7" => "iPhone 14",
        "iPhone14,8" => "iPhone 14 Plus",
        "iPhone15,2" => "iPhone 14 Pro",
        "iPhone15,3" => "iPhone 14 Pro Max",
        "iPhone15,4" => "iPhone 15",
        "iPhone15,5" => "iPhone 15 Plus",
        "iPhone16,1" => "iPhone 15 Pro",
        "iPhone16,2" => "iPhone 15 Pro Max",
        "iPhone17,1" => "iPhone 16 Pro",
        "iPhone17,2" => "iPhone 16 Pro Max",
        "iPhone17,3" => "iPhone 16",
        "iPhone17,4" => "iPhone 16 Plus",
        "iPhone17,5" => "iPhone 16e",
        _ => return None,
    })
}

fn hue(udid: &str) -> u16 {
    (udid.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 360) as u16
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneInfo {
    pub backend: Backend,
    pub id: String,
    pub serial: String,
    pub name: String,
    pub ios_version: String,
    pub trusted: bool,
    #[serde(flatten)]
    pub state: PhoneState,
}

/// What `reconcile` did.
#[derive(Debug, Default)]
pub struct Reconciled {
    pub changed: bool,
    /// The phones that were unplugged.
    pub gone: Vec<String>,
}

impl IosManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.phones.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn idle_reason(&self) -> Option<String> {
        self.idle_reason.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set_idle(&self, reason: Option<String>) {
        *self.idle_reason.lock().unwrap_or_else(|e| e.into_inner()) = reason;
    }

    /// Match the running runners to the phones found.
    pub fn reconcile(&self, found: Vec<UsbPhone>, pmd3: &Arc<dyn Pmd3>, timing: Timing, on_change: &OnChange) -> Reconciled {
        let gone: Vec<String> = {
            let mut phones = self.lock();
            let gone: Vec<String> = phones.keys().filter(|k| !found.iter().any(|p| &p.udid == *k)).cloned().collect();
            for udid in &gone {
                phones.remove(udid); // Drop cancels the runner, which stops its children.
                super::unregister_serial(udid);
            }
            gone
        };
        let started = self.start_new(found, pmd3, timing, on_change);
        Reconciled { changed: started || !gone.is_empty(), gone }
    }

    /// Start a runner for each phone that has none, or whose details changed. True when one was started.
    fn start_new(&self, found: Vec<UsbPhone>, pmd3: &Arc<dyn Pmd3>, timing: Timing, on_change: &OnChange) -> bool {
        let mut phones = self.lock();
        let mut changed = false;
        for phone in found {
            let known = phones.get(&phone.udid).map(|e| (e.phone.trusted, e.phone.name.clone(), e.phone.version.clone()));
            match known {
                Some((trusted, name, version)) if trusted == phone.trusted && name == phone.name && version == phone.version => continue,
                Some(_) => {
                    phones.remove(&phone.udid);
                }
                None => {}
            }
            super::register_serial(&phone.udid);
            let handle = PhoneHandle::new();
            let (cancel, rx) = watch::channel(false);
            let backend = choose_backend(&phone);
            let task = if backend == Backend::Native {
                Some(tokio::spawn(super::native::runner::run_native_phone(phone.clone(), handle.clone(), rx, timing, on_change.clone())))
            } else if phone.trusted {
                Some(tokio::spawn(run_phone(pmd3.clone(), phone.clone(), handle.clone(), rx, timing, on_change.clone())))
            } else {
                let mut s = handle.state.lock().unwrap_or_else(|e| e.into_inner());
                s.step = Step::Trust;
                s.message = Problem::NotTrusted.message();
                s.blocked = true;
                None
            };
            phones.insert(phone.udid.clone(), Entry { backend, phone, handle, cancel, task });
            changed = true;
        }
        changed
    }

    /// Stop and start one phone's runner again (the Restart button).
    pub fn restart(&self, serial: &str, pmd3: &Arc<dyn Pmd3>, timing: Timing, on_change: &OnChange) -> bool {
        let phone = {
            let mut phones = self.lock();
            let Some(entry) = phones.remove(serial) else { return false };
            entry.phone.clone()
        };
        self.start_new(vec![phone], pmd3, timing, on_change);
        true
    }

    /// Tests: register a phone with a ready-made handle (no runner).
    #[cfg(test)]
    pub(crate) fn add_for_test(&self, phone: UsbPhone, handle: Arc<PhoneHandle>) {
        super::register_serial(&phone.udid);
        let (cancel, _rx) = watch::channel(false);
        self.lock().insert(phone.udid.clone(), Entry { backend: choose_backend(&phone), phone, handle, cancel, task: None });
    }

    pub fn backend_of(&self, serial: &str) -> Option<Backend> {
        self.lock().get(serial).map(|e| e.backend)
    }

    pub fn handle(&self, serial: &str) -> Option<Arc<PhoneHandle>> {
        self.lock().get(serial).map(|e| e.handle.clone())
    }

    pub fn infos(&self) -> Vec<PhoneInfo> {
        let mut out: Vec<PhoneInfo> = self
            .lock()
            .values()
            .map(|e| PhoneInfo {
                backend: e.backend,
                id: device_id(&e.phone.udid),
                serial: e.phone.udid.clone(),
                name: e.phone.name.clone(),
                ios_version: e.phone.version.clone(),
                trusted: e.phone.trusted,
                state: e.handle.snapshot(),
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The phones as ADBoard devices.
    pub fn devices(&self, host_id: &str, host_name: &str) -> Vec<Device> {
        let mut out: Vec<Device> = self
            .lock()
            .values()
            .map(|e| {
                let (w, h) = e.handle.size.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or((1170.0, 2532.0));
                Device {
                    id: device_id(&e.phone.udid),
                    name: e.phone.name.clone(),
                    model: e.phone.product_type.clone(),
                    model_name: marketing_name(&e.phone.product_type).map(str::to_owned),
                    platform: Platform::Ios,
                    android_version: e.phone.version.clone(),
                    serial: e.phone.udid.clone(),
                    connection: ConnectionType::Usb,
                    status: if e.phone.trusted { DeviceStatus::Online } else { DeviceStatus::Unauthorized },
                    battery: None,
                    temperature_c: None,
                    cpu_percent: None,
                    memory_percent: None,
                    resolution: DeviceResolution { width: w as u32, height: h as u32 },
                    fps: None,
                    bitrate_mbps: None,
                    latency_ms: None,
                    host: host_name.into(),
                    host_id: Some(host_id.into()),
                    wallpaper_hue: hue(&e.phone.udid),
                }
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// A PNG of the phone's screen in `<files_root>/Screenshots/<serial>/`; returns the path inside the Files folder.
    pub async fn screenshot(&self, serial: &str, files_root: &std::path::Path) -> Result<String, String> {
        let handle = self.handle(serial).ok_or_else(|| "this iPhone is not connected".to_string())?;
        let rel = format!("Screenshots/{serial}/{}.png", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
        let path = files_root.join(&rel);
        let link = handle.native.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(link) = link {
            let ffmpeg = super::tools::ffmpeg_path(&crate::paths::ios_tools_dir()).ok_or_else(|| "ffmpeg was not found. Settings > iPhone tools > Download ffmpeg".to_string())?;
            super::native::capture::screenshot(&link.feed, &ffmpeg, &path).await?;
            return Ok(rel);
        }
        if self.backend_of(serial) == Some(Backend::Native) {
            return Err(format!("the iPhone is not streaming yet: {}", handle.snapshot().message));
        }
        // WebDriverAgent phones: its own screenshot.
        let png = {
            let mut guard = handle.wda.lock().await;
            let wda = guard.as_mut().ok_or_else(|| "WebDriverAgent is not running on this iPhone yet".to_string())?;
            wda.screenshot().await.map_err(|e| e.to_string())?
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, png).map_err(|e| e.to_string())?;
        Ok(rel)
    }

    /// Start recording the screen to the Files folder (native backend only).
    pub async fn record_start(&self, serial: &str, files_root: &std::path::Path) -> Result<String, String> {
        let link = self.handle(serial).and_then(|h| h.native.lock().unwrap_or_else(|e| e.into_inner()).clone());
        let Some(link) = link else { return Err("screen recording needs the native iPhone backend (iOS 27 and later) and a streaming phone".into()) };
        let ffmpeg = super::tools::ffmpeg_path(&crate::paths::ios_tools_dir()).ok_or_else(|| "ffmpeg was not found. Settings > iPhone tools > Download ffmpeg".to_string())?;
        super::native::capture::record_start(serial, link.feed, &ffmpeg, files_root).await
    }

    pub async fn record_stop(&self, serial: &str) -> Result<String, String> {
        super::native::capture::record_stop(serial).await
    }

    /// Turn the phone a quarter turn (native backend only).
    pub async fn rotate(&self, serial: &str) -> Result<String, String> {
        let link = self.handle(serial).and_then(|h| h.native.lock().unwrap_or_else(|e| e.into_inner()).clone());
        let Some(link) = link else { return Err("rotating needs the native iPhone backend (iOS 27 and later) and a streaming phone".into()) };
        let (tx, rx) = tokio::sync::oneshot::channel();
        link.control.send(super::native::session::Command::Rotate(true, tx))?;
        let turned = tokio::time::timeout(Duration::from_secs(10), rx).await.map_err(|_| "the phone did not answer".to_string())?.map_err(|_| "the iPhone session ended".to_string())??;
        // Remember which way it turned: the gestures (Home, Back, App Switcher) follow the screen.
        if let Some(o) = super::native::controls::Orientation::from_text(&turned) {
            link.control.set_orientation_hint(o);
        }
        Ok(turned)
    }

    /// Press Home through WDA (the card's test button).
    pub async fn home(&self, serial: &str) -> Result<(), String> {
        if self.backend_of(serial) == Some(Backend::Native) {
            return self.nav(serial, adboard_protocol::NavActionType::Home).await;
        }
        let handle = self.handle(serial).ok_or_else(|| "this iPhone is not connected".to_string())?;
        let mut guard = handle.wda.lock().await;
        let wda = guard.as_mut().ok_or_else(|| "WebDriverAgent is not running on this iPhone yet".to_string())?;
        wda.home().await.map_err(|e| e.to_string())
    }
}

/// Start one iPhone's WebDriverAgent again (the Restart button). False before the loop has started.
pub fn restart(state: &crate::device_manager::AppState, serial: &str) -> bool {
    let manager = &state.inner.ios;
    let setup = manager.restarter.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match setup {
        Some((pmd3, timing, on_change)) => manager.restart(serial, &pmd3, timing, &on_change),
        None => false,
    }
}

/// The phone was unplugged: end its picture and finish a recording of it, so no ffmpeg is left waiting for more.
async fn unplugged(state: &crate::device_manager::AppState, serial: &str) {
    if state.inner.sessions.get_session(serial).await.is_some() {
        let session = state.inner.sessions.stop(serial).await;
        state.publish(adboard_protocol::ServerEvent::SessionUpdated { session });
    }
    let serial = serial.to_string();
    tokio::spawn(async move {
        if let Ok(file) = super::native::capture::record_stop(&serial).await {
            tracing::info!(%serial, %file, "the iPhone was unplugged while it was being recorded");
        }
    });
}

/// Phones on USB. A phone that has not trusted this computer is listed too (`trusted: false`).
pub async fn discover(pmd3: &Arc<dyn Pmd3>) -> Result<Vec<UsbPhone>, Problem> {
    let limit = Duration::from_secs(30);
    let out = pmd3.run(["usbmux", "list", "--usb"].map(String::from).into(), limit).await.map_err(Problem::Other)?;
    if out.ok() {
        return Ok(pmd3::parse_usbmux_list(&out.stdout));
    }
    // The details need a Trust. Is a phone there at all?
    let simple = pmd3.run(["usbmux", "list", "--usb", "--simple"].map(String::from).into(), limit).await.map_err(Problem::Other)?;
    let udids = if simple.ok() { pmd3::parse_simple_list(&simple.stdout) } else { Vec::new() };
    if !udids.is_empty() {
        return Ok(udids
            .into_iter()
            .map(|udid| UsbPhone { udid, name: "iPhone".into(), product_type: String::new(), version: String::new(), trusted: false })
            .collect());
    }
    Err(pmd3::problem_from(&out.text(), "Could not list the iPhones on USB"))
}

/// Why iPhones cannot be searched for yet, or None when the tools are in place.
fn missing_tools() -> Option<String> {
    let tools = crate::paths::ios_tools_dir();
    match super::tools::pmd3_state(&tools) {
        super::tools::Pmd3State::Working => {}
        super::tools::Pmd3State::Broken => return Some(Problem::BrokenInstall.message()),
        super::tools::Pmd3State::Missing => return Some("pymobiledevice3 is not downloaded. See Settings > iPhone tools.".into()),
    }
    if !super::tools::usbmux_reachable() {
        return Some(Problem::NoUsbDriver.message());
    }
    None
}

/// Keeps each watched iPhone's picture in step with its WebDriverAgent: start it as soon as WDA is ready (its
/// port changes whenever WDA restarts) and start it again when the phone turns.
#[derive(Default)]
struct Pictures {
    /// Per phone: bring-up count and turn count already acted on.
    seen: HashMap<String, (u32, u64)>,
}

impl Pictures {
    async fn follow(&mut self, state: &crate::device_manager::AppState, manager: &IosManager) {
        let hub = state.inner.sessions.video_hub();
        let infos = manager.infos();
        self.seen.retain(|serial, _| infos.iter().any(|i| &i.serial == serial));
        for info in infos {
            if hub.subscriber_count(&info.serial).await == 0 {
                continue;
            }
            if info.state.step != Step::Ready {
                // Keep the tile's text current: "Mounting..." becomes "Looking for WebDriverAgent" or its fix.
                if let Some(session) = state.inner.sessions.note_ios_progress(&info.serial, &info.state).await {
                    state.publish(adboard_protocol::ServerEvent::SessionUpdated { session });
                }
                self.seen.remove(&info.serial);
                continue;
            }
            let turns = manager.handle(&info.serial).map_or(0, |h| h.turns.load(std::sync::atomic::Ordering::SeqCst));
            let now = (info.state.attempts, turns);
            let before = self.seen.insert(info.serial.clone(), now);
            if before == Some(now) {
                continue;
            }
            // A new bring-up has a new port and a turn changes the picture's shape: start the stream again.
            let session = if before.is_some() { state.inner.sessions.restart(&info.serial).await } else { state.inner.sessions.start(&info.serial).await };
            state.publish(adboard_protocol::ServerEvent::SessionUpdated { session });
        }
    }
}

/// The polling loop. Does nothing in mock mode.
pub fn spawn(state: crate::device_manager::AppState) {
    if crate::env::truthy("FORCE_MOCK") {
        return;
    }
    let manager = state.inner.ios.clone();
    tokio::spawn(async move {
        let pmd3: Arc<dyn Pmd3> = Arc::new(RealPmd3 { tools: crate::paths::ios_tools_dir(), logs: crate::data_dir::logs_dir().join("ios") });
        let notify = Arc::new(tokio::sync::Notify::new());
        let n2 = notify.clone();
        let on_change: OnChange = Arc::new(move || n2.notify_one());
        let timing = Timing::real();
        *manager.restarter.lock().unwrap_or_else(|e| e.into_inner()) = Some((pmd3.clone(), timing, on_change.clone()));
        let mut last_error: Option<String> = None;
        // A failing USB service is retried with a growing delay (3 s up to 30 s), not every 3 s.
        let mut retry = crate::backoff::Backoff::new(Duration::from_secs(3), Duration::from_secs(30));
        let mut wait: Duration;
        let mut pictures = Pictures::default();
        loop {
            // The phones come from Apple's USB service itself (no Python). Which backend drives each one is
            // decided per phone; a phone on the pymobiledevice3 backend reports a missing tool in its own status.
            let done = match super::native::discover::list_usb().await {
                Ok(found) => {
                    last_error = None;
                    retry.reset();
                    wait = Duration::from_secs(3);
                    manager.set_idle(None);
                    manager.reconcile(found, &pmd3, timing, &on_change)
                }
                Err(text) => {
                    let text = if text.contains("usbmuxd") { Problem::NoUsbDriver.message() } else { text };
                    if last_error.as_deref() != Some(text.as_str()) {
                        tracing::warn!(%text, "cannot list iPhones on USB");
                        last_error = Some(text.clone());
                    }
                    manager.set_idle(Some(text));
                    wait = retry.next_delay().max(Duration::from_secs(3));
                    manager.reconcile(Vec::new(), &pmd3, timing, &on_change)
                }
            };
            for serial in &done.gone {
                unplugged(&state, serial).await;
            }
            if done.changed {
                state.publish_fleet().await;
            }
            pictures.follow(&state, &manager).await;
            // A runner state change (Trust fixed, WDA ready) also updates the fleet.
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = notify.notified() => { state.publish_fleet().await; tokio::time::sleep(Duration::from_millis(500)).await; }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::runner::tests::{phone, FakePmd3};
    use super::*;

    fn fast() -> Timing {
        Timing {
            ready_wait: Duration::from_secs(3),
            ready_poll: Duration::from_millis(20),
            monitor: Duration::from_millis(30),
            person_retry: Duration::from_millis(30),
            backoff_base: Duration::from_millis(20),
            backoff_max: Duration::from_millis(60),
            mount_limit: Duration::from_secs(5),
            probe_timeout: Duration::from_millis(300),
        }
    }

    /// A second phone, so tests running in parallel do not share a serial.
    fn other(version: &str) -> UsbPhone {
        UsbPhone { udid: "00008120-BBBB".into(), ..phone(version) }
    }

    fn quiet() -> OnChange {
        Arc::new(|| {})
    }

    #[tokio::test]
    async fn a_new_phone_starts_a_runner_and_an_unplugged_one_stops_it() {
        let fake = FakePmd3::happy();
        let pmd3: Arc<dyn Pmd3> = fake.clone();
        let mgr = IosManager::new();
        assert!(mgr.reconcile(vec![phone("17.5")], &pmd3, fast(), &quiet()).changed);
        assert!(!mgr.reconcile(vec![phone("17.5")], &pmd3, fast(), &quiet()).changed, "the same phone changes nothing");
        let serial = phone("17.5").udid;
        let handle = mgr.handle(&serial).unwrap();
        for _ in 0..200 {
            if handle.snapshot().step == Step::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(handle.snapshot().step, Step::Ready);
        let devices = mgr.devices("h", "H");
        assert_eq!(devices.len(), 1);
        assert_eq!((devices[0].platform, devices[0].status, devices[0].host_id.as_deref()), (Platform::Ios, DeviceStatus::Online, Some("h")));
        assert!(devices[0].id.starts_with("ios-") && devices[0].android_version == "17.5");
        assert!(crate::ios::is_ios_serial(&serial));
        let alive: Vec<_> = fake.spawned.lock().unwrap().iter().map(|(_, _, a)| a.clone()).collect();
        let done = mgr.reconcile(Vec::new(), &pmd3, fast(), &quiet());
        assert_eq!((done.changed, done.gone.as_slice()), (true, [serial.clone()].as_slice()));
        for _ in 0..100 {
            if alive.iter().all(|a| !a.load(std::sync::atomic::Ordering::SeqCst)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(alive.iter().all(|a| !a.load(std::sync::atomic::Ordering::SeqCst)), "unplugging stops the children");
        assert!(mgr.devices("h", "H").is_empty());
        assert!(!crate::ios::is_ios_serial(&serial));
    }

    #[tokio::test]
    async fn restarting_one_iphone_leaves_the_others_running() {
        let fake = FakePmd3::happy();
        let pmd3: Arc<dyn Pmd3> = fake.clone();
        let mgr = IosManager::new();
        let named = |udid: &str| UsbPhone { udid: udid.into(), ..phone("17.5") };
        mgr.reconcile(vec![named("RESTART-A"), named("RESTART-B")], &pmd3, fast(), &quiet());
        let ready = |udid: &'static str| {
            let mgr = mgr.clone();
            async move {
                for _ in 0..200 {
                    if mgr.handle(udid).is_some_and(|h| h.snapshot().step == Step::Ready) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                panic!("{udid} did not come up");
            }
        };
        ready("RESTART-A").await;
        ready("RESTART-B").await;
        let before = mgr.handle("RESTART-B").unwrap();
        assert!(mgr.restart("RESTART-A", &pmd3, fast(), &quiet()));
        ready("RESTART-A").await;
        let after = mgr.handle("RESTART-B").expect("the other phone is still there");
        assert!(Arc::ptr_eq(&before, &after) && after.snapshot().step == Step::Ready, "and was not started again");
        mgr.reconcile(Vec::new(), &pmd3, fast(), &quiet());
    }

    #[tokio::test]
    async fn an_untrusted_phone_is_listed_as_unauthorized_without_starting_anything() {
        let fake = FakePmd3::happy();
        fake.answer("usbmux list", 1, "", "InvalidHostID: pairing required");
        let pmd3: Arc<dyn Pmd3> = fake.clone();
        let mgr = IosManager::new();
        // The scripted fake answers `usbmux list` for both calls, so list a simple answer through discover's own parsing.
        let found = vec![UsbPhone { udid: "U1".into(), name: "iPhone".into(), product_type: String::new(), version: "17.5".into(), trusted: false }];
        mgr.reconcile(found, &pmd3, fast(), &quiet());
        let d = mgr.devices("h", "H");
        assert_eq!(d[0].status, DeviceStatus::Unauthorized);
        let info = &mgr.infos()[0];
        assert_eq!(info.state.step, Step::Trust);
        assert!(info.state.message.contains("Trust"));
        assert!(fake.spawned.lock().unwrap().is_empty());
        // Once trusted, the same phone gets a runner.
        let trusted = UsbPhone { udid: "U1".into(), name: "Test".into(), product_type: "iPhone15,4".into(), version: "17.5".into(), trusted: true };
        assert!(mgr.reconcile(vec![trusted], &pmd3, fast(), &quiet()).changed);
        for _ in 0..200 {
            if mgr.infos()[0].state.step != Step::Trust {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_ne!(mgr.infos()[0].state.step, Step::Trust);
        mgr.reconcile(Vec::new(), &pmd3, fast(), &quiet());
    }

    /// `usbmux list` fails (needs Trust) but `--simple` lists the UDID: discover says "not trusted".
    struct ListFake;
    impl Pmd3 for ListFake {
        fn run(&self, args: Vec<String>, _l: Duration) -> pmd3::BoxFuture<'_, Result<pmd3::Output, String>> {
            let simple = args.contains(&"--simple".to_string());
            Box::pin(async move {
                Ok(if simple {
                    pmd3::Output { code: 0, stdout: r#"["00008120-LOCKED"]"#.into(), stderr: String::new() }
                } else {
                    pmd3::Output { code: 1, stdout: String::new(), stderr: "PairingDialogResponsePending".into() }
                })
            })
        }
        fn spawn(&self, _n: &str, _a: Vec<String>) -> Result<Box<dyn pmd3::Proc>, String> {
            Err("no".into())
        }
    }

    #[tokio::test]
    async fn discover_finds_a_phone_that_needs_trust() {
        let pmd3: Arc<dyn Pmd3> = Arc::new(ListFake);
        let found = discover(&pmd3).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].udid.as_str(), found[0].trusted), ("00008120-LOCKED", false));
    }

    #[tokio::test]
    async fn discover_lists_trusted_phones_from_the_json() {
        let fake = FakePmd3::happy();
        fake.answer("usbmux list", 0, r#"[{"Identifier":"U9","DeviceName":"Pat","ProductType":"iPhone14,2","ProductVersion":"16.7","ConnectionType":"USB"}]"#, "");
        let pmd3: Arc<dyn Pmd3> = fake;
        let found = discover(&pmd3).await.unwrap();
        assert_eq!((found[0].name.as_str(), found[0].ios()), ("Pat", (16, 7)));
        assert!(found[0].trusted);
    }

    #[tokio::test]
    async fn home_needs_a_running_wda() {
        let mgr = IosManager::new();
        assert!(mgr.home("nope").await.unwrap_err().contains("not connected"));
        let fake = FakePmd3::happy();
        let pmd3: Arc<dyn Pmd3> = fake;
        mgr.reconcile(vec![other("17.5")], &pmd3, fast(), &quiet());
        let serial = other("17.5").udid;
        for _ in 0..200 {
            if mgr.handle(&serial).unwrap().snapshot().step == Step::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // The fake WDA answers every request with 200, so Home works.
        assert!(mgr.home(&serial).await.is_ok());
        mgr.reconcile(Vec::new(), &pmd3, fast(), &quiet());
    }

    #[test]
    fn ios_27_and_unknown_versions_use_the_native_backend_older_ones_the_legacy_one() {
        let p = |v: &str| UsbPhone { udid: "U".into(), name: "T".into(), product_type: String::new(), version: v.into(), trusted: true };
        assert_eq!(choose_backend(&p("27.0.1")), Backend::Native);
        assert_eq!(choose_backend(&p("28.1")), Backend::Native);
        assert_eq!(choose_backend(&p("")), Backend::Native, "not known yet: the newer backend explains what is missing");
        assert_eq!(choose_backend(&p("26.4")), Backend::Legacy);
        assert_eq!(choose_backend(&p("17.5")), Backend::Legacy);
    }

    #[tokio::test]
    async fn a_native_phone_that_has_not_trusted_the_computer_shows_trust() {
        let mgr = IosManager::new();
        let pmd3: Arc<dyn Pmd3> = FakePmd3::happy();
        let found = vec![UsbPhone { udid: "NATIVE-U1".into(), name: "iPhone".into(), product_type: "iPhone18,1".into(), version: "27.0.1".into(), trusted: false }];
        mgr.reconcile(found, &pmd3, fast(), &quiet());
        for _ in 0..100 {
            if mgr.infos()[0].state.step == Step::Trust {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let info = &mgr.infos()[0];
        assert_eq!((info.backend, info.state.step, info.state.blocked), (Backend::Native, Step::Trust, true));
        assert_eq!(mgr.devices("h", "H")[0].status, DeviceStatus::Unauthorized);
        mgr.reconcile(Vec::new(), &pmd3, fast(), &quiet());
    }

    /// The phone's screen as a PNG in the Files folder, from the native stream (needs ffmpeg and libx265 here).
    #[tokio::test]
    async fn a_native_phone_can_be_screenshotted_and_says_why_when_it_cannot_rotate_or_record() {
        use super::super::native::{feed::HevcFeed, session::Control};
        let mgr = IosManager::new();
        let handle = PhoneHandle::new();
        handle.state.lock().unwrap().step = Step::Ready;
        mgr.add_for_test(UsbPhone { udid: "NATIVE-SHOT".into(), name: "T".into(), product_type: String::new(), version: "27.0".into(), trusted: true }, handle.clone());
        let root = std::env::temp_dir().join(format!("adboard-ios-shot-{}", uuid::Uuid::new_v4()));
        // Not streaming yet.
        assert!(mgr.screenshot("NATIVE-SHOT", &root).await.unwrap_err().contains("not streaming yet"));
        assert!(mgr.rotate("NATIVE-SHOT").await.unwrap_err().contains("streaming phone"));
        assert!(mgr.record_start("NATIVE-SHOT", &root).await.unwrap_err().contains("streaming phone"));
        assert!(mgr.record_stop("NATIVE-SHOT").await.unwrap_err().contains("not being recorded"));
        if let Some(ff) = crate::video::ffmpeg_binary() {
            let clip = std::process::Command::new(&ff)
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=202x438:rate=30", "-frames:v", "40", "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "keyint=30:repeat-headers=1:log-level=none", "-f", "hevc", "pipe:1"])
                .output();
            if let Ok(clip) = clip.map(|o| o.stdout).map(|c| c) {
                if !clip.is_empty() {
                    let feed = HevcFeed::new();
                    let cut = (clip.len() / 2..clip.len()).find(|&i| clip[i..].starts_with(&[0, 0, 0, 1])).unwrap_or(clip.len());
                    feed.publish(&clip[..cut]);
                    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
                    *handle.native.lock().unwrap() = Some(super::super::runner::NativeLink { control: Control::new(tx), feed });
                    let rel = mgr.screenshot("NATIVE-SHOT", &root).await.expect("screenshot");
                    assert!(rel.starts_with("Screenshots/NATIVE-SHOT/") && rel.ends_with(".png"));
                    assert_eq!(&std::fs::read(root.join(&rel)).unwrap()[..4], b"\x89PNG");
                }
            }
        }
        crate::ios::unregister_serial("NATIVE-SHOT");
    }

    #[test]
    fn known_models_get_their_marketing_name() {
        assert_eq!(marketing_name("iPhone15,4"), Some("iPhone 15"));
        assert_eq!(marketing_name("iPhone99,9"), None);
    }

    #[test]
    fn ids_are_short_and_stable() {
        assert_eq!(device_id("00008120-001A2B3C4D5E6F01"), "ios-00008120001a");
        assert_eq!(hue("a"), hue("a"));
    }
}
