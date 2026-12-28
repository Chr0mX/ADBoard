//! Bring WebDriverAgent up on one iPhone, keep it up, and say where it is stuck.
//!
//! The sequence (see docs/ios.md): Developer Mode, Developer Disk Image, find the installed
//! WebDriverAgent runner, launch it, forward its port over USB, wait until it answers. Problems that
//! only the person can fix (Trust, Developer Mode, installing WDA) are retried every few seconds so the
//! phone recovers by itself the moment they fix it. Other failures back off.

use super::pmd3::{self, Pmd3, Problem, Proc, UsbPhone, MJPEG_PORT, WDA_PORT};
use super::wda::Wda;
use crate::backoff::Backoff;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Searching,
    /// The phone has not trusted this computer.
    Trust,
    DeveloperMode,
    Mounting,
    /// Looking for the WebDriverAgent app on the phone.
    FindingWda,
    Launching,
    Waiting,
    Ready,
    /// Anything else; the message says what.
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneState {
    pub step: Step,
    pub message: String,
    pub wda_port: Option<u16>,
    pub mjpeg_port: Option<u16>,
    /// True when this step is stuck and needs attention (the message says what to do).
    pub blocked: bool,
    /// How many times the bring-up has started.
    pub attempts: u32,
}

impl PhoneState {
    pub fn new() -> Self {
        Self { step: Step::Searching, message: "Looking for the iPhone".into(), wda_port: None, mjpeg_port: None, blocked: false, attempts: 0 }
    }
}

/// Shared between the runner task, the manager and the API.
pub struct PhoneHandle {
    pub state: Mutex<PhoneState>,
    pub wda: tokio::sync::Mutex<Option<Wda>>,
    /// Screen size in points once WDA answered.
    pub size: Mutex<Option<(f64, f64)>>,
    /// Counts each time the phone turns between portrait and landscape (the picture must start again).
    pub turns: std::sync::atomic::AtomicU64,
    /// Where the finger went down (normalised) and when, until it lifts (see `ios::input`).
    pub finger: Mutex<Option<super::input::Finger>>,
    /// The native backend's session while it streams (None for WebDriverAgent phones).
    pub native: Mutex<Option<NativeLink>>,
}

/// A running native session: where input goes and where the picture comes from.
#[derive(Clone)]
pub struct NativeLink {
    pub control: super::native::session::Control,
    pub feed: Arc<crate::hevc::feed::HevcFeed>,
}

impl PhoneHandle {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { state: Mutex::new(PhoneState::new()), wda: tokio::sync::Mutex::new(None), size: Mutex::new(None), turns: std::sync::atomic::AtomicU64::new(0), finger: Mutex::new(None), native: Mutex::new(None) })
    }

    pub fn snapshot(&self) -> PhoneState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[derive(Clone, Copy)]
pub struct Timing {
    /// Longest wait for WDA to answer after launching it.
    pub ready_wait: Duration,
    pub ready_poll: Duration,
    /// How often a running WDA is checked.
    pub monitor: Duration,
    /// Retry period for things only the person can fix.
    pub person_retry: Duration,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    pub mount_limit: Duration,
    /// Time allowed for one readiness request to WebDriverAgent.
    pub probe_timeout: Duration,
}

impl Timing {
    pub fn real() -> Self {
        Self {
            ready_wait: Duration::from_secs(90),
            ready_poll: Duration::from_secs(1),
            monitor: Duration::from_secs(2),
            person_retry: Duration::from_secs(5),
            backoff_base: Duration::from_secs(2),
            backoff_max: Duration::from_secs(30),
            mount_limit: Duration::from_secs(300),
            probe_timeout: Duration::from_secs(5),
        }
    }
}

type OnChange = Arc<dyn Fn() + Send + Sync>;

struct Up {
    procs: Vec<Box<dyn Proc>>,
}

