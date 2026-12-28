//! The engine against a drawn phone: every text is a coloured block, and the
//! fake recognizer finds the blocks in whatever pixels it is given. So the real
//! cropping, mapping back and pixel math are what is tested.

use super::engine::{self, Finished, Io, Repeat, RunSpec};
use super::ports::*;
use super::schema::*;
use super::{coords, nodes, validate};
use crate::macro_runner::RunControl;
use crate::ocr::{Area, EngineLine, PixelRect, RgbImage, TextEngine};
use adboard_protocol::{FlowEvent, FlowReason};
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// The texts a screen can show; a block's green channel is its index + 1.
const WORDS: &[&str] = &["Sign in", "Welcome", "Continue", "Allow", "Home", "Close", "Retry", "Done"];

/// A block at 0–1 of the screen.
type Block = (&'static str, f64, f64, f64, f64);

fn block(text: &'static str, y: f64) -> Block {
    (text, 0.25, y, 0.5, 0.05)
}

fn draw(blocks: &[Block], width: u32, height: u32) -> RgbImage {
    let mut pixels = vec![10u8; (width * height * 3) as usize];
    for &(text, x, y, w, h) in blocks {
        let id = WORDS.iter().position(|t| *t == text).expect("a known word") as u8 + 1;
        let (x0, x1) = ((x * f64::from(width)).round() as u32, ((x + w) * f64::from(width)).round() as u32);
        let (y0, y1) = ((y * f64::from(height)).round() as u32, ((y + h) * f64::from(height)).round() as u32);
        for row in y0..y1.min(height) {
            for column in x0..x1.min(width) {
                let at = ((row * width + column) * 3) as usize;
                pixels[at..at + 3].copy_from_slice(&[200, id, 50]);
            }
        }
    }
    RgbImage { width, height, pixels }
}

#[derive(Default)]
struct Blocks {
    reads: AtomicUsize,
}

impl TextEngine for Blocks {
    fn name(&self) -> &str {
        "blocks"
    }
    fn recognize(&self, image: &RgbImage) -> Result<Vec<EngineLine>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut found: std::collections::BTreeMap<u8, PixelRect> = Default::default();
        for (i, p) in image.pixels.chunks_exact(3).enumerate() {
            if p[0] != 200 || p[2] != 50 {
                continue;
            }
            let (x, y) = ((i as u32 % image.width) as i32, (i as u32 / image.width) as i32);
            let r = found.entry(p[1]).or_insert(PixelRect { left: x, top: y, right: x + 1, bottom: y + 1 });
            *r = PixelRect { left: r.left.min(x), top: r.top.min(y), right: r.right.max(x + 1), bottom: r.bottom.max(y + 1) };
        }
        let mut lines: Vec<EngineLine> = found.into_iter().map(|(id, rect)| EngineLine { text: WORDS[id as usize - 1].into(), rect, chars: Vec::new(), confidence: None }).collect();
        lines.sort_by_key(|l| (l.rect.top, l.rect.left));
        Ok(lines)
    }
}

type Script = Box<dyn Fn(Duration, &[DeviceAction]) -> Vec<Block> + Send + Sync>;

/// A phone whose screen is a function of the time and what was done to it.
struct Phone {
    size: (u32, u32),
    started: Instant,
    script: Script,
    actions: Mutex<Vec<(DeviceAction, (u32, u32))>>,
    /// How old every screenshot claims to be.
    age: Duration,
    connected: bool,
    grabs: AtomicUsize,
    fail_actions: bool,
}

impl Phone {
    fn new(size: (u32, u32), script: impl Fn(Duration, &[DeviceAction]) -> Vec<Block> + Send + Sync + 'static) -> Self {
        Self { size, started: Instant::now(), script: Box::new(script), actions: Mutex::new(Vec::new()), age: Duration::ZERO, connected: true, grabs: AtomicUsize::new(0), fail_actions: false }
    }
    fn still(blocks: Vec<Block>) -> Self {
        Self::new((108, 240), move |_, _| blocks.clone())
    }
    fn done(&self) -> Vec<DeviceAction> {
        self.actions.lock().unwrap().iter().map(|(a, _)| a.clone()).collect()
    }
}

impl FrameProvider for Phone {
    fn connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.connected })
    }
    fn grab(&self) -> BoxFuture<'_, Result<Frame, FrameError>> {
        Box::pin(async move {
            self.grabs.fetch_add(1, Ordering::SeqCst);
            let actions = self.done();
            let blocks = (self.script)(self.started.elapsed(), &actions);
            let (width, height) = self.size;
            let captured_at = Instant::now().checked_sub(self.age).expect("clock");
            Ok(Frame { pixels: Some(Arc::new(draw(&blocks, width, height))), width, height, captured_at })
        })
    }
}

impl ActionSink for Phone {
    fn perform<'a>(&'a self, action: DeviceAction, screen: (u32, u32), _control: &'a Arc<RunControl>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.fail_actions {
                return Err("the phone said no".into());
            }
            self.actions.lock().unwrap().push((action, screen));
            Ok(())
        })
    }
}

#[derive(Default)]
struct Trace(Mutex<Vec<FlowEvent>>);