impl Up {
    fn all_alive(&mut self) -> bool {
        self.procs.iter_mut().all(|p| p.alive())
    }
    fn stop(&mut self) {
        for p in &mut self.procs {
            p.stop();
        }
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Ctx {
    pmd3: Arc<dyn Pmd3>,
    phone: UsbPhone,
    handle: Arc<PhoneHandle>,
    timing: Timing,
    on_change: OnChange,
}

impl Ctx {
    fn set(&self, step: Step, message: impl Into<String>) {
        {
            let mut s = self.handle.state.lock().unwrap_or_else(|e| e.into_inner());
            s.step = step;
            s.message = message.into();
            s.blocked = false;
            if step != Step::Ready {
                s.wda_port = None;
                s.mjpeg_port = None;
            }
        }
        (self.on_change)();
    }

    /// Change the text of the current step without announcing it to every page (progress lines change every second;
    /// the manager's loop picks the text up).
    fn set_message(&self, message: String) {
        self.handle.state.lock().unwrap_or_else(|e| e.into_inner()).message = message;
    }

    fn fail(&self, problem: &Problem) {
        let step = match problem {
            Problem::NotTrusted => Step::Trust,
            Problem::DevModeOff => Step::DeveloperMode,
            Problem::NoImage | Problem::MountSlow => Step::Mounting,
            Problem::NoWda => Step::FindingWda,
            _ => Step::Failed,
        };
        self.set(step, problem.message());
        self.handle.state.lock().unwrap_or_else(|e| e.into_inner()).blocked = true;
        (self.on_change)();
    }

    async fn run(&self, args: &[&str], limit: Duration) -> Result<pmd3::Output, Problem> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        self.pmd3.run(args, limit).await.map_err(Problem::Other)
    }
}

/// Sleep, or return true as soon as the phone is cancelled (unplugged / stopped).
async fn nap(d: Duration, cancel: &mut watch::Receiver<bool>) -> bool {
    if *cancel.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(d) => *cancel.borrow(),
        _ = cancel.changed() => true,
    }
}

async fn bring_up(cx: &Ctx, cancel: &mut watch::Receiver<bool>) -> Result<Up, Problem> {
    let udid = cx.phone.udid.as_str();
    let ios = cx.phone.ios();
    let short = Duration::from_secs(60);

    if ios.0 >= 16 {
        cx.set(Step::DeveloperMode, "Checking Developer Mode");
        let out = cx.run(&["amfi", "developer-mode-status", "--udid", udid], short).await?;
        if !out.ok() {
            return Err(pmd3::problem_from(&out.text(), "Could not read the Developer Mode status"));
        }
        if !pmd3::parse_dev_mode(&out.stdout) {
            return Err(Problem::DevModeOff);
        }
    }
    if ios.0 == 17 && ios.1 < 4 {
        return Err(Problem::NeedsTunnel);
    }

    const MOUNTING: &str = "Mounting the Developer Disk Image (downloaded the first time, can take a minute)";
    cx.set(Step::Mounting, MOUNTING);
    let tag = udid.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect::<String>();
    let mut mount = cx
        .pmd3
        .spawn(&format!("ios-{tag}-mount"), ["mounter", "auto-mount", "--udid", udid].map(String::from).into())
        .map_err(Problem::Other)?;
    let started = Instant::now();
    loop {
        if let Some(code) = mount.exit_code() {
            if code == 0 {
                break;
            }
            return Err(pmd3::explain(&mount.tail()).unwrap_or_else(|| pmd3::problem_from(&mount.tail(), "Mounting the Developer Disk Image failed")));
        }
        if started.elapsed() >= cx.timing.mount_limit {
            mount.stop();
            return Err(Problem::MountSlow);
        }
        let progress = pmd3::clean_line(&mount.tail());
        cx.set_message(if progress.is_empty() { MOUNTING.to_string() } else { format!("{MOUNTING}: {progress}") });
        if nap(cx.timing.ready_poll, cancel).await {
            mount.stop();
            return Err(Problem::Other("stopped".into()));
        }
    }

    cx.set(Step::FindingWda, "Looking for WebDriverAgent on the iPhone");
    let out = cx.run(&["apps", "list", "--type", "User", "--udid", udid], short).await?;
    if !out.ok() {
        return Err(pmd3::problem_from(&out.text(), "Could not list the apps on the iPhone"));
    }
    let bundle = pmd3::find_wda_bundle(&out.stdout).ok_or(Problem::NoWda)?;

    cx.set(Step::Launching, "Starting WebDriverAgent on the iPhone");
    let (Some(wda_port), Some(mjpeg_port)) = (pmd3::free_port(), pmd3::free_port()) else {
        return Err(Problem::Other("No free local port for the USB forward".into()));
    };
    let mut up = Up { procs: Vec::new() };
    let spawn = |up: &mut Up, name: &str, args: Vec<String>| -> Result<(), Problem> {
        up.procs.push(cx.pmd3.spawn(&format!("ios-{tag}-{name}"), args).map_err(Problem::Other)?);
        Ok(())
    };
    spawn(&mut up, "wda", pmd3::xcuitest_args(&bundle, udid, ios))?;
    spawn(&mut up, "forward-wda", pmd3::forward_args(wda_port, WDA_PORT, udid))?;
    spawn(&mut up, "forward-mjpeg", pmd3::forward_args(mjpeg_port, MJPEG_PORT, udid))?;

    cx.set(Step::Waiting, "Waiting for WebDriverAgent to answer");
    let deadline = Instant::now() + cx.timing.ready_wait;
    let mut last_error: Option<super::wda::WdaError> = None;
    loop {
        // A first request through a fresh USB forward can be slow.
        let wda = Wda::new("127.0.0.1", wda_port).with_timeout(cx.timing.probe_timeout);
        let probe = wda.status().await;
        if let Err(e) = &probe {
            if last_error.as_ref().map(|l| &l.message) != Some(&e.message) {
                tracing::info!(udid, error = %e.message, "WebDriverAgent does not answer yet");
            }
            last_error = Some(e.clone());
        }
        if probe.is_ok() {
            let mut client = Wda::new("127.0.0.1", wda_port);
            // A session lets us set the MJPEG options and read the screen size; neither is fatal.
            if client.new_session().await.is_ok() {
                let _ = client.set_settings(super::video::MjpegSettings::from_env().wda_settings()).await;
                if let Ok(size) = client.window_size(true).await {
                    *cx.handle.size.lock().unwrap_or_else(|e| e.into_inner()) = Some(size);
                }
            }
            *cx.handle.wda.lock().await = Some(client);
            let mut s = cx.handle.state.lock().unwrap_or_else(|e| e.into_inner());
            s.wda_port = Some(wda_port);
            s.mjpeg_port = Some(mjpeg_port);
            return Ok(up);
        }
        if !up.procs[0].alive() {
            let tail = up.procs[0].tail();
            return Err(pmd3::problem_from(&tail, "WebDriverAgent stopped right after it started"));
        }
        if !up.procs[1].alive() {
            return Err(Problem::Other("The USB forward stopped. Reconnect the cable".into()));
        }
        if Instant::now() >= deadline {
            let tail = up.procs[0].tail();
            return Err(pmd3::explain(&tail).unwrap_or_else(|| {
                let why = last_error.as_ref().map(super::wda::why_not_answering).unwrap_or_default();
                let last = pmd3::clean_line(&tail);
                Problem::Other(format!("WebDriverAgent did not answer within {} s. {why} {}", cx.timing.ready_wait.as_secs(), if last.is_empty() { String::new() } else { format!("(runner: {last})") }).trim().to_string())
            }));
        }
        if nap(cx.timing.ready_poll, cancel).await {
            return Err(Problem::Other("stopped".into()));
        }
    }
}