impl EventEmitter for Trace {
    fn emit(&self, event: FlowEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl Trace {
    fn of(&self, state: &str) -> Vec<FlowEvent> {
        self.0.lock().unwrap().iter().filter(|e| e.state == state).cloned().collect()
    }
}

fn spec_of(text: &str) -> MatchSpec {
    MatchSpec::new(&[text], MatchMode::Exact)
}

fn act(id: &str, text: &str) -> Step {
    let mut step = Step::blank(id, StepKind::Act);
    step.matching = Some(spec_of(text));
    step.action = Some(Action::TapMatch { offset: Point::default() });
    step.timeout_ms = 2_000;
    step
}

fn check(id: &str, text: &str, expect: Expect) -> Step {
    let mut step = Step::blank(id, StepKind::Assert);
    step.matching = Some(spec_of(text));
    step.expect = Some(expect);
    step.timeout_ms = 2_000;
    step
}

fn key(id: &str, name: &str) -> Step {
    let mut step = Step::blank(id, StepKind::Action);
    step.action = Some(Action::Key { key: name.into() });
    step
}

/// An OCR gate of its own: waiting on another test's would let this one's
/// paused clock run on.
fn reader(engine: Arc<dyn TextEngine>) -> Arc<LocalOcr> {
    Arc::new(LocalOcr { engine, gate: Box::leak(Box::new(tokio::sync::Semaphore::new(1))) })
}

fn flow(steps: Vec<Step>) -> Flow {
    let flow = Flow { schema: SCHEMA, revision: 3, limits: Limits { max_steps: Some(100), max_runtime_ms: Some(60_000), max_frame_age_ms: 5_000 }, steps };
    let issues = validate::validate(&flow);
    assert!(!validate::has_errors(&issues), "{issues:?}");
    flow
}

fn run_spec(flow: Flow) -> RunSpec {
    RunSpec { flow, run_id: "run-1".into(), device_id: "s24".into(), macro_id: "tab-1".into(), macro_name: "Farm".into(), repeat: Repeat::Cycles(1), from_step: None, only_step: None }
}

struct Rig {
    phone: Arc<Phone>,
    reader: Arc<Blocks>,
    trace: Arc<Trace>,
    control: Arc<RunControl>,
}

impl Rig {
    fn new(phone: Phone) -> Self {
        Self { phone: Arc::new(phone), reader: Arc::default(), trace: Arc::default(), control: Arc::default() }
    }
    fn live(&self) -> Io {
        Io::live(self.phone.clone(), reader(self.reader.clone()), self.phone.clone(), self.trace.clone())
    }
    fn dry(&self) -> Io {
        Io::dry_run(self.phone.clone(), reader(self.reader.clone()), self.trace.clone())
    }
    async fn play(&self, flow: Flow) -> Finished {
        engine::run(run_spec(flow), self.live(), self.control.clone()).await
    }
    fn reads(&self) -> usize {
        self.reader.reads.load(Ordering::SeqCst)
    }
}

/// The login app: "Sign in" until something is tapped, then "Welcome".
fn login_app(size: (u32, u32)) -> Phone {
    Phone::new(size, |_, actions| {
        if actions.iter().any(|a| matches!(a, DeviceAction::Press { .. })) {
            vec![block("Welcome", 0.2)]
        } else {
            vec![block("Sign in", 0.6)]
        }
    })
}

fn login_flow() -> Flow {
    flow(vec![act("tap", "Sign in"), check("in", "Welcome", Expect::Present), check("gone", "Sign in", Expect::Absent)])
}

#[tokio::test(start_paused = true)]
async fn a_multi_step_flow_with_assertions_completes() {
    let rig = Rig::new(login_app((108, 240)));
    let done = rig.play(login_flow()).await;
    assert_eq!((done.reason, done.executed), (FlowReason::Completed, 3), "{}", done.message);
    let taps = rig.phone.done();
    assert_eq!(taps.len(), 1);
    let DeviceAction::Press { point, duration_ms } = &taps[0] else { panic!("{taps:?}") };
    // The block's center: x 0.25–0.75, y 0.6–0.65.
    assert!((point.x - 0.5).abs() < 0.01 && (point.y - 0.625).abs() < 0.01, "{point:?}");
    assert_eq!(*duration_ms, 50);
    let action = &rig.trace.of("action")[0];
    assert_eq!((action.matched.as_deref(), action.similarity, action.confidence, action.action.as_deref()), (Some("Sign in"), Some(1.0), None, Some("tap")));
    assert_eq!((action.run_id.as_str(), action.device_id.as_str(), action.macro_id.as_str(), action.revision, action.dry_run), ("run-1", "s24", "tab-1", 3, false));
    assert!(action.area.is_some() && action.target.is_some() && action.frame_age_ms.is_some());
    assert_eq!(rig.trace.of("finished")[0].reason, Some(FlowReason::Completed));
}

#[tokio::test(start_paused = true)]
async fn a_slow_screen_is_retried_with_backoff() {
    // Attempts: 0–1 s, then after 0.5 s 1.5–2.5 s, then after 1 s 3.5–4.5 s.
    for (appears, expected) in [(2_200, vec![1]), (3_000, vec![1, 2])] {
        let rig = Rig::new(Phone::new((108, 240), move |elapsed, _| if elapsed < Duration::from_millis(appears) { Vec::new() } else { vec![block("Continue", 0.5)] }));
        let mut step = act("go", "Continue");
        step.timeout_ms = 1_000;
        step.retries = 3;
        step.backoff_ms = 500;
        let done = rig.play(flow(vec![step])).await;
        assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
        assert_eq!(rig.phone.done().len(), 1);
        let retries: Vec<u32> = rig.trace.of("retrying").iter().map(|e| e.retry).collect();
        assert_eq!(retries, expected, "appears at {appears} ms");
    }
}

#[tokio::test(start_paused = true)]
async fn missing_text_takes_the_timeout_branch() {
    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut first = act("look", "Sign in");
    first.on_timeout = Transition::step("back");
    first.on_success = Transition::fail();
    let done = rig.play(flow(vec![first, key("back", "BACK")])).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    assert_eq!(rig.phone.done(), [DeviceAction::Key { name: "BACK".into(), code: 4 }]);

    // Without a branch the timeout ends the run, saying what was missing.
    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let done = rig.play(flow(vec![act("look", "Sign in")])).await;
    assert_eq!(done.reason, FlowReason::OcrTimeout);
    assert!(done.message.contains("“Sign in” not found after 2 s"), "{}", done.message);
    assert!(rig.phone.done().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_unexpected_popup_is_dealt_with_on_its_own_branch() {
    // A popup covers the app until it is dismissed.
    let rig = Rig::new(Phone::new((108, 240), |_, actions| if actions.is_empty() { vec![block("Allow", 0.4), block("Home", 0.8)] } else { vec![block("Home", 0.8)] }));
    let mut which = Step::blank("which", StepKind::Branch);
    which.rules = vec![
        BranchRule { label: String::new(), roi: None, find: FindBy::Ocr, matching: Some(spec_of("Allow")), template: None, node: None, then: Transition::step("dismiss") },
        BranchRule { label: String::new(), roi: Some(Roi { x: 0.0, y: 0.5, width: 1.0, height: 0.5 }), find: FindBy::Ocr, matching: Some(spec_of("Home")), template: None, node: None, then: Transition::step("open") },
    ];
    let mut dismiss = act("dismiss", "Allow");
    dismiss.on_success = Transition::step("which");
    let mut open = act("open", "Home");
    open.on_success = Transition::end();
    let done = rig.play(flow(vec![which, dismiss, open])).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    let ys: Vec<f64> = rig.phone.done().iter().map(|a| match a {
        DeviceAction::Press { point, .. } => point.y,
        other => panic!("{other:?}"),
    }).collect();
    assert!((ys[0] - 0.425).abs() < 0.01 && (ys[1] - 0.825).abs() < 0.01, "{ys:?}");
    assert_eq!(rig.trace.of("matched")[0].detail.as_deref(), Some("rule 1"));
}

#[tokio::test(start_paused = true)]
async fn a_frozen_feed_halts_before_any_action() {
    for steps in [vec![act("tap", "Sign in")], vec![key("back", "BACK")]] {
        let mut phone = login_app((108, 240));
        phone.age = Duration::from_secs(30);
        let rig = Rig::new(phone);
        let done = rig.play(flow(steps)).await;
        assert_eq!(done.reason, FlowReason::StaleFrame, "{}", done.message);
        assert!(rig.phone.done().is_empty());
        assert_eq!(rig.reads(), 0, "an old picture is not even read");
    }
}

#[tokio::test(start_paused = true)]
async fn a_disconnected_phone_halts_cleanly() {
    let mut phone = login_app((108, 240));
    phone.connected = false;
    let rig = Rig::new(phone);
    let done = rig.play(login_flow()).await;
    assert_eq!((done.reason, done.message.as_str()), (FlowReason::Offline, "Phone disconnected"));
    assert!(rig.phone.done().is_empty());
    assert_eq!(rig.phone.grabs.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn stop_cancels_a_long_wait_at_once() {
    let rig = Arc::new(Rig::new(Phone::still(Vec::new())));
    let mut step = act("wait", "Done");
    step.timeout_ms = 50_000;
    step.poll_ms = 10_000;
    let running = tokio::spawn({
        let rig = rig.clone();
        async move { rig.play(flow(vec![step])).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let asked = Instant::now();
    rig.control.stop();
    let done = running.await.unwrap();
    assert_eq!(done.reason, FlowReason::Cancelled);
    assert!(asked.elapsed() < Duration::from_millis(100), "{:?}", asked.elapsed());
    assert!(rig.phone.done().is_empty());
}

#[tokio::test(start_paused = true)]
async fn step_and_runtime_caps_stop_a_loop() {
    let looping = || {
        let mut a = check("a", "Home", Expect::Present);
        a.on_success = Transition::step("b");
        let mut b = check("b", "Home", Expect::Present);
        b.on_success = Transition::step("a");
        vec![a, b]
    };
    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut capped = flow(looping());
    capped.limits.max_steps = Some(10);
    let done = rig.play(capped).await;
    assert_eq!((done.reason, done.executed), (FlowReason::MaxSteps, 10));

    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut timed = flow(looping());
    timed.limits.max_steps = Some(10_000);
    timed.limits.max_runtime_ms = Some(3_000);
    let started = Instant::now();
    let done = rig.play(timed).await;
    assert_eq!(done.reason, FlowReason::MaxRuntime, "{}", done.message);
    assert!(started.elapsed() <= Duration::from_millis(3_100), "{:?}", started.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_dry_run_traces_every_step_and_touches_nothing() {
    let rig = Rig::new(login_app((108, 240)));
    // The dry run is given no sink, so the screen never changes: check what is
    // there now, then what would be typed and pressed.
    let mut typed = Step::blank("type", StepKind::Action);
    typed.action = Some(Action::Text { value: "hello".into() });
    let mut swipe = Step::blank("swipe", StepKind::Action);
    swipe.action = Some(Action::Swipe { from: Point { x: 0.5, y: 0.8 }, to: Point { x: 0.5, y: 0.2 }, duration_ms: 300 });
    let done = engine::run(run_spec(flow(vec![act("tap", "Sign in"), typed, swipe, key("enter", "ENTER")])), rig.dry(), rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    assert!(rig.phone.done().is_empty(), "nothing reached the phone");
    let actions = rig.trace.of("action");
    assert_eq!(actions.iter().map(|e| e.action.clone().unwrap()).collect::<Vec<_>>(), ["tap", "text", "swipe", "key"]);
    assert!(actions.iter().all(|e| e.dry_run));
    assert!(actions[0].area.is_some() && actions[0].target.is_some());
    assert!(actions[2].target.is_some() && actions[2].target_to.is_some());
    assert_eq!(rig.trace.of("matched").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_same_flow_works_on_another_resolution() {
    let mut pixels = Vec::new();
    for size in [(108, 240), (72, 160), (108, 192)] {
        let rig = Rig::new(login_app(size));
        let done = rig.play(login_flow()).await;
        assert_eq!(done.reason, FlowReason::Completed, "{size:?}: {}", done.message);
        let (action, screen) = rig.phone.actions.lock().unwrap()[0].clone();
        assert_eq!(screen, size);
        let DeviceAction::Press { point, .. } = action else { panic!() };
        assert!((point.x - 0.5).abs() < 0.01 && (point.y - 0.625).abs() < 0.01, "{size:?}: {point:?}");
        pixels.push(coords::to_pixels(point, screen.0, screen.1));
    }
    assert!(pixels[0] != pixels[1] && pixels[1] != pixels[2], "{pixels:?}");
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_area_is_not_read_again() {
    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut step = act("wait", "Done");
    step.timeout_ms = 3_000;
    step.poll_ms = 500;
    let done = rig.play(flow(vec![step])).await;
    assert_eq!(done.reason, FlowReason::OcrTimeout);
    assert!(rig.phone.grabs.load(Ordering::SeqCst) >= 6, "it kept looking");
    assert_eq!(rig.reads(), 2, "one read, and one forced for the final verdict");

    // A change outside the area is not a change; inside it is.
    let rig = Rig::new(Phone::new((108, 240), |elapsed, _| {
        let mut screen = vec![block("Home", 0.1)];
        if elapsed >= Duration::from_millis(900) {
            screen.push(block("Retry", 0.2));
        }
        if elapsed >= Duration::from_millis(1_900) {
            screen.push(block("Done", 0.7));
        }
        screen
    }));
    let mut step = act("wait", "Done");
    step.roi = Some(Roi { x: 0.0, y: 0.5, width: 1.0, height: 0.5 });
    step.timeout_ms = 4_000;
    step.poll_ms = 500;
    let done = rig.play(flow(vec![step])).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    assert_eq!(rig.reads(), 2, "the empty area once, then again when “Done” appeared in it");
}

#[tokio::test(start_paused = true)]
async fn a_screen_that_moves_under_a_slow_read_is_matched_again() {
    // Reading takes longer than a frame may age, and the button has moved by then.
    struct Slow(Arc<Blocks>, Duration);
    impl OcrEngine for Slow {
        fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<crate::ocr::TextLine>, OcrError>> {
            Box::pin(async move {
                let first = self.0.reads.load(Ordering::SeqCst) == 0;
                let lines = reader(self.0.clone()).read(frame, roi).await;
                if first {
                    tokio::time::sleep(self.1).await;
                }
                lines
            })
        }
    }
    let rig = Rig::new(Phone::new((108, 240), |elapsed, _| vec![block("Sign in", if elapsed < Duration::from_secs(1) { 0.6 } else { 0.2 })]));
    let mut quick = flow(vec![act("tap", "Sign in")]);
    quick.limits.max_frame_age_ms = 1_000;
    let io = Io::live(rig.phone.clone(), Arc::new(Slow(rig.reader.clone(), Duration::from_secs(2))), rig.phone.clone(), rig.trace.clone());
    let done = engine::run(run_spec(quick), io, rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    let DeviceAction::Press { point, .. } = rig.phone.done()[0].clone() else { panic!() };
    assert!((point.y - 0.225).abs() < 0.01, "tapped where it is now, not where it was: {point:?}");
}

#[tokio::test(start_paused = true)]
async fn a_refused_action_follows_on_error() {
    let mut phone = login_app((108, 240));
    phone.fail_actions = true;
    let rig = Rig::new(phone);
    let done = rig.play(login_flow()).await;
    assert_eq!(done.reason, FlowReason::ActionError);
    assert!(done.message.contains("the phone said no"), "{}", done.message);
}

#[tokio::test(start_paused = true)]
async fn a_screen_that_cannot_be_captured_is_an_error_not_a_missing_text() {
    struct Broken;
    impl FrameProvider for Broken {
        fn connected(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { true })
        }
        fn grab(&self) -> BoxFuture<'_, Result<Frame, FrameError>> {
            Box::pin(async { Err(FrameError::Failed("screencap failed".into())) })
        }
    }
    // A check that looks once: "not shown" must not be concluded from no picture.
    let rig = Rig::new(Phone::still(Vec::new()));
    let mut step = check("a", "Wrong password", Expect::Present);
    step.timeout_ms = 0;
    step.on_timeout = Transition::step("go");
    let io = Io::live(Arc::new(Broken), reader(rig.reader.clone()), rig.phone.clone(), rig.trace.clone());
    let done = engine::run(run_spec(flow(vec![step, key("go", "HOME")])), io, rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::StaleFrame, "{}", done.message);
    assert!(done.message.contains("screencap failed"), "{}", done.message);
    assert!(rig.phone.done().is_empty());
}

#[tokio::test(start_paused = true)]
async fn missing_ocr_models_end_the_run() {
    struct Missing;
    impl OcrEngine for Missing {
        fn read<'a>(&'a self, _: &'a Frame, _: Area) -> BoxFuture<'a, Result<Vec<crate::ocr::TextLine>, OcrError>> {
            Box::pin(async { Err(OcrError::Unavailable("run make fetch-deps".into())) })
        }
    }
    let rig = Rig::new(login_app((108, 240)));
    let io = Io::live(rig.phone.clone(), Arc::new(Missing), rig.phone.clone(), rig.trace.clone());
    let done = engine::run(run_spec(login_flow()), io, rig.control.clone()).await;
    assert_eq!((done.reason, done.message.as_str()), (FlowReason::OcrError, "run make fetch-deps"));
}

#[tokio::test(start_paused = true)]
async fn repeat_from_and_only_work() {
    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut spec = run_spec(flow(vec![key("a", "BACK"), key("b", "HOME")]));
    spec.repeat = Repeat::Cycles(3);
    let done = engine::run(spec, rig.live(), rig.control.clone()).await;
    assert_eq!((done.reason, done.message.as_str(), rig.phone.done().len()), (FlowReason::Completed, "Finished 3 cycles", 6));

    let rig = Rig::new(Phone::still(Vec::new()));
    let mut spec = run_spec(flow(vec![key("a", "BACK"), key("b", "HOME")]));
    spec.from_step = Some("b".into());
    engine::run(spec, rig.live(), rig.control.clone()).await;
    assert_eq!(rig.phone.done(), [DeviceAction::Key { name: "HOME".into(), code: 3 }]);

    let rig = Rig::new(Phone::still(Vec::new()));
    let mut spec = run_spec(flow(vec![act("a", "Sign in"), key("b", "HOME")]));
    spec.only_step = Some("a".into());
    let done = engine::run(spec, rig.live(), rig.control.clone()).await;
    assert_eq!((done.reason, done.executed), (FlowReason::OcrTimeout, 1), "one step, and how it went");
    assert!(rig.phone.done().is_empty());

    let rig = Rig::new(Phone::still(vec![block("Home", 0.1)]));
    let mut spec = run_spec(flow(vec![key("a", "BACK")]));
    spec.repeat = Repeat::For(Duration::from_secs(5));
    let done = engine::run(spec, rig.live(), rig.control.clone()).await;
    assert_eq!((done.reason, done.message.as_str()), (FlowReason::Completed, "Time is up"));
}

/// The real models on the rendered login screen, at two sizes. Runs when they
/// are installed (`make fetch-deps`, or CI).
#[tokio::test]
async fn real_ocr_drives_a_flow_on_the_fixture_when_models_are_installed() {
    let Some(_) = crate::ocr::models_dir().filter(|d| crate::ocr::model_files(d).is_some()) else {
        eprintln!("skipped: OCR models not installed");
        return;
    };
    let engine = tokio::task::spawn_blocking(crate::ocr::engine).await.unwrap().unwrap();
    let full = crate::ocr::decode_png(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/ocr-login.png")).unwrap()).unwrap();
    // The same screen at two thirds the size (nearest pixel).
    let (w, h) = (720u32, 1600u32);
    let small: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| ((y * full.height / h) * full.width + x * full.width / w) as usize))
        .flat_map(|at| full.pixels[at * 3..at * 3 + 3].to_vec())
        .collect();
    let small = RgbImage { width: w, height: h, pixels: small };
    struct Picture(Arc<RgbImage>);
    impl FrameProvider for Picture {
        fn connected(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { true })
        }
        fn grab(&self) -> BoxFuture<'_, Result<Frame, FrameError>> {
            Box::pin(async move { Ok(Frame { pixels: Some(self.0.clone()), width: self.0.width, height: self.0.height, captured_at: Instant::now() }) })
        }
    }
    for image in [Arc::new(full), Arc::new(small)] {
        let trace: Arc<Trace> = Arc::default();
        let mut step = act("tap", "Log in");
        step.matching = Some(MatchSpec::new(&["Log in"], MatchMode::Fuzzy));
        step.timeout_ms = 0;
        let io = Io::dry_run(Arc::new(Picture(image.clone())), reader(engine.clone()), trace.clone());
        let done = engine::run(run_spec(flow(vec![step])), io, Arc::default()).await;
        assert_eq!(done.reason, FlowReason::Completed, "{}: {}", image.width, done.message);
        let target = trace.of("action")[0].target.unwrap();
        // The button label is at x 460–620, y 1195–1240 of 1080×2400.
        assert!((target.x - 0.5).abs() < 0.05 && (target.y - 1215.0 / 2400.0).abs() < 0.015, "{target:?}");
    }
}

/* -------------------- the agent's adapters and runs -------------------- */

mod agent {
    use super::*;
    use crate::device_manager::AppState;
    use crate::macro_runner::{new_snapshot, MacroRuns, MacroTab, RunDevice, RunSnapshot, RunTools, Size, StartOptions};
    use adboard_protocol::{DeviceStatus, Role};
    use serde_json::json;

    fn tab(flow: Flow) -> MacroTab {
        let mut tab: MacroTab = serde_json::from_value(json!({
            "id": format!("flow-{}", uuid::Uuid::new_v4()), "name": "Login", "reference": { "width": 1080, "height": 2400 },
            "stop": { "mode": "cycles", "cycles": 1 }, "steps": []
        }))
        .unwrap();
        tab.flow = Some(serde_json::to_value(flow).unwrap());
        tab
    }

    /// An `adb` that logs what it is asked and answers screenshots with `png`.
    #[cfg(unix)]
    fn logging_adb(png: &[u8]) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("adboard-flow-adb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, log, shot) = (dir.join("adb"), dir.join("calls.log"), dir.join("shot.png"));
        std::fs::write(&shot, png).unwrap();
        let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in *'exec-out screencap -p'*) cat '{}';; esac\nexit 0\n", log.display(), shot.display());
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, log)
    }

    fn png_of(image: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&image.pixels).unwrap();
        writer.finish().unwrap();
        out
    }

    /// One online phone served by `adb`. Its `wm size` (1080×2400) is not the screenshot's size.
    async fn state_with_phone(adb: std::path::PathBuf) -> (AppState, RunDevice) {
        let state = AppState::new(Role::Controller, "flow-test".into(), "flow-test".into(), 0, Some(adb));
        let mut device = AppState::new(Role::Controller, "tpl".into(), "tpl".into(), 0, None)
            .list_devices()
            .await
            .into_iter()
            .find(|d| d.status == DeviceStatus::Online && d.platform == adboard_protocol::Platform::Android)
            .unwrap();
        device.id = "flow-phone".into();
        device.serial = format!("FLOW{}", uuid::Uuid::new_v4().simple());
        device.host_id = Some("flow-test".into());
        device.resolution.width = 1080;
        device.resolution.height = 2400;
        let run = RunDevice { id: device.id.clone(), name: device.name.clone(), online: true, resolution: Size { width: 1080.0, height: 2400.0 } };
        *state.inner.devices.write().await = vec![device];
        (state, run)
    }

    async fn play_through_adapters(state: &AppState, device: &RunDevice, dry_run: bool) -> RunSnapshot {
        let mut phone = crate::flow::adapters::phone_ports(state.clone())(device.clone());
        // The real frames and input; only the recognizer is the drawn-block one.
        phone.ocr = reader(Arc::new(Blocks::default()));
        let mut typed = Step::blank("type", StepKind::Action);
        typed.action = Some(Action::Text { value: "hello".into() });
        let mut open = Step::blank("open", StepKind::Action);
        open.action = Some(Action::OpenApp { package_name: "com.example.app".into(), activity: String::new(), restart: true });
        let steps = if dry_run { vec![act("tap", "Sign in"), typed, key("back", "BACK"), open] } else { vec![act("tap", "Sign in")] };
        let macro_tab = tab(flow(steps));
        let snapshot = Arc::new(Mutex::new(new_snapshot(&macro_tab, device)));
        let how = StartOptions { dry_run, ..Default::default() };
        crate::flow::runner::play(macro_tab, device.clone(), how, Some(phone), Arc::default(), snapshot.clone()).await;
        let done = snapshot.lock().unwrap().clone();
        done
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_dry_run_through_the_agent_sends_no_input() {
        let screen = draw(&[block("Sign in", 0.6)], 108, 240);
        let (adb, log) = logging_adb(&png_of(&screen));
        let (state, device) = state_with_phone(adb).await;
        let done = play_through_adapters(&state, &device, true).await;
        assert_eq!((done.status.as_str(), done.dry_run, done.touches), ("done", true, 4), "{:?}", done.message);
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(!calls.is_empty() && calls.lines().all(|l| l.ends_with("exec-out screencap -p")), "only screenshots: {calls}");

        // The same harness does see input from a live run.
        std::fs::write(&log, "").unwrap();
        let done = play_through_adapters(&state, &device, false).await;
        assert_eq!(done.status, "done", "{:?}", done.message);
        let calls = std::fs::read_to_string(&log).unwrap();
        // (0.5, 0.625) on the 108×240 screenshot, clamped to 0..=size-1 — not on `wm size`.
        assert!(calls.contains("shell input swipe 54 149 54 149 50"), "{calls}");
    }

    fn tools(state: &AppState) -> RunTools {
        crate::macro_automation::run_tools(state)
    }

    fn registry() -> &'static MacroRuns {
        Box::leak(Box::new(MacroRuns::default()))
    }

    #[tokio::test]
    async fn one_run_per_phone_across_flows_and_macros_and_stop_frees_it() {
        let state = AppState::new(Role::Controller, "lock-test".into(), "lock-test".into(), 0, None);
        let phone = state.list_devices().await.into_iter().find(|d| d.status == DeviceStatus::Online).unwrap();
        let device = RunDevice { id: phone.id.clone(), name: phone.name.clone(), online: true, resolution: Size { width: 1080.0, height: 2400.0 } };
        let reg = registry();
        let mut waiting = act("wait", "Never there");
        waiting.timeout_ms = 60_000;
        let flow_tab = tab(flow(vec![waiting]));
        reg.start_device(flow_tab.clone(), device.clone(), None, tools(&state)).unwrap();
        let mut original = flow_tab.clone();
        original.flow = None;
        for again in [flow_tab.clone(), original.clone()] {
            let refused = reg.start_device(again, device.clone(), None, tools(&state)).unwrap_err();
            assert!(refused.contains("already running"), "{refused}");
        }
        assert!(reg.stop_device(&device.id));
        let done = tokio::time::timeout(Duration::from_secs(2), reg.wait_devices(std::slice::from_ref(&device.id))).await.expect("stops promptly");
        assert_eq!(done[0].status, "stopped");
        assert_eq!(done[0].flow.as_ref().unwrap().reason, Some(FlowReason::Cancelled));

        // A dry run is never turned into a live one.
        let how = StartOptions { dry_run: true, ..Default::default() };
        assert_eq!(reg.start_device(original, device.clone(), how, tools(&state)).unwrap_err(), "Only flow macros have a dry run");

        // An invalid flow ends at once, saying why.
        let mut broken = flow_tab;
        broken.flow = Some(json!({ "schema": 2, "steps": [] }));
        reg.start_device(broken, device.clone(), None, tools(&state)).unwrap();
        let done = reg.wait_devices(std::slice::from_ref(&device.id)).await;
        assert_eq!((done[0].status.as_str(), done[0].flow.as_ref().unwrap().reason), ("failed", Some(FlowReason::ValidationError)));
    }
}

/* ------------------------------ pictures, elements, values ------------------------------ */

/// Reads like the usual recognizer, and lists the elements it was given.
struct Sees {
    text: Arc<LocalOcr>,
    elements: Box<dyn Fn() -> Result<Vec<nodes::UiNode>, OcrError> + Send + Sync>,
    asked: AtomicUsize,
}

impl Sees {
    fn new(rig: &Rig, elements: impl Fn() -> Result<Vec<nodes::UiNode>, OcrError> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { text: reader(rig.reader.clone()), elements: Box::new(elements), asked: AtomicUsize::new(0) })
    }
}

impl OcrEngine for Sees {
    fn read<'a>(&'a self, frame: &'a Frame, roi: Area) -> BoxFuture<'a, Result<Vec<crate::ocr::TextLine>, OcrError>> {
        self.text.read(frame, roi)
    }
    fn elements<'a>(&'a self, _frame: &'a Frame) -> BoxFuture<'a, Result<Vec<nodes::UiNode>, OcrError>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { (self.elements)() })
    }
}

fn element(text: &str, id: &str, y: f64) -> nodes::UiNode {
    nodes::UiNode { text: text.into(), content_desc: String::new(), resource_id: format!("com.game:id/{id}"), class: "android.widget.Button".into(), enabled: true, clickable: true, depth: 0, area: Area { x: 0.4, y, width: 0.2, height: 0.04 } }
}

fn by_node(id: &str, node: NodeSpec, action: Action) -> Step {
    let mut step = act(id, "x");
    (step.find, step.matching, step.node, step.action) = (FindBy::UiNode, None, Some(node), Some(action));
    step
}

const TAP: Action = Action::TapMatch { offset: Point { x: 0.0, y: 0.0 } };

fn pressed(actions: &[DeviceAction]) -> Vec<(f64, f64)> {
    actions.iter().filter_map(|a| if let DeviceAction::Press { point, .. } = a { Some(((point.x * 100.0).round() / 100.0, (point.y * 100.0).round() / 100.0)) } else { None }).collect()
}

#[tokio::test(start_paused = true)]
async fn an_element_is_tapped_and_text_is_the_fallback() {
    let named = |id: &str| NodeSpec { resource_id: id.into(), ..Default::default() };
    let rig = Rig::new(Phone::still(vec![block("Continue", 0.8)]));
    let sees = Sees::new(&rig, || Ok(vec![element("Play", "play", 0.3)]));
    let io = Io::live(rig.phone.clone(), sees.clone(), rig.phone.clone(), rig.trace.clone());
    let mut fallback = by_node("b", named("resume"), TAP);
    fallback.matching = Some(spec_of("Continue"));
    let done = engine::run(run_spec(flow(vec![by_node("a", named("play"), TAP), fallback])), io, rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    assert_eq!(pressed(&rig.phone.done()), [(0.5, 0.32), (0.5, 0.83)], "the element, then the text read from the picture");
    assert_eq!(rig.trace.of("matched")[0].matched.as_deref(), Some("Play"));
    assert_eq!(sees.asked.load(Ordering::SeqCst), 1, "the screen did not change, so its elements were not asked for again");

    // A screen that gives no list: the fallback still works, and without one the step says why it failed.
    for (matching, expected) in [(Some(spec_of("Continue")), FlowReason::Completed), (None, FlowReason::OcrError)] {
        let rig = Rig::new(Phone::still(vec![block("Continue", 0.8)]));
        let sees = Sees::new(&rig, || Err(OcrError::Failed("the screen never holds still".into())));
        let mut step = by_node("a", named("play"), TAP);
        step.matching = matching;
        let done = engine::run(run_spec(flow(vec![step])), Io::live(rig.phone.clone(), sees, rig.phone.clone(), rig.trace.clone()), rig.control.clone()).await;
        assert_eq!(done.reason, expected, "{}", done.message);
        assert!(expected == FlowReason::Completed || done.message.contains("never holds still"));
    }
    // Where there are no elements at all (an iPhone), it is said plainly.
    let rig = Rig::new(Phone::still(vec![]));
    let done = rig.play(flow(vec![by_node("a", named("play"), TAP)])).await;
    assert!(done.message.contains("only be read on an Android phone"), "{}", done.message);
}

#[tokio::test(start_paused = true)]
async fn a_picture_is_tapped_when_it_appears_and_not_from_an_old_screenshot() {
    // A picture of the "Allow" block with some of the screen around it.
    let shown = draw(&[block("Allow", 0.5)], 540, 1200);
    let area = Area { x: 0.2, y: 0.48, width: 0.6, height: 0.09 };
    let (image, _, _) = super::template::cut(&shown, area).unwrap();
    let mut step = act("a", "x");
    (step.find, step.matching) = (FindBy::TemplateMatch, None);
    step.template = Some(TemplateSpec { image, screen_width: 540, screen_height: 1200, ..TemplateSpec::blank() });
    let steps = flow(vec![step]);

    let rig = Rig::new(Phone::new((540, 1200), |time, _| if time > Duration::from_millis(700) { vec![block("Allow", 0.7)] } else { vec![] }));
    let done = rig.play(steps.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    let at = pressed(&rig.phone.done());
    assert!(at.len() == 1 && (at[0].0 - 0.5).abs() < 0.02 && (at[0].1 - 0.725).abs() < 0.02, "{at:?}");
    let matched = &rig.trace.of("matched")[0];
    assert!(matched.similarity.is_some_and(|s| s > 0.95) && matched.area.is_some());
    assert_eq!(rig.reads(), 0, "no text was read");

    let mut old = Phone::still(vec![block("Allow", 0.7)]);
    (old.size, old.age) = ((540, 1200), Duration::from_secs(9));
    let rig = Rig::new(old);
    assert_eq!(rig.play(steps).await.reason, FlowReason::StaleFrame);
    assert!(rig.phone.done().is_empty());
}

fn save(id: &str, spec: MatchSpec, variable: &str) -> Step {
    let mut step = act(id, "x");
    (step.matching, step.action) = (Some(spec), Some(Action::SaveText { variable: variable.into() }));
    step
}

#[tokio::test(start_paused = true)]
async fn a_saved_value_is_used_by_later_steps() {
    let rig = Rig::new(Phone::still(vec![block("Welcome", 0.1), block("Home", 0.5)]));
    let sees = Sees::new(&rig, || Ok(vec![element("Your code: 4821 (5 min)", "code", 0.3), element("Go (4821)", "go", 0.6)]));
    let mut kept = by_node("a", NodeSpec { text: r"code: (\d+) \(".into(), mode: MatchMode::Regex, ..Default::default() }, Action::SaveText { variable: "code".into() });
    kept.roi = Some(Roi { x: 0.0, y: 0.0, width: 1.0, height: 0.55 });
    let mut typed = Step::blank("b", StepKind::Action);
    typed.action = Some(Action::Text { value: "{code}-{other}".into() });
    // In a pattern the value is taken as it is, brackets and all.
    let used = by_node("c", NodeSpec { text: r"^Go \({code}\)$".into(), mode: MatchMode::Regex, ..Default::default() }, TAP);
    let io = Io::live(rig.phone.clone(), sees, rig.phone.clone(), rig.trace.clone());
    let done = engine::run(run_spec(flow(vec![kept, typed, used])), io, rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{}", done.message);
    assert_eq!(rig.phone.done()[0], DeviceAction::Text("4821-{other}".into()), "an unknown name stays as written");
    assert_eq!(pressed(&rig.phone.done()), [(0.5, 0.62)]);
    let saved = &rig.trace.of("saved")[0];
    assert_eq!(saved.vars.as_ref().unwrap()["code"], "4821");

    // All text of an area, without looking for any.
    let rig = Rig::new(Phone::still(vec![block("Welcome", 0.1), block("Home", 0.5)]));
    let mut all = save("a", MatchSpec::new(&[], MatchMode::Contains), "all");
    all.matching = None;
    assert_eq!(rig.play(flow(vec![all])).await.reason, FlowReason::Completed);
    assert_eq!(rig.trace.of("saved")[0].vars.as_ref().unwrap()["all"], "Welcome Home");
}

#[tokio::test(start_paused = true)]
async fn a_value_that_was_not_found_does_not_linger_and_is_never_typed() {
    let rig = Rig::new(Phone::still(vec![block("Home", 0.5)]));
    let mut again = save("b", spec_of("Welcome"), "name");
    again.on_timeout = Transition::next();
    let mut typed = Step::blank("c", StepKind::Action);
    typed.action = Some(Action::Text { value: "{name}".into() });
    let done = rig.play(flow(vec![save("a", spec_of("Home"), "name"), again, typed])).await;
    assert_eq!(done.reason, FlowReason::ActionError);
    assert!(done.message.contains("nothing to type"), "{}", done.message);
    assert!(rig.phone.done().is_empty());
}

/* ------------------------------ screenshot steps ------------------------------ */

/// Keeps what it is given, or refuses.
#[derive(Default)]
struct Album {
    kept: Mutex<Vec<ShotRequest>>,
    refuse: bool,
}

impl ShotFactsSource for Album {
    fn facts(&self) -> BoxFuture<'_, Result<ShotFacts, String>> {
        Box::pin(async { Ok(ShotFacts { serial: "R5".into(), model: "SM-G935F".into(), device: "Desk phone".into() }) })
    }
    fn would_send(&self, _: &DiscordAsk) -> Fate {
        Fate::new("skipped", "Discord is not set up".to_string())
    }
}

impl ShotStore for Album {
    fn keep<'a>(&'a self, shot: ShotRequest, _: &'a Arc<RunControl>) -> BoxFuture<'a, Result<adboard_protocol::FlowScreenshot, String>> {
        Box::pin(async move {
            if self.refuse {
                return Err("the disk is full".into());
            }
            let kept = adboard_protocol::FlowScreenshot { id: "1".into(), path: shot.named.path(), tag: shot.named.stem.clone(), ..Default::default() };
            self.kept.lock().unwrap().push(shot);
            Ok(kept)
        })
    }
}

fn picture_action(change: serde_json::Value) -> Action {
    let mut action = serde_json::json!({ "type": "screenshot" });
    action.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
    serde_json::from_value(action).unwrap()
}

fn picture(id: &str, change: serde_json::Value) -> Step {
    let mut step = Step::blank(id, StepKind::Action);
    step.action = Some(picture_action(change));
    step
}

#[tokio::test(start_paused = true)]
async fn a_screenshot_step_keeps_the_frame_it_looked_at_or_a_new_one() {
    let rig = Rig::new(login_app((108, 240)));
    let album = Arc::new(Album::default());
    let mut seen = act("a", "Sign in");
    seen.action = Some(picture_action(serde_json::json!({ "tag": "{model} {step}" })));
    let mut fresh = act("b", "Sign in");
    (fresh.label, fresh.action) = ("Again/..".into(), Some(picture_action(serde_json::json!({ "tag": "{device}_{step}", "reuseFrame": false, "subfolder": "{macro}" }))));
    let plain = picture("c", serde_json::json!({ "sendToDiscord": true, "discordCaption": "{macro} on {device}", "discordCooldownSecs": 9 }));
    let done = engine::run(run_spec(flow(vec![seen, fresh, plain])), rig.live().with_shots(album.clone(), album.clone()), rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed, "{done:?}");
    assert_eq!(rig.phone.grabs.load(Ordering::SeqCst), 4, "one look, a look and a new picture, a new picture");
    let kept = album.kept.lock().unwrap();
    assert_eq!(kept.iter().take(2).map(|k| k.named.path()).collect::<Vec<_>>(), ["Screenshots/R5/SM-G935F step 1.png", "Screenshots/R5/Farm/Desk phone_Again__.png"]);
    assert!(kept[2].named.stem.starts_with("Farm_step 3_"), "{}", kept[2].named.stem);
    assert_eq!(crate::ocr::decode_png(&kept[0].png).unwrap().pixels, draw(&[block("Sign in", 0.6)], 108, 240).pixels);
    assert_eq!((kept[0].discord.is_none(), kept[2].discord.clone()), (true, Some(DiscordAsk { caption: "Farm on Desk phone".into(), cooldown_secs: 9, ignore_quiet_hours: false })));
    assert!(rig.phone.done().is_empty(), "nothing was sent to the phone");
    assert_eq!(rig.trace.of("screenshot").len(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_dry_run_only_says_what_a_picture_would_be_called() {
    let rig = Rig::new(Phone::still(vec![]));
    let album = Arc::new(Album::default());
    let done = engine::run(run_spec(flow(vec![picture("a", serde_json::json!({ "tag": "x", "sendToDiscord": true }))])), rig.dry().with_shots(album.clone(), album.clone()), rig.control.clone()).await;
    assert_eq!(done.reason, FlowReason::Completed);
    assert!(album.kept.lock().unwrap().is_empty());
    let said = rig.trace.of("screenshot").remove(0);
    assert_eq!((said.dry_run, said.detail.as_deref()), (true, Some("Screenshots/R5/x.png; Discord: skipped (Discord is not set up)")));
}

#[tokio::test(start_paused = true)]
async fn no_picture_is_kept_when_it_is_old_the_phone_is_gone_or_the_run_was_stopped() {
    let steps = || flow(vec![picture("a", serde_json::json!({}))]);
    let play = |phone: Phone, stop: bool, refuse: bool| async move {
        let rig = Rig::new(phone);
        if stop {
            rig.control.stop();
        }
        let album = Arc::new(Album { refuse, ..Default::default() });
        let done = engine::run(run_spec(steps()), rig.live().with_shots(album.clone(), album.clone()), rig.control.clone()).await;
        let kept = album.kept.lock().unwrap().len();
        (done.reason, kept)
    };
    let mut old = Phone::still(vec![]);
    old.age = Duration::from_secs(9);
    let mut gone = Phone::still(vec![]);
    gone.connected = false;
    // The paused clock may not go back far enough for an old picture at once.
    tokio::time::advance(Duration::from_secs(20)).await;
    assert_eq!(play(old, false, false).await, (FlowReason::StaleFrame, 0));
    assert_eq!(play(gone, false, false).await, (FlowReason::Offline, 0));
    assert_eq!(play(Phone::still(vec![]), true, false).await, (FlowReason::Cancelled, 0));
    assert_eq!(play(Phone::still(vec![]), false, true).await, (FlowReason::ActionError, 0));
}

#[test]
fn screenshot_steps_are_checked() {
    let check = |action: serde_json::Value| {
        validate::parse(&serde_json::json!({ "schema": 2, "limits": { "maxSteps": 5, "maxRuntimeMs": 5000 }, "steps": [{ "id": "a", "kind": "action", "action": action }] })).map(|(_, warnings)| warnings)
    };
    let with = |key: &str, value: serde_json::Value| check(serde_json::json!({ "type": "screenshot", key: value }));
    assert_eq!(check(serde_json::json!({ "type": "screenshot" })).unwrap(), []);
    assert_eq!(with("tag", "{model}_{device}_{macro}_{step}_{date}_{ts}".into()).unwrap(), []);
    assert!(with("tag", "{coins}".into()).unwrap()[0].message.contains("no step saves"));
    let hook = "https://discord.com/api/webhooks/123456/abcdefghijklmnopqrstuvwxyz";
    for (key, value) in [
        ("tag", "a/b".into()), ("tag", "x".repeat(121).into()), ("tag", "a\nb".into()), ("subfolder", "../x".into()), ("subfolder", "/x".into()), ("subfolder", "a/b/c/d".into()),
        ("discordCaption", "x".repeat(301).into()), ("discordCaption", hook.into()), ("discordCooldownSecs", 86_401.into()), ("discordCooldownSecs", serde_json::json!(-1)),
        ("webhookUrl", hook.into()), ("url", hook.into()), ("headers", serde_json::json!({})),
    ] {
        let issues = with(key, value).expect_err(key);
        assert!(!format!("{issues:?}").contains("abcdefghij"), "{issues:?}");
    }
    // A flow without the action is written as it always was.
    let old = serde_json::to_string(&flow(vec![key("a", "BACK")])).unwrap();
    assert!(!old.contains("screenshot") && !old.contains("discord"));
}