/// Read the screen size; when the phone turned, remember the new size and count the turn.
async fn watch_turn(handle: &PhoneHandle, on_change: &OnChange) {
    let size = {
        let mut guard = handle.wda.lock().await;
        let Some(wda) = guard.as_mut() else { return };
        match tokio::time::timeout(Duration::from_secs(2), wda.window_size(true)).await {
            Ok(Ok(size)) => size,
            _ => return,
        }
    };
    let before = handle.size.lock().unwrap_or_else(|e| e.into_inner()).replace(size);
    if super::video::turned(before, size) {
        handle.turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        on_change();
    }
}

/// Keep WDA up on `phone` until `cancel` is set. `on_change` is called when the state changes.
pub async fn run_phone(pmd3: Arc<dyn Pmd3>, phone: UsbPhone, handle: Arc<PhoneHandle>, mut cancel: watch::Receiver<bool>, timing: Timing, on_change: OnChange) {
    let cx = Ctx { pmd3, phone, handle: handle.clone(), timing, on_change };
    let mut backoff = Backoff::new(timing.backoff_base, timing.backoff_max);
    loop {
        if *cancel.borrow() {
            break;
        }
        handle.state.lock().unwrap_or_else(|e| e.into_inner()).attempts += 1;
        match bring_up(&cx, &mut cancel).await {
            Ok(mut up) => {
                backoff.reset();
                cx.set(Step::Ready, "WebDriverAgent is running");
                {
                    // Ports were stored by bring_up before Ready; set() cleared nothing for Ready.
                    let mut s = handle.state.lock().unwrap_or_else(|e| e.into_inner());
                    s.step = Step::Ready;
                }
                (cx.on_change)();
                let port = handle.snapshot().wda_port.unwrap_or(0);
                let mut cancelled = false;
                loop {
                    if nap(timing.monitor, &mut cancel).await {
                        cancelled = true;
                        break;
                    }
                    let answering = Wda::new("127.0.0.1", port).with_timeout(Duration::from_secs(3)).status().await.is_ok();
                    if !answering || !up.all_alive() {
                        break;
                    }
                    watch_turn(&handle, &cx.on_change).await;
                }
                up.stop();
                *handle.wda.lock().await = None;
                if cancelled {
                    break;
                }
                cx.set(Step::Searching, "WebDriverAgent stopped. Starting it again");
                if nap(backoff.next_delay(), &mut cancel).await {
                    break;
                }
            }
            Err(problem) => {
                if *cancel.borrow() {
                    break;
                }
                cx.fail(&problem);
                let wait = if problem.needs_person() { timing.person_retry } else { backoff.next_delay() };
                if nap(wait, &mut cancel).await {
                    break;
                }
            }
        }
    }
    *handle.wda.lock().await = None;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub struct FakeProc {
        alive: Arc<AtomicBool>,
        log: String,
        code: Option<i32>,
    }
    impl Proc for FakeProc {
        fn alive(&mut self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }
        fn exit_code(&mut self) -> Option<i32> {
            if self.alive.load(Ordering::SeqCst) { None } else { self.code }
        }
        fn stop(&mut self) {
            self.alive.store(false, Ordering::SeqCst);
        }
        fn tail(&self) -> String {
            self.log.clone()
        }
    }

    /// Scripted pymobiledevice3: answers `run` by the first two args, and starts a tiny WDA
    /// listener when a forward to 8100 is spawned.
    #[derive(Default)]
    pub struct FakePmd3 {
        pub answers: Mutex<HashMap<String, pmd3::Output>>,
        pub spawned: Mutex<Vec<(String, Vec<String>, Arc<AtomicBool>)>>,
        pub runner_log: Mutex<String>,
        pub runner_dies_at_once: AtomicBool,
        /// How the mount process behaves: exits with `mount_code` after printing `mount_log`, or never ends.
        pub mount_code: Mutex<i32>,
        pub mount_log: Mutex<String>,
        pub mount_hangs: AtomicBool,
        pub serve_wda: AtomicBool,
    }

    impl FakePmd3 {
        pub fn happy() -> Arc<Self> {
            let f = Arc::new(Self::default());
            f.serve_wda.store(true, Ordering::SeqCst);
            f.answer("amfi developer-mode-status", 0, "true\n", "");
            f.answer("apps list", 0, r#"{"com.facebook.WebDriverAgentRunner.xctrunner":{}}"#, "");
            f
        }
        pub fn answer(&self, key: &str, code: i32, stdout: &str, stderr: &str) {
            self.answers.lock().unwrap().insert(key.into(), pmd3::Output { code, stdout: stdout.into(), stderr: stderr.into() });
        }
        pub fn runner_spawns(&self) -> usize {
            self.spawned.lock().unwrap().iter().filter(|(n, _, _)| is_runner(n)).count()
        }
    }

    impl Pmd3 for FakePmd3 {
        fn run(&self, args: Vec<String>, _limit: Duration) -> pmd3::BoxFuture<'_, Result<pmd3::Output, String>> {
            let key = format!("{} {}", args.first().cloned().unwrap_or_default(), args.get(1).cloned().unwrap_or_default());
            let out = self.answers.lock().unwrap().get(&key).cloned();
            Box::pin(async move { out.ok_or_else(|| format!("no fake answer for {key}")) })
        }
        fn spawn(&self, name: &str, args: Vec<String>) -> Result<Box<dyn Proc>, String> {
            if name.ends_with("-mount") {
                let hangs = self.mount_hangs.load(Ordering::SeqCst);
                let alive = Arc::new(AtomicBool::new(hangs));
                let log = self.mount_log.lock().unwrap().clone();
                let code = Some(*self.mount_code.lock().unwrap());
                self.spawned.lock().unwrap().push((name.to_string(), args, alive.clone()));
                return Ok(Box::new(FakeProc { alive, log, code }));
            }
            let alive = Arc::new(AtomicBool::new(!(is_runner(name) && self.runner_dies_at_once.load(Ordering::SeqCst))));
            if name.ends_with("-forward-wda") && self.serve_wda.load(Ordering::SeqCst) {
                let port: u16 = args[2].parse().unwrap();
                let alive2 = alive.clone();
                tokio::spawn(async move {
                    let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await else { return };
                    while alive2.load(Ordering::SeqCst) {
                        let Ok(Ok((mut s, _))) = tokio::time::timeout(Duration::from_millis(50), listener.accept()).await else { continue };
                        let mut buf = [0u8; 1024];
                        let _ = s.read(&mut buf).await;
                        let body = r#"{"value":{"ready":true}}"#;
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                    }
                });
            }
            let log = if is_runner(name) { self.runner_log.lock().unwrap().clone() } else { String::new() };
            self.spawned.lock().unwrap().push((name.to_string(), args, alive.clone()));
            Ok(Box::new(FakeProc { alive, log, code: Some(0) }))
        }
    }

    pub fn is_runner(name: &str) -> bool {
        name.ends_with("-wda") && !name.contains("forward")
    }

    pub fn phone(version: &str) -> UsbPhone {
        UsbPhone { udid: "00008120-AAAA".into(), name: "Test iPhone".into(), product_type: "iPhone15,4".into(), version: version.into(), trusted: true }
    }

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

    struct Running {
        handle: Arc<PhoneHandle>,
        cancel: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    }

    fn start(fake: Arc<FakePmd3>, version: &str) -> Running {
        let handle = PhoneHandle::new();
        let (cancel, rx) = watch::channel(false);
        let task = tokio::spawn(run_phone(fake, phone(version), handle.clone(), rx, fast(), Arc::new(|| {})));
        Running { handle, cancel, task }
    }

    async fn until(handle: &PhoneHandle, what: &str, ok: impl Fn(&PhoneState) -> bool) -> PhoneState {
        for _ in 0..200 {
            let s = handle.snapshot();
            if ok(&s) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never reached: {what}; now {:?}", handle.snapshot());
    }

    impl Running {
        async fn stop(self) {
            self.cancel.send(true).unwrap();
            tokio::time::timeout(Duration::from_secs(3), self.task).await.expect("the runner stops").unwrap();
        }
    }

    #[tokio::test]
    async fn brings_wda_up_forwards_both_ports_and_stops_everything_on_cancel() {
        let fake = FakePmd3::happy();
        let r = start(fake.clone(), "17.5");
        let s = until(&r.handle, "ready", |s| s.step == Step::Ready).await;
        assert!(s.wda_port.is_some() && s.mjpeg_port.is_some() && s.wda_port != s.mjpeg_port);
        {
            let spawned = fake.spawned.lock().unwrap();
            assert_eq!(spawned.iter().filter(|(n, _, _)| !n.ends_with("-mount")).count(), 3);
            assert!(spawned.iter().any(|(n, a, _)| n.ends_with("-mount") && a[0] == "mounter"), "the mount ran as its own process");
            let runner = &spawned.iter().find(|(n, _, _)| is_runner(n)).unwrap().1;
            assert!(runner.contains(&"com.facebook.WebDriverAgentRunner.xctrunner".to_string()) && runner.contains(&"--userspace".to_string()));
            let fwd: Vec<&Vec<String>> = spawned.iter().filter(|(n, _, _)| n.contains("forward")).map(|(_, a, _)| a).collect();
            assert!(fwd.iter().any(|a| a[3] == "8100") && fwd.iter().any(|a| a[3] == "9100"));
        }
        assert!(r.handle.wda.lock().await.is_some(), "a WDA client is available once ready");
        let procs: Vec<Arc<AtomicBool>> = fake.spawned.lock().unwrap().iter().map(|(_, _, a)| a.clone()).collect();
        r.stop().await;
        assert!(procs.iter().all(|a| !a.load(Ordering::SeqCst)), "every child is stopped when the phone goes");
    }

    #[tokio::test]
    async fn a_failed_mount_explains_itself_and_a_hung_one_gives_up_with_advice() {
        let fake = FakePmd3::happy();
        *fake.mount_code.lock().unwrap() = 1;
        *fake.mount_log.lock().unwrap() = "ERROR Failed to mount DeveloperDiskImage: no network".into();
        let r = start(fake.clone(), "17.5");
        let s = until(&r.handle, "mount failed", |s| s.step == Step::Mounting && s.blocked).await;
        assert!(s.message.contains("Developer Disk Image") && s.message.contains("internet"), "{}", s.message);
        assert!(!fake.spawned.lock().unwrap().iter().any(|(n, _, _)| is_runner(n)), "no runner without the image");
        r.stop().await;

        let slow = FakePmd3::happy();
        slow.mount_hangs.store(true, Ordering::SeqCst);
        let handle = PhoneHandle::new();
        let (cancel, rx) = watch::channel(false);
        let timing = Timing { mount_limit: Duration::from_millis(150), ..fast() };
        let task = tokio::spawn(run_phone(slow.clone(), phone("17.5"), handle.clone(), rx, timing, Arc::new(|| {})));
        let s = until(&handle, "gave up", |s| s.blocked && s.message.contains("taking too long")).await;
        assert_eq!(s.step, Step::Mounting);
        cancel.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(3), task).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_mount_shows_what_the_tool_prints_and_is_not_an_error() {
        let fake = FakePmd3::happy();
        fake.mount_hangs.store(true, Ordering::SeqCst);
        *fake.mount_log.lock().unwrap() = "2026-11-29 06:57:27 vm __main__[1060] INFO Downloading image 45%".into();
        let r = start(fake.clone(), "17.5");
        let s = until(&r.handle, "progress", |s| s.message.contains("Downloading image 45%")).await;
        assert_eq!(s.step, Step::Mounting);
        assert!(!s.blocked, "a mount in progress is not a problem");
        r.stop().await;
    }

    #[tokio::test]
    async fn a_phone_that_has_not_trusted_the_computer_says_so_and_starts_nothing() {
        let fake = FakePmd3::happy();
        fake.answer("amfi developer-mode-status", 1, "", "lockdownd error: PairingDialogResponsePending");
        let r = start(fake.clone(), "17.5");
        let s = until(&r.handle, "trust", |s| s.step == Step::Trust).await;
        assert!(s.message.contains("Trust") && s.blocked, "{}", s.message);
        assert!(fake.spawned.lock().unwrap().is_empty());
        r.stop().await;
    }

    #[tokio::test]
    async fn developer_mode_off_is_reported_and_clears_once_it_is_on() {
        let fake = FakePmd3::happy();
        fake.answer("amfi developer-mode-status", 0, "false\n", "");
        let r = start(fake.clone(), "17.5");
        until(&r.handle, "developer mode", |s| s.step == Step::DeveloperMode).await;
        fake.answer("amfi developer-mode-status", 0, "true\n", "");
        until(&r.handle, "ready after the fix", |s| s.step == Step::Ready).await;
        r.stop().await;
    }

    #[tokio::test]
    async fn a_missing_wda_app_points_to_the_download_and_recovers_when_installed() {
        let fake = FakePmd3::happy();
        fake.answer("apps list", 0, r#"{"com.apple.Maps":{}}"#, "");
        let r = start(fake.clone(), "16.7");
        let s = until(&r.handle, "no wda", |s| s.step == Step::FindingWda).await;
        assert!(s.message.contains("Sideloadly") && s.message.contains("iPhone tools"), "{}", s.message);
        assert!(!fake.spawned.lock().unwrap().iter().any(|(n, _, _)| is_runner(n)));
        fake.answer("apps list", 0, r#"{"x.WebDriverAgentRunner.xctrunner":{}}"#, "");
        until(&r.handle, "ready", |s| s.step == Step::Ready).await;
        let spawned = fake.spawned.lock().unwrap();
        let runner = &spawned.iter().find(|(n, _, _)| is_runner(n)).unwrap().1;
        assert!(!runner.contains(&"--userspace".to_string()), "iOS 16 needs no userspace tunnel");
        drop(spawned);
        r.stop().await;
    }

    #[tokio::test]
    async fn an_untrusted_developer_shows_the_fix_from_the_runner_log() {
        let fake = FakePmd3::happy();
        fake.runner_dies_at_once.store(true, Ordering::SeqCst);
        *fake.runner_log.lock().unwrap() = "Error: The application's profile has not been explicitly trusted by the user".into();
        let r = start(fake.clone(), "17.5");
        let s = until(&r.handle, "untrusted", |s| s.message.contains("VPN & Device Management")).await;
        assert_eq!(s.step, Step::Failed);
        r.stop().await;
    }

    #[tokio::test]
    async fn ios_17_0_to_17_3_is_refused_with_an_update_hint() {
        let fake = FakePmd3::happy();
        let r = start(fake.clone(), "17.2");
        let s = until(&r.handle, "needs tunnel", |s| s.message.contains("17.4")).await;
        assert_eq!(s.step, Step::Failed);
        assert!(fake.spawned.lock().unwrap().is_empty());
        r.stop().await;
    }

    #[tokio::test]
    async fn a_runner_that_dies_while_ready_is_started_again() {
        let fake = FakePmd3::happy();
        let r = start(fake.clone(), "17.5");
        until(&r.handle, "ready", |s| s.step == Step::Ready).await;
        // How many starts it took to get here is not the point: on a busy computer the first one can fail (its local
        // port can be taken by a test running beside this one). The runner in use is the one started last.
        let before = fake.runner_spawns();
        let current = fake.spawned.lock().unwrap().iter().rev().find(|(n, _, _)| is_runner(n)).unwrap().2.clone();
        current.store(false, Ordering::SeqCst);
        for _ in 0..200 {
            if fake.runner_spawns() > before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(fake.runner_spawns() > before, "the runner was started again");
        until(&r.handle, "ready again", |s| s.step == Step::Ready && s.attempts as usize > before).await;
        r.stop().await;
    }
}
