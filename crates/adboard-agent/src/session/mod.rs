//! Scrcpy session manager + ADB input injection + local H264 video pumps.
//!
//! - When `ADBOARD_VIDEO_SOURCE=testpattern` (or `auto` without scrcpy-server+ADB):
//!   pump synthetic Annex-B H264 (`backend: testpattern`).
//! - When scrcpy-server + ADB are ready and source is `auto|scrcpy`: start standalone
//!   scrcpy-server with `raw_stream=true`, demux Annex-B AUs into the video hub
//!   (`backend: scrcpy`).
//! - Touch, swipe, typing, and keycodes: scrcpy control-socket messages.
//! - Nav keys: `adb shell input keyevent` when ADB is available; otherwise stub.

mod reset_gate;
pub use reset_gate::ResetStats;
mod retry;
pub use retry::RetryBook;
mod virtual_displays;
use crate::audio::AudioHub;
use crate::scrcpy_control::ControlSender;
use crate::virtual_display::{self, VirtualDisplaySpec};
use crate::scrcpy_video::{
    cleanup_forward, scrcpy_server_jar, scrcpy_video_ready, start_scrcpy_audio_capture,
    start_scrcpy_raw_capture, video_launch_for, AudioCapture, ServerLog,
};
use crate::video::{
    h264_status_for_session, should_use_testpattern, start_scrcpy_fixture_pump,
    start_testpattern_pump, Lane, VideoHub, VideoPump, VideoSourceKind, TESTPATTERN_CODEC_STRING,
    TESTPATTERN_HEIGHT, TESTPATTERN_WIDTH,
};
use adboard_protocol::{
    adb_install_args, adb_keyevent_args, adb_tap_args, nav_keycode, AudioStatusFrame, InjectMode,
    InjectStatus, MappedTap, NavActionType, PointerPhase, PointerTool, ScrcpyAvailability,
    SessionStatus,
    StreamState, VideoStatusFrame,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::process::Child;
use tokio::sync::{broadcast, Mutex, RwLock};
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub struct InjectResult {
    pub status: InjectStatus,
    pub detail: Option<String>,
}

struct LiveSession {
    info: SessionStatus,
    /// scrcpy-server `adb shell` child (raw stream path).
    child: Option<Child>,
    video: Option<VideoPump>,
    /// Local TCP port used for `adb forward` (removed on stop).
    forward_port: Option<u16>,
    /// Recent scrcpy-server stdout/stderr, when a real server was started.
    server_log: Option<ServerLog>,
    /// Scrcpy control socket. Touch, clipboard, and display power are written here.
    control: Option<ControlSender>,
    /// Opus scrcpy-server, when audio forwarding is on.
    audio_child: Option<Child>,
    audio_port: Option<u16>,
}

/// Quality, audio, and screen-off choices for the next (or current) scrcpy session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrcpyPrefs {
    pub quality: String,
    pub audio: bool,
    pub screen_off: bool,
    /// `custom` quality values (ignored for presets).
    pub max_size: Option<u32>,
    pub video_bit_rate: Option<u32>,
    pub max_fps: Option<u32>,
    /// `h264` or `h265`: what the phone's encoder is asked for.
    pub codec: String,
}

impl ScrcpyPrefs {
    pub fn launch(&self) -> crate::scrcpy_video::VideoLaunch {
        if self.quality == "custom" {
            crate::scrcpy_video::video_launch_custom(
                self.max_size,
                self.video_bit_rate,
                self.max_fps,
                self.screen_off,
            )
        } else {
            video_launch_for(&self.quality, self.screen_off)
        }
    }

    pub fn parse_codec(raw: &str) -> Result<String, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "h264" => Ok("h264".into()),
            "h265" | "hevc" => Ok("h265".into()),
            _ => Err("codec must be h264 or h265".into()),
        }
    }
}

impl Default for ScrcpyPrefs {
    fn default() -> Self {
        Self {
            quality: "balanced".into(),
            audio: false,
            screen_off: false,
            max_size: None,
            video_bit_rate: None,
            max_fps: None,
            codec: "h264".into(),
        }
    }
}

pub struct OptionsApplied {
    pub restarted: Vec<String>,
    /// Serial + result for an immediate screen-power message (no stream restart).
    pub power: Vec<(String, Result<(), String>)>,
}

pub struct SessionManager {
    sessions: RwLock<HashMap<String, LiveSession>>,
    adb_path: Option<PathBuf>,
    scrcpy_path: Option<PathBuf>,
    scrcpy_server: Option<PathBuf>,
    inject_mode: InjectMode,
    video_hub: Arc<VideoHub>,
    audio_hub: Arc<AudioHub>,
    video_source: VideoSourceKind,
    prefs: RwLock<ScrcpyPrefs>,
    clipboard_tx: broadcast::Sender<(String, String)>,
    /// One audio start or stop at a time, so a reload cannot launch a second server.
    audio_gates: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// How long a keyframe request waits for a new stream's first frame before it is sent anyway (see `reset_video`).
    first_frame_grace_ms: std::sync::atomic::AtomicU64,
    /// Phones that could not stream H.265: they get H.264 until the codec setting changes.
    no_h265: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Phones whose new stream is being watched for a first frame (one watcher each).
    first_frame_watch: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// Phones whose last scrcpy start failed and has not succeeded since: the reaper retries them while someone
    /// watches (see `retry`), and the next start clears a leftover server first.
    start_failed: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Keyframe requests per phone are spaced out, whoever asks (see `reset_gate`).
    reset_gate: Arc<std::sync::Mutex<reset_gate::ResetGate>>,
    /// Settings of each virtual display, by `<serial>#vd<N>` key.
    virtual_specs: RwLock<HashMap<String, VirtualDisplaySpec>>,
    /// The iPhones on this computer (set once by `AppState::new`), for the iPhone picture.
    ios: std::sync::OnceLock<Arc<crate::ios::manager::IosManager>>,
}

impl SessionManager {
    pub fn new(
        adb_path: Option<PathBuf>,
        scrcpy_path: Option<PathBuf>,
        video_hub: Arc<VideoHub>,
    ) -> Arc<Self> {
        Self::new_with_source(
            adb_path,
            scrcpy_path,
            video_hub,
            VideoSourceKind::from_env(),
        )
    }

    pub fn new_with_source(
        adb_path: Option<PathBuf>,
        scrcpy_path: Option<PathBuf>,
        video_hub: Arc<VideoHub>,
        video_source: VideoSourceKind,
    ) -> Arc<Self> {
        let inject_mode = if adb_path.is_some() {
            InjectMode::Adb
        } else {
            InjectMode::Stub
        };
        let scrcpy_server = scrcpy_server_jar(scrcpy_path.as_deref());
        info!(
            ?video_source,
            scrcpy_bin = scrcpy_path.as_ref().map(|p| p.display().to_string()),
            scrcpy_server = scrcpy_server.as_ref().map(|p| p.display().to_string()),
            "video source configured"
        );
        let (clipboard_tx, _) = broadcast::channel(64);
        Arc::new(Self {
            sessions: RwLock::new(HashMap::new()),
            adb_path,
            scrcpy_path,
            scrcpy_server,
            inject_mode,
            video_hub,
            audio_hub: AudioHub::new(),
            video_source,
            prefs: RwLock::new(ScrcpyPrefs::default()),
            clipboard_tx,
            audio_gates: std::sync::Mutex::new(HashMap::new()),
            first_frame_grace_ms: std::sync::atomic::AtomicU64::new(5_000),
            start_failed: std::sync::Mutex::new(std::collections::HashSet::new()),
            no_h265: Default::default(),
            first_frame_watch: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
            reset_gate: Arc::new(std::sync::Mutex::new(reset_gate::ResetGate::with_deadline(
                reset_gate::RESET_GAP,
                reset_gate::deadline_from(crate::env::var("RESET_DEADLINE_MS").ok().as_deref()),
            ))),
            virtual_specs: RwLock::new(HashMap::new()),
            ios: std::sync::OnceLock::new(),
        })
    }

    /// The iPhone manager when `serial` is a real iPhone (one with a WebDriverAgent bring-up). The mock iPhone has
    /// none and keeps the mock fleet's stubbed input.
    fn ios_for(&self, serial: &str) -> Option<&Arc<crate::ios::manager::IosManager>> {
        if !crate::ios::is_ios_serial(serial) {
            return None;
        }
        self.ios.get().filter(|m| m.handle(serial).is_some())
    }

    fn ios_result(r: Result<(), String>) -> InjectResult {
        match r {
            Ok(()) => InjectResult { status: InjectStatus::Ok, detail: Some("WebDriverAgent".into()) },
            Err(e) => InjectResult { status: InjectStatus::Error, detail: Some(e) },
        }
    }

    pub fn set_ios(&self, ios: Arc<crate::ios::manager::IosManager>) {
        let _ = self.ios.set(ios);
    }

    pub fn video_hub(&self) -> Arc<VideoHub> {
        self.video_hub.clone()
    }

    pub fn audio_hub(&self) -> Arc<AudioHub> {
        self.audio_hub.clone()
    }

    pub fn subscribe_clipboard(&self) -> broadcast::Receiver<(String, String)> {
        self.clipboard_tx.subscribe()
    }

    pub async fn prefs(&self) -> ScrcpyPrefs {
        self.prefs.read().await.clone()
    }

    /// The scrcpy server version this computer would start, when a server jar is present.
    pub fn scrcpy_server_version(&self) -> Option<String> {
        self.scrcpy_server.as_deref().map(|jar| crate::scrcpy_video::scrcpy_server_version(jar, self.scrcpy_path.as_deref()))
    }

    pub fn inject_mode(&self) -> InjectMode {
        self.inject_mode
    }

    pub fn scrcpy_availability(&self) -> ScrcpyAvailability {
        if self.scrcpy_path.is_some() || self.scrcpy_server.is_some() {
            ScrcpyAvailability::Available
        } else {
            ScrcpyAvailability::Missing
        }
    }

    fn scrcpy_ready(&self) -> bool {
        scrcpy_video_ready(self.adb_path.as_deref(), self.scrcpy_server.as_deref())
    }

    pub fn backend_label(&self) -> &'static str {
        if should_use_testpattern(self.video_source, self.scrcpy_ready()) {
            "testpattern"
        } else if self.scrcpy_ready() || self.scrcpy_server.is_some() || self.scrcpy_path.is_some()
        {
            "scrcpy"
        } else {
            "stub"
        }
    }

    fn stub_note(&self) -> String {
        match self.video_source {
            VideoSourceKind::Off => {
                "video source off — set ADBOARD_VIDEO_SOURCE=testpattern to enable synthetic H264"
                    .into()
            }
            VideoSourceKind::Scrcpy => {
                "scrcpy video requested but ADB or scrcpy-server missing — set ADB_PATH + SCRCPY_SERVER_PATH (or install scrcpy)"
                    .into()
            }
            _ => {
                "no video backend — set ADBOARD_VIDEO_SOURCE=testpattern or install scrcpy-server + ADB"
                    .into()
            }
        }
    }

    pub async fn ensure_session(&self, serial: &str) -> SessionStatus {
        let mut guard = self.sessions.write().await;
        if let Some(live) = guard.get(serial) {
            return live.info.clone();
        }
        let backend = self.backend_label();
        let note = if backend == "testpattern" {
            "session registered — call start (or open video WS) for synthetic H264".into()
        } else if self.scrcpy_ready() {
            "session registered — call start to launch scrcpy-server raw H264".into()
        } else {
            self.stub_note()
        };
        let info = SessionStatus {
            serial: serial.to_string(),
            stream: StreamState::Idle,
            note,
            backend: backend.into(),
        };
        guard.insert(
            serial.to_string(),
            LiveSession {
                info: info.clone(),
                child: None,
                video: None,
                forward_port: None,
                server_log: None,
                control: None,
                audio_child: None,
                audio_port: None,
            },
        );
        info
    }

    pub async fn get_session(&self, serial: &str) -> Option<SessionStatus> {
        self.sessions
            .read()
            .await
            .get(serial)
            .map(|s| s.info.clone())
    }

    pub async fn list_sessions(&self) -> Vec<SessionStatus> {
        self.sessions
            .read()
            .await
            .values()
            .map(|s| s.info.clone())
            .collect()
    }

    /// Ensure a local H264 pump is running for `serial` (used by video WS subscribe).
    /// Does not tear down an already-streaming session.
    pub async fn ensure_streaming(&self, serial: &str) -> SessionStatus {
        let _ = self.ensure_session(serial).await;
        if let Some(s) = self.get_session(serial).await {
            let waiting_iphone = s.stream == StreamState::Starting && crate::ios::is_ios_serial(serial) && !self.has_video(serial).await;
            if s.stream == StreamState::Streaming || (s.stream == StreamState::Starting && !waiting_iphone) {
                return s;
            }
        }
        self.start(serial).await
    }

    async fn has_video(&self, serial: &str) -> bool {
        self.sessions.read().await.get(serial).is_some_and(|live| live.video.is_some())
    }

    /// Phones whose last start failed and has not succeeded since, with their stream state: `Error` means
    /// waiting for a retry, anything else a retry (or the first start) is under way.
    pub async fn pending_start_failures(&self) -> Vec<(String, StreamState)> {
        let serials: Vec<String> = self.start_failed.lock().map(|failed| failed.iter().cloned().collect()).unwrap_or_default();
        let guard = self.sessions.read().await;
        serials
            .into_iter()
            .map(|serial| {
                let stream = guard.get(&serial).map_or(StreamState::Idle, |live| live.info.stream);
                (serial, stream)
            })
            .collect()
    }

    pub async fn video_status_frame(&self, serial: &str) -> VideoStatusFrame {
        self.video_status_frame_on(serial, Lane::H264).await
    }

    /// The status as the viewers of one lane should see it.
    pub async fn video_status_frame_on(&self, serial: &str, lane: Lane) -> VideoStatusFrame {
        let session = self
            .get_session(serial)
            .await
            .unwrap_or_else(|| SessionStatus {
                serial: serial.into(),
                stream: StreamState::Idle,
                note: self.stub_note(),
                backend: self.backend_label().into(),
            });
        self.enrich_video_status(&session, lane).await
    }

    /// Where a viewer that can decode HEVC belongs now; `None` while nothing streams.
    pub async fn video_lane(&self, serial: &str) -> Option<Lane> {
        let guard = self.sessions.read().await;
        let live = guard.get(serial).filter(|live| live.info.stream == StreamState::Streaming)?;
        live.video.as_ref().map(|pump| if pump.lanes().is_some() { Lane::Hevc } else { Lane::H264 })
    }

    pub async fn enrich_video_status(&self, session: &SessionStatus, lane: Lane) -> VideoStatusFrame {
        let guard = self.sessions.read().await;
        if let Some(live) = guard.get(&session.serial) {
            if let Some(ref pump) = live.video {
                if let Some(lanes) = pump.lanes() {
                    return lanes.frame(session, lane);
                }
                return h264_status_for_session(
                    &session.serial,
                    session.stream,
                    session.note.clone(),
                    &pump.backend,
                    Some(pump.display_width()),
                    Some(pump.display_height()),
                    Some(&pump.codec_string),
                );
            }
        }
        if session.backend == "testpattern" && session.stream == StreamState::Streaming {
            return VideoStatusFrame::from_session(session).with_h264(
                TESTPATTERN_WIDTH,
                TESTPATTERN_HEIGHT,
                TESTPATTERN_CODEC_STRING,
            );
        }
        VideoStatusFrame::from_session(session)
    }

    /// Start video for `serial`: testpattern pump and/or scrcpy-server raw stream.
    pub async fn start(&self, serial: &str) -> SessionStatus {
        let _ = self.ensure_session(serial).await;

        // Already streaming with a pump / child — idempotent.
        {
            let guard = self.sessions.read().await;
            if let Some(live) = guard.get(serial) {
                if live.info.stream == StreamState::Streaming
                    && (live.video.is_some() || live.child.is_some())
                {
                    return live.info.clone();
                }
            }
        }

        self.stop_producers(serial).await;

        let use_pattern = should_use_testpattern(self.video_source, self.scrcpy_ready());

        // An iPhone has no scrcpy: its picture is WebDriverAgent's MJPEG stream through ffmpeg. A real iPhone
        // (one with a bring-up) always takes this path; the mock iPhone keeps the test pattern.
        if crate::ios::is_ios_serial(serial) {
            let real = self.ios.get().is_some_and(|m| m.handle(serial).is_some());
            if real || !use_pattern {
                return self.start_ios(serial).await;
            }
        }

        if use_pattern {
            if crate::ios::is_ios_serial(serial) && crate::hevc::mock_feed::wanted() {
                return match crate::hevc::mock_feed::of(serial) {
                    Ok(feed) => self.start_ios_source(serial, IosSource::Native(feed), crate::video::ffmpeg_binary(), 30).await,
                    Err(why) => self.set_status(serial, StreamState::Error, why).await,
                };
            }
            // The mock phones asked for H.265 send real HEVC, so the whole path can be tried without a phone.
            if self.prefs.read().await.codec == "h265" && !crate::ios::is_ios_serial(serial) && crate::video::ffmpeg_binary().is_some() {
                if let Ok(feed) = crate::hevc::mock_feed::of(serial) {
                    return self.start_mock_h265(serial, feed).await;
                }
            }
            return self.start_testpattern(serial).await;
        }

        if self.video_source == VideoSourceKind::Off {
            return self
                .set_status(serial, StreamState::Idle, self.stub_note())
                .await;
        }

        // Forced scrcpy without hardware: optional fixture mock for CI.
        if !self.scrcpy_ready() {
            if crate::env::truthy("SCRCPY_FIXTURE") {
                return self.start_scrcpy_fixture(serial).await;
            }
            return self
                .set_status(serial, StreamState::Idle, self.stub_note())
                .await;
        }

        self.start_scrcpy(serial).await
    }

    /// An iPhone could not start: say why, and let the reaper retry while a page is watching.
    async fn ios_start_failed(&self, serial: &str, why: String) -> SessionStatus {
        warn!(serial, %why, "iPhone picture did not start");
        if let Ok(mut failed) = self.start_failed.lock() {
            failed.insert(serial.to_string());
        }
        self.set_status(serial, StreamState::Error, why).await
    }

    /// The stream state and note an iPhone that is not ready shows: a step that is still working is "starting",
    /// not an error; only a step that is stuck (Trust, Developer Mode, no WebDriverAgent...) is an error.
    fn ios_wait_state(state: &crate::ios::runner::PhoneState) -> (StreamState, String) {
        if state.blocked || state.step == crate::ios::runner::Step::Failed {
            (StreamState::Error, state.message.clone())
        } else {
            (StreamState::Starting, format!("Starting the iPhone: {}", state.message))
        }
    }

    async fn ios_not_ready(&self, serial: &str, state: &crate::ios::runner::PhoneState) -> SessionStatus {
        let (stream, note) = Self::ios_wait_state(state);
        if stream == StreamState::Error {
            return self.ios_start_failed(serial, note).await;
        }
        // Nothing to retry: the picture starts when WebDriverAgent becomes ready (see `ios::manager::Pictures`).
        if let Ok(mut failed) = self.start_failed.lock() {
            failed.remove(serial);
        }
        self.set_status(serial, stream, note).await
    }

    /// Keep a not-yet-ready iPhone's tile text in step with its bring-up. Returns the new status when it changed.
    pub async fn note_ios_progress(&self, serial: &str, state: &crate::ios::runner::PhoneState) -> Option<SessionStatus> {
        let (stream, note) = Self::ios_wait_state(state);
        {
            let guard = self.sessions.read().await;
            if let Some(live) = guard.get(serial) {
                if live.video.is_some() || (live.info.stream == stream && live.info.note == note) {
                    return None;
                }
            }
        }
        if stream == StreamState::Error {
            if let Ok(mut failed) = self.start_failed.lock() {
                failed.insert(serial.to_string());
            }
        } else if let Ok(mut failed) = self.start_failed.lock() {
            failed.remove(serial);
        }
        Some(self.set_status(serial, stream, note).await)
    }

    async fn start_ios(&self, serial: &str) -> SessionStatus {
        use crate::ios::runner::Step;
        let Some(ios) = self.ios.get() else {
            return self.ios_start_failed(serial, "iPhone support is not available".into()).await;
        };
        let Some(handle) = ios.handle(serial) else {
            return self.ios_start_failed(serial, "this iPhone is not connected".into()).await;
        };
        let state = handle.snapshot();
        // The native backend streams HEVC from the phone itself; the WebDriverAgent backend serves MJPEG.
        let native = handle.native.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let source = match (state.step, &native, state.mjpeg_port) {
            (Step::Ready, Some(link), _) => IosSource::Native(link.feed.clone()),
            (Step::Ready, None, Some(port)) => IosSource::Mjpeg(port),
            _ => return self.ios_not_ready(serial, &state).await,
        };
        self.start_ios_source(serial, source, crate::ios::tools::ffmpeg_path(&crate::paths::ios_tools_dir()), crate::ios::video::MjpegSettings::from_env().fps).await
    }

    async fn start_ios_source(&self, serial: &str, source: IosSource, ffmpeg: Option<PathBuf>, fps: u32) -> SessionStatus {
        if let (IosSource::Native(feed), true) = (&source, crate::hevc::passthrough::enabled()) {
            return self.start_passthrough(serial, feed.clone(), ffmpeg, fps).await;
        }
        let backend_label = if matches!(source, IosSource::Native(_)) { "ios-native" } else { "ios-mjpeg" };
        let Some(ffmpeg) = ffmpeg else {
            return self
                .ios_start_failed(serial, "ffmpeg was not found. Settings > iPhone tools > Download ffmpeg".into())
                .await;
        };
        self.set_status(serial, StreamState::Starting, "starting the iPhone picture".into()).await;
        let started = match source {
            IosSource::Native(feed) => crate::hevc::transcode::start_hevc_pump(self.video_hub.clone(), serial.to_string(), crate::hevc::passthrough::Origin::Iphone, &ffmpeg, feed, fps).await,
            IosSource::Mjpeg(port) => crate::ios::video::start_ios_pump(self.video_hub.clone(), serial.to_string(), &ffmpeg, port, fps).await,
        };
        match started {
            Ok(pump) => {
                if let Ok(mut failed) = self.start_failed.lock() {
                    failed.remove(serial);
                }
                let info = {
                    let mut guard = self.sessions.write().await;
                    let live = guard.entry(serial.to_string()).or_insert_with(|| LiveSession {
                        info: SessionStatus { serial: serial.to_string(), stream: StreamState::Idle, note: String::new(), backend: backend_label.into() },
                        child: None,
                        video: None,
                        forward_port: None,
                        server_log: None,
                        control: None,
                        audio_child: None,
                        audio_port: None,
                    });
                    live.video = Some(pump);
                    live.info.stream = StreamState::Streaming;
                    live.info.note = if backend_label == "ios-native" { "iPhone HEVC → ffmpeg H264 → WS annex-B" } else { "iPhone MJPEG → ffmpeg H264 → WS annex-B" }.into();
                    live.info.backend = backend_label.into();
                    live.info.clone()
                };
                info!(serial, "iPhone session streaming");
                self.publish_video_status(&info).await;
                info
            }
            Err(e) => self.ios_start_failed(serial, format!("iPhone picture failed: {e}")).await,
        }
    }

    /// The phone's own HEVC for viewers that can decode it; ffmpeg only runs for the others.
    async fn start_passthrough(&self, serial: &str, feed: Arc<crate::hevc::feed::HevcFeed>, ffmpeg: Option<PathBuf>, fps: u32) -> SessionStatus {
        let pump = crate::hevc::passthrough::start(self.video_hub.clone(), serial.to_string(), crate::hevc::passthrough::Origin::Iphone, ffmpeg, feed, fps).await;
        if let Ok(mut failed) = self.start_failed.lock() {
            failed.remove(serial);
        }
        let info = SessionStatus { serial: serial.to_string(), stream: StreamState::Streaming, note: "iPhone HEVC".into(), backend: "ios-native".into() };
        self.sessions.write().await.insert(
            serial.to_string(),
            LiveSession { info: info.clone(), child: None, video: Some(pump), forward_port: None, server_log: None, control: None, audio_child: None, audio_port: None },
        );
        info!(serial, "iPhone session streaming");
        self.publish_video_status(&info).await;
        info
    }

    async fn start_mock_h265(&self, serial: &str, feed: Arc<crate::hevc::feed::HevcFeed>) -> SessionStatus {
        let pump = crate::hevc::passthrough::start(self.video_hub.clone(), serial.to_string(), crate::hevc::passthrough::Origin::Android, crate::video::ffmpeg_binary(), feed, 30).await;
        let info = SessionStatus { serial: serial.to_string(), stream: StreamState::Streaming, note: "synthetic H265 test pattern".into(), backend: "scrcpy".into() };
        self.sessions.write().await.insert(
            serial.to_string(),
            LiveSession { info: info.clone(), child: None, video: Some(pump), forward_port: None, server_log: None, control: None, audio_child: None, audio_port: None },
        );
        self.publish_video_status(&info).await;
        info
    }

    async fn start_scrcpy(&self, serial: &str) -> SessionStatus {
        let adb = self.adb_path.clone().expect("scrcpy_ready checked adb");
        let server = self
            .scrcpy_server
            .clone()
            .expect("scrcpy_ready checked server");

        self.set_status(
            serial,
            StreamState::Starting,
            format!("starting scrcpy-server raw H264 ({})", server.display()),
        )
        .await;

        let prefs = self.prefs.read().await.clone();
        let mut launch = prefs.launch();
        let virtual_spec = self.virtual_specs.read().await.get(serial).cloned();
        let is_virtual = virtual_spec.is_some();
        // The last start of this phone failed: a server from an earlier run may still hold its socket.
        let retrying = self.start_failed.lock().map(|failed| failed.contains(serial)).unwrap_or(false);
        if retrying && !is_virtual {
            crate::scrcpy_video::kill_leftover_server(&adb, serial).await;
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        // H.265 needs ffmpeg for the viewers that cannot decode it, and a phone that could not do it is not asked again.
        let mut about_codec = None;
        if prefs.codec == "h265" {
            if crate::ios::tools::ffmpeg_path(&crate::paths::ios_tools_dir()).is_none() {
                about_codec = Some("H.265 needs ffmpeg on this computer: using H.264");
            } else if self.no_h265.lock().unwrap_or_else(|e| e.into_inner()).contains(serial) {
                about_codec = Some("this phone could not stream H.265: using H.264");
            } else {
                launch.h265 = true;
            }
        }
        let capture = |launch| {
            start_scrcpy_raw_capture(
                self.video_hub.clone(),
                adb.clone(),
                server.clone(),
                self.scrcpy_path.clone(),
                serial.to_string(),
                launch,
                virtual_spec.clone(),
            )
        };
        let mut started = capture(launch.clone()).await;
        if launch.h265 {
            let why = match started {
                Ok(mut tried) => {
                    if tried.shows_a_picture(H265_FIRST_PICTURE).await {
                        started = Ok(tried);
                        None
                    } else {
                        tried.discard(&adb, serial).await;
                        self.video_hub.clear_cache(serial).await;
                        started = Err("no H.265 picture came".to_string());
                        Some("no H.265 picture came".to_string())
                    }
                }
                Err(why) => {
                    started = Err(why.clone());
                    Some(why)
                }
            };
            if let Some(why) = why {
                warn!(serial, %why, "H.265 did not work; trying H.264");
                launch.h265 = false;
                started = capture(launch.clone()).await;
                // Only when H.264 does work was the codec the problem.
                if started.is_ok() {
                    self.no_h265.lock().unwrap_or_else(|e| e.into_inner()).insert(serial.to_string());
                    about_codec = Some("this phone could not stream H.265: using H.264");
                }
            }
        }
        match started {
            Ok(capture) => {
                if let Ok(mut failed) = self.start_failed.lock() {
                    failed.remove(serial);
                }
                let (pump, server_child, port, server_log, control) = capture.into_parts();
                let mut note = format!("scrcpy-server raw {} + control socket for touch", if launch.h265 { "H265" } else { "H264" });
                if let Some(about) = about_codec {
                    note.push_str(&format!(" | {about}"));
                }
                if prefs.screen_off && !is_virtual {
                    match control.set_display_power(false).await {
                        Ok(()) => note.push_str(" | screen off"),
                        Err(e) => note.push_str(&format!(" | screen off failed: {e}")),
                    }
                }
                self.watch_clipboard(serial, control.clone());
                // Publish the picture and the control socket before audio.
                // A failed audio server must not hold touch or the H264 pipe.
                let info = self
                    .install_live_scrcpy(
                        serial,
                        pump,
                        server_child,
                        port,
                        server_log,
                        control,
                        note,
                    )
                    .await;
                info!(serial, "scrcpy session streaming (real H264 pipe)");
                if prefs.audio && !is_virtual {
                    let _ = self.start_audio_if_needed(serial).await;
                }
                self.get_session(serial).await.unwrap_or(info)
            }
            Err(e) => {
                warn!(serial, error = %e, "scrcpy raw capture failed");
                if let Ok(mut failed) = self.start_failed.lock() {
                    failed.insert(serial.to_string());
                }
                self.set_status(
                    serial,
                    StreamState::Error,
                    format!("scrcpy raw H264 failed: {e}"),
                )
                .await
            }
        }
    }

    async fn start_scrcpy_fixture(&self, serial: &str) -> SessionStatus {
        self.set_status(
            serial,
            StreamState::Starting,
            "starting scrcpy fixture mock (ADBOARD_SCRCPY_FIXTURE)".into(),
        )
        .await;
        let pump = start_scrcpy_fixture_pump(self.video_hub.clone(), serial.to_string()).await;
        let mut guard = self.sessions.write().await;
        let live = guard
            .entry(serial.to_string())
            .or_insert_with(|| LiveSession {
                info: SessionStatus {
                    serial: serial.to_string(),
                    stream: StreamState::Idle,
                    note: String::new(),
                    backend: "scrcpy".into(),
                },
                child: None,
                video: None,
                forward_port: None,
                server_log: None,
                control: None,
                audio_child: None,
                audio_port: None,
            });
        live.video = Some(pump);
        live.info.stream = StreamState::Streaming;
        live.info.note = "scrcpy fixture mock → WS annex-B (no USB device)".into();
        live.info.backend = "scrcpy".into();
        let info = live.info.clone();
        drop(guard);
        self.publish_video_status(&info).await;
        info
    }

    async fn start_testpattern(&self, serial: &str) -> SessionStatus {
        self.set_status(
            serial,
            StreamState::Starting,
            "starting synthetic H264 test pattern".into(),
        )
        .await;

        match start_testpattern_pump(self.video_hub.clone(), serial.to_string()).await {
            Ok(pump) => {
                let note = if pump.is_live_ffmpeg() {
                    "synthetic H264 via live ffmpeg testsrc → WS annex-B"
                } else {
                    "synthetic H264 via embedded fixture loop → WS annex-B"
                };
                let mut guard = self.sessions.write().await;
                let live = guard
                    .entry(serial.to_string())
                    .or_insert_with(|| LiveSession {
                        info: SessionStatus {
                            serial: serial.to_string(),
                            stream: StreamState::Idle,
                            note: String::new(),
                            backend: "testpattern".into(),
                        },
                        child: None,
                        video: None,
                        forward_port: None,
                        server_log: None,
                        control: None,
                        audio_child: None,
                        audio_port: None,
                    });
                live.video = Some(pump);
                live.info.stream = StreamState::Streaming;
                live.info.note = note.into();
                live.info.backend = "testpattern".into();
                info!(serial, "testpattern session streaming");
                let info = live.info.clone();
                drop(guard);
                self.publish_video_status(&info).await;
                info
            }
            Err(e) => {
                warn!(serial, error = %e, "testpattern start failed");
                self.set_status(
                    serial,
                    StreamState::Error,
                    format!("testpattern failed: {e}"),
                )
                .await
            }
        }
    }

    pub async fn stop(&self, serial: &str) -> SessionStatus {
        self.stop_producers(serial).await;
        let note = if should_use_testpattern(self.video_source, self.scrcpy_ready()) {
            "session stopped (testpattern idle)".into()
        } else if self.scrcpy_ready() || self.scrcpy_path.is_some() {
            "session stopped".into()
        } else {
            self.stub_note()
        };
        self.set_status(serial, StreamState::Idle, note).await
    }

    pub async fn restart(&self, serial: &str) -> SessionStatus {
        let _ = self.stop(serial).await;
        self.start(serial).await
    }

    async fn stop_producers(&self, serial: &str) {
        let (child, video, forward_port, control, audio_child, audio_port) = {
            let mut guard = self.sessions.write().await;
            if let Some(live) = guard.get_mut(serial) {
                (
                    live.child.take(),
                    live.video.take(),
                    live.forward_port.take(),
                    live.control.take(),
                    live.audio_child.take(),
                    live.audio_port.take(),
                )
            } else {
                (None, None, None, None, None, None)
            }
        };
        drop(control);
        if let Some(video) = video {
            video.stop().await;
        }
        // Whatever the stopped stream left cached belongs to it, not to the one that starts next.
        self.video_hub.clear_cache(serial).await;
        if let Ok(mut gate) = self.reset_gate.lock() {
            gate.forget(serial);
        }
        if let Some(mut child) = child {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(mut child) = audio_child {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(adb) = self.adb_path.as_ref() {
            if let Some(port) = forward_port {
                cleanup_forward(adb, serial, port).await;
            }
            if let Some(port) = audio_port {
                cleanup_forward(adb, serial, port).await;
            }
        }
    }

    fn watch_clipboard(&self, serial: &str, control: ControlSender) {
        let mut rx = control.clipboard_receiver();
        let tx = self.clipboard_tx.clone();
        let serial = serial.to_string();
        tokio::spawn(async move {
            rx.borrow_and_update();
            loop {
                if rx.changed().await.is_err() {
                    break;
                }
                let text = rx.borrow().1.clone();
                let _ = tx.send((serial.clone(), text));
            }
        });
    }

    pub fn parse_quality(quality: &str) -> Result<&'static str, String> {
        match quality {
            "low" => Ok("low"),
            "balanced" => Ok("balanced"),
            "high" => Ok("high"),
            "original" => Ok("original"),
            "custom" => Ok("custom"),
            _ => Err("quality must be low, balanced, high, original, or custom".into()),
        }
    }

    /// Store prefs. Quality restarts the video server. Audio starts or stops beside it.
    /// Screen power is a control message.
    pub async fn apply_options(
        &self,
        incoming: ScrcpyPrefs,
        serials: &[String],
    ) -> Result<OptionsApplied, String> {
        let quality = Self::parse_quality(&incoming.quality)?.to_string();
        let custom = quality == "custom";
        let (max_size, video_bit_rate, max_fps) = if custom {
            let (size, rate, fps) = crate::scrcpy_video::clamp_custom(
                incoming.max_size,
                incoming.video_bit_rate,
                incoming.max_fps,
            );
            (Some(size), rate, fps)
        } else {
            (None, None, None)
        };
        let codec = ScrcpyPrefs::parse_codec(&incoming.codec)?;
        let next = ScrcpyPrefs {
            codec,
            quality,
            audio: incoming.audio,
            screen_off: incoming.screen_off,
            max_size,
            video_bit_rate,
            max_fps,
        };
        let prev = self.prefs.read().await.clone();
        let quality_changed = prev.quality != next.quality
            || prev.max_size != next.max_size
            || prev.video_bit_rate != next.video_bit_rate
            || prev.max_fps != next.max_fps
            || prev.codec != next.codec;
        if prev.codec != next.codec {
            self.no_h265.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        let audio_changed = prev.audio != next.audio;
        let screen_changed = prev.screen_off != next.screen_off;
        *self.prefs.write().await = next.clone();

        let mut restarted = Vec::new();
        let mut power = Vec::new();
        if quality_changed {
            for serial in serials {
                let streaming = self.get_session(serial).await.is_some_and(|s| {
                    matches!(s.stream, StreamState::Streaming | StreamState::Starting)
                });
                if streaming {
                    let _ = self.restart(serial).await;
                    restarted.push(serial.clone());
                }
            }
        } else {
            // Audio must not tear down the H264 server. A second capture is what
            // made the picture glitch, and a reload used to restart it again and
            // drop the Opus process. A dead audio child is started again here.
            for serial in serials {
                if next.audio {
                    let _ = self.start_audio_if_needed(serial).await;
                } else if audio_changed {
                    self.stop_audio_only(serial).await;
                }
            }
            if screen_changed {
                let on = !next.screen_off;
                for serial in serials {
                    power.push((serial.clone(), self.set_display_power(serial, on).await));
                }
            }
        }
        Ok(OptionsApplied { restarted, power })
    }

    /// Start Opus if the video session is up and no audio server is still running.
    /// The audio start/stop gate of one phone. Phones used to share a single
    /// gate, so one stuck adb forward stopped audio for every phone.
    fn audio_gate(&self, serial: &str) -> Arc<Mutex<()>> {
        self.audio_gates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(serial.to_string())
            .or_default()
            .clone()
    }

    async fn start_audio_if_needed(&self, serial: &str) -> Result<(), String> {
        let gate = self.audio_gate(serial);
        let _gate = gate.lock().await;
        if !self.prefs.read().await.audio {
            return Ok(());
        }
        let streaming = self.get_session(serial).await.is_some_and(|s| {
            matches!(s.stream, StreamState::Streaming | StreamState::Starting)
        });
        if !streaming {
            return Ok(());
        }
        let dead_port = {
            let mut guard = self.sessions.write().await;
            let Some(live) = guard.get_mut(serial) else {
                return Ok(());
            };
            if let Some(child) = live.audio_child.as_mut() {
                match child.try_wait() {
                    Ok(None) => return Ok(()),
                    Ok(Some(_)) | Err(_) => {
                        live.audio_child = None;
                        live.audio_port.take()
                    }
                }
            } else {
                None
            }
        };
        if let (Some(adb), Some(port)) = (self.adb_path.as_ref(), dead_port) {
            cleanup_forward(adb, serial, port).await;
        }
        let (Some(adb), Some(server)) = (self.adb_path.clone(), self.scrcpy_server.clone()) else {
            let note = "Audio forwarding needs scrcpy-server and ADB.";
            self.audio_hub
                .publish_status(opus_frame(serial, StreamState::Error, note))
                .await;
            return Err(note.into());
        };
        self.audio_hub
            .publish_status(opus_frame(
                serial,
                StreamState::Starting,
                "Starting the Opus stream.",
            ))
            .await;
        let audio = start_scrcpy_audio_capture(
            self.audio_hub.clone(),
            &adb,
            &server,
            self.scrcpy_path.as_deref(),
            serial,
        )
        .await;
        self.finish_audio(serial, audio).await;
        Ok(())
    }

    async fn stop_audio_only(&self, serial: &str) {
        let gate = self.audio_gate(serial);
        let _gate = gate.lock().await;
        let (child, port) = {
            let mut guard = self.sessions.write().await;
            let Some(live) = guard.get_mut(serial) else {
                return;
            };
            (live.audio_child.take(), live.audio_port.take())
        };
        if let Some(mut child) = child {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let (Some(adb), Some(port)) = (self.adb_path.as_ref(), port) {
            cleanup_forward(adb, serial, port).await;
        }
        self.audio_hub
            .publish_status(opus_frame(
                serial,
                StreamState::Idle,
                "Audio forwarding is off.",
            ))
            .await;
    }

    /// Ask the phone's encoder for a fresh keyframe. At most one reset per phone is outstanding: asks while it
    /// waits for its keyframe are merged into it (see `reset_gate`), and its watch (`watch_reset`) decides when
    /// it has been answered, retried or has failed.
    ///
    /// Returns at once, also for a stream that has not produced its first frame. A reset that reaches
    /// scrcpy-server before its capture runs throws a NullPointerException in the server's control thread
    /// (`CaptureControl.reset` on null) and kills the stream, so for a new stream the request is only
    /// answered by the first frame (a keyframe anyway), and sent after a grace period if none comes (a still
    /// or dark screen sends nothing).
    ///
    /// `Ok` means the request was taken (sent, scheduled or merged), never that the encoder recovered: only a
    /// keyframe seen afterwards says that, and the watch logs it (`keyframe answered the reset`).
    pub async fn reset_video(self: &Arc<Self>, serial: &str) -> Result<(), String> {
        self.reset_video_for(serial, "unspecified").await
    }

    /// `reset_video`, saying who asks (`connect`, `lag`, `stall`, `decode-backlog`, `manual`, ...): the log names
    /// the askers merged into each reset, and the storm brake names them too.
    pub async fn reset_video_for(self: &Arc<Self>, serial: &str, reason: &str) -> Result<(), String> {
        if let Some(link) = self.ios.get().and_then(|m| m.handle(serial)).and_then(|h| h.native.lock().ok().and_then(|n| n.clone())) {
            // An iPhone on the native backend: ffmpeg writes a keyframe every second; the phone's own encoder
            // is asked as well, so the next converted picture is a clean one.
            return link.control.send(crate::ios::native::session::Command::Keyframe);
        }
        let Some(sender) = self.control_sender(serial).await else {
            return Err("scrcpy control is not connected".into());
        };
        if !self.video_hub.has_keyframe(serial).await {
            self.watch_for_first_frame(serial, sender);
            return Ok(());
        }
        let keyframes = self.video_hub.keyframe_count(serial).await;
        let now = std::time::Instant::now();
        let (plan, answer, storm) = match self.reset_gate.lock() {
            Ok(mut gate) => {
                let (plan, answer) = gate.request(serial, now, keyframes, reason);
                (plan, answer, gate.brake_report(serial, now))
            }
            Err(_) => return Err("keyframe gate unavailable".into()),
        };
        if let Some(answer) = answer {
            log_answer(serial, &answer);
        }
        if let Some(report) = storm {
            warn!(serial, "keyframe request storm: {report}");
        }
        match plan {
            reset_gate::ResetPlan::Send { generation } => {
                info!(serial, reason, keyframes_before = keyframes, "keyframe reset sent");
                let sent = sender.reset_video().await;
                // Watched even if the write failed: its deadline then retries, and escalates if the phone's
                // control socket stays gone, instead of leaving the reset outstanding for good.
                self.watch_reset(serial, sender, generation, keyframes);
                sent
            }
            reset_gate::ResetPlan::Merged => {
                debug!(serial, reason, "keyframe request merged into the reset already on its way");
                Ok(())
            }
            reset_gate::ResetPlan::After(delay) => {
                let me = self.clone();
                let serial = serial.to_string();
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let keyframes = me.video_hub.keyframe_count(&serial).await;
                    let generation = me.reset_gate.lock().ok().and_then(|mut gate| gate.begin_delayed(&serial, std::time::Instant::now(), keyframes));
                    if let Some(generation) = generation {
                        info!(serial = %serial, keyframes_before = keyframes, delayed_ms = delay.as_millis() as u64, "keyframe reset sent");
                        let _ = sender.reset_video().await;
                        me.watch_reset(&serial, sender, generation, keyframes);
                    }
                });
                Ok(())
            }
        }
    }

    /// Follow one outstanding reset until a keyframe answers it or its deadline passes. A missed deadline
    /// sends the reset once more; a second one restarts the phone's stream (spaced out by the gate).
    fn watch_reset(self: &Arc<Self>, serial: &str, sender: ControlSender, generation: u64, keyframes: u64) {
        let me = self.clone();
        let serial = serial.to_string();
        tokio::spawn(async move {
            let deadline = me.reset_gate.lock().map(|gate| gate.deadline()).unwrap_or(reset_gate::DEFAULT_DEADLINE);
            let mut generation = generation;
            let mut base = keyframes;
            let mut sent_at = std::time::Instant::now();
            loop {
                tokio::time::sleep(RESET_WATCH_POLL).await;
                let now = std::time::Instant::now();
                let seen = me.video_hub.keyframe_count(&serial).await;
                if seen > base {
                    let answer = me.reset_gate.lock().ok().and_then(|mut gate| gate.answered(&serial, now, seen));
                    if let Some(answer) = answer {
                        log_answer(&serial, &answer);
                    }
                    return;
                }
                if now.saturating_duration_since(sent_at) < deadline {
                    let current = me.reset_gate.lock().map(|gate| gate.is_outstanding(&serial, generation)).unwrap_or(false);
                    if !current {
                        return; // the stream was stopped or restarted meanwhile
                    }
                    continue;
                }
                let expiry = match me.reset_gate.lock() {
                    Ok(mut gate) => gate.expired(&serial, now, seen, generation),
                    Err(_) => return,
                };
                match expiry {
                    reset_gate::Expiry::Answered(answer) => {
                        log_answer(&serial, &answer);
                        return;
                    }
                    reset_gate::Expiry::Stale => return,
                    reset_gate::Expiry::Retry { generation: next, attempt } => {
                        warn!(serial = %serial, attempt, deadline_ms = deadline.as_millis() as u64, keyframes = seen, "no keyframe within the reset deadline; sending the reset once more");
                        let _ = sender.reset_video().await;
                        generation = next;
                        base = seen;
                        sent_at = std::time::Instant::now();
                    }
                    reset_gate::Expiry::Escalate { escalations, reasons } => {
                        warn!(serial = %serial, escalations, deadline_ms = deadline.as_millis() as u64, %reasons, "the encoder answered none of the resets: restarting the phone's stream");
                        let _ = me.restart(&serial).await;
                        crate::quiet_cycle::note_connected(&serial);
                        return;
                    }
                    reset_gate::Expiry::GiveUp { retry_in } => {
                        warn!(serial = %serial, retry_in_secs = retry_in.as_secs(), "the encoder answered none of the resets; its stream was restarted recently, so it is left until the next ask");
                        return;
                    }
                }
            }
        });
    }

    /// Reset counters of one phone (heartbeat and diagnostics).
    pub fn reset_stats(&self, serial: &str) -> ResetStats {
        self.reset_gate.lock().map(|gate| gate.stats(serial)).unwrap_or_default()
    }

    /// One watcher per phone: if its new stream shows no frame within the grace period, ask for one. The ask
    /// goes through the gate like any other, so it is merged into a reset already on its way and counts toward
    /// the brake.
    fn watch_for_first_frame(self: &Arc<Self>, serial: &str, sender: ControlSender) {
        let first_watch = self
            .first_frame_watch
            .lock()
            .map(|mut watching| watching.insert(serial.to_string()))
            .unwrap_or(false);
        if !first_watch {
            return;
        }
        let me = self.clone();
        let serial = serial.to_string();
        let grace = std::time::Duration::from_millis(self.first_frame_grace_ms.load(std::sync::atomic::Ordering::Relaxed));
        // Counted, not watched: a viewer of its own would have an H.265 stream converted for nobody.
        tokio::spawn(async move {
            let before = me.video_hub.source_stats(&serial).await.frames;
            let got_one = tokio::time::timeout(grace, async {
                while me.video_hub.source_stats(&serial).await.frames == before {
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                }
            })
            .await
            .is_ok();
            if let Ok(mut watching) = me.first_frame_watch.lock() {
                watching.remove(&serial);
            }
            if !got_one && !me.video_hub.has_keyframe(&serial).await {
                // The capture is running by now: a reset is safe, and makes the encoder produce a frame.
                let keyframes = me.video_hub.keyframe_count(&serial).await;
                let generation = me.reset_gate.lock().ok().and_then(|mut gate| gate.first_frame(&serial, std::time::Instant::now(), keyframes));
                if let Some(generation) = generation {
                    info!(serial = %serial, keyframes_before = keyframes, grace_ms = grace.as_millis() as u64, "keyframe reset sent (no first frame)");
                    let _ = sender.reset_video().await;
                    me.watch_reset(&serial, sender, generation, keyframes);
                }
            }
        });
    }

    pub async fn set_display_power(&self, serial: &str, on: bool) -> Result<(), String> {
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return Err("scrcpy control is not connected".into());
        };
        sender.set_display_power(on).await
    }

    pub async fn rotate_device(&self, serial: &str) -> Result<(), String> {
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return Err("live screen is not running for this phone".into());
        };
        sender.rotate_device().await
    }

    pub async fn set_clipboard(&self, serial: &str, text: &str, paste: bool) -> Result<(), String> {
        if text.len() > 256 * 1024 {
            return Err("clipboard text is too long".into());
        }
        if let Some(ios) = self.ios_for(serial) {
            // An iPhone has no shared clipboard here: a paste is typed instead.
            return if paste { ios.type_text(serial, text).await } else { Err("the clipboard cannot be set on an iPhone".into()) };
        }
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return Err("scrcpy control is not connected".into());
        };
        sender.set_clipboard(text, paste).await
    }

    pub async fn inject_text(&self, serial: &str, text: &str) -> Result<(), String> {
        self.video_hub.note_input(serial).await;
        if let Some(ios) = self.ios_for(serial) {
            return ios.type_text(serial, text).await;
        }
        let sender = self.control_sender(serial).await;
        let Some(sender) = sender else {
            return Err("scrcpy control is not connected".into());
        };
        sender.inject_text(text).await
    }

    pub async fn inject_keycode(
        &self,
        serial: &str,
        action: u8,
        keycode: u32,
        repeat: u32,
        metastate: u32,
    ) -> Result<(), String> {
        if action == 0 {
            self.video_hub.note_input(serial).await;
        }
        if let Some(ios) = self.ios_for(serial) {
            return ios.key(serial, action, keycode).await;
        }
        let sender = self.control_sender(serial).await;
        let Some(sender) = sender else {
            return Err("scrcpy control is not connected".into());
        };
        sender
            .inject_keycode(action, keycode, repeat, metastate)
            .await
    }

    async fn control_sender(&self, serial: &str) -> Option<ControlSender> {
        let guard = self.sessions.read().await;
        guard.get(serial).and_then(|live| live.control.clone())
    }

    pub async fn pull_clipboard(&self, serial: &str) -> Result<String, String> {
        if self.ios_for(serial).is_some() {
            return Err("the clipboard cannot be read from an iPhone".into());
        }
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return Err("scrcpy control is not connected".into());
        };
        sender.pull_clipboard().await
    }

    pub async fn audio_status(&self, serial: &str) -> AudioStatusFrame {
        if let Some(frame) = self.audio_hub.last_status(serial).await {
            return frame;
        }
        let prefs = self.prefs.read().await.clone();
        if !prefs.audio {
            return opus_frame(serial, StreamState::Idle, "Audio forwarding is off.");
        }
        if self.scrcpy_ready() {
            opus_frame(serial, StreamState::Starting, "Starting the Opus stream.")
        } else {
            opus_frame(
                serial,
                StreamState::Error,
                "Audio forwarding needs scrcpy-server and ADB. This session has no device audio.",
            )
        }
    }

    async fn install_live_scrcpy(
        &self,
        serial: &str,
        pump: VideoPump,
        server_child: Child,
        port: u16,
        server_log: ServerLog,
        control: ControlSender,
        note: String,
    ) -> SessionStatus {
        let mut guard = self.sessions.write().await;
        let live = guard
            .entry(serial.to_string())
            .or_insert_with(|| LiveSession {
                info: SessionStatus {
                    serial: serial.to_string(),
                    stream: StreamState::Starting,
                    note: String::new(),
                    backend: "scrcpy".into(),
                },
                child: None,
                video: None,
                forward_port: None,
                server_log: None,
                control: None,
                audio_child: None,
                audio_port: None,
            });
        live.video = Some(pump);
        live.child = Some(server_child);
        live.forward_port = Some(port);
        live.server_log = Some(server_log);
        live.control = Some(control);
        live.info.stream = StreamState::Streaming;
        live.info.note = note;
        live.info.backend = "scrcpy".into();
        let info = live.info.clone();
        drop(guard);
        self.publish_video_status(&info).await;
        info
    }

    async fn finish_audio(&self, serial: &str, audio: Result<AudioCapture, String>) {
        match audio {
            Ok(audio) => {
                let mut orphan = None;
                let info = {
                    let mut guard = self.sessions.write().await;
                    if let Some(live) = guard.get_mut(serial) {
                        live.audio_child = Some(audio.child);
                        live.audio_port = Some(audio.local_port);
                        live.info.note.push_str(" | audio opus");
                        Some(live.info.clone())
                    } else {
                        orphan = Some(audio.child);
                        None
                    }
                };
                if let Some(mut child) = orphan {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                }
                if let Some(info) = info {
                    self.publish_video_status(&info).await;
                }
            }
            Err(error) => {
                let shown = clip_note(&error);
                let info = {
                    let mut guard = self.sessions.write().await;
                    guard.get_mut(serial).map(|live| {
                        live.info.note.push_str(" | audio failed");
                        live.info.clone()
                    })
                };
                self.audio_hub
                    .publish_status(opus_frame(serial, StreamState::Error, shown))
                    .await;
                if let Some(info) = info {
                    self.publish_video_status(&info).await;
                }
            }
        }
    }

    async fn set_status(&self, serial: &str, stream: StreamState, note: String) -> SessionStatus {
        let mut guard = self.sessions.write().await;
        let backend: String = if crate::ios::is_ios_serial(serial) && self.ios.get().is_some_and(|m| m.handle(serial).is_some()) {
            if self.ios.get().is_some_and(|m| m.backend_of(serial) == Some(crate::ios::manager::Backend::Native)) { "ios-native".into() } else { "ios-mjpeg".into() }
        } else {
            self.backend_label().into()
        };
        let entry = guard
            .entry(serial.to_string())
            .or_insert_with(|| LiveSession {
                info: SessionStatus {
                    serial: serial.to_string(),
                    stream: StreamState::Idle,
                    note: String::new(),
                    backend: backend.clone(),
                },
                child: None,
                video: None,
                forward_port: None,
                server_log: None,
                control: None,
                audio_child: None,
                audio_port: None,
            });
        entry.info.stream = stream;
        entry.info.note = note;
        // Keep backend truthful for an active pump.
        if entry.video.is_none() {
            entry.info.backend = backend;
        }
        let info = entry.info.clone();
        drop(guard);
        self.publish_video_status(&info).await;
        info
    }

    async fn publish_video_status(&self, session: &SessionStatus) {
        for lane in [Lane::H264, Lane::Hevc] {
            let frame = self.enrich_video_status(session, lane).await;
            self.video_hub.publish_status_on(&session.serial, lane, frame).await;
        }
    }

    pub async fn inject_tap(&self, serial: &str, tap: &MappedTap) -> InjectResult {
        self.video_hub.note_input(serial).await;
        let _ = self.ensure_session(serial).await;
        if let Some(ios) = self.ios_for(serial) {
            let (w, h) = (f64::from(tap.width.max(1)), f64::from(tap.height.max(1)));
            return Self::ios_result(ios.tap(serial, f64::from(tap.x) / w, f64::from(tap.y) / h).await);
        }

        let Some(adb) = self.adb_path.clone() else {
            info!(
                serial,
                device_id = %tap.device_id,
                x = tap.x,
                y = tap.y,
                "[stub-inject] tap (no ADB — not sent to device)"
            );
            return InjectResult {
                status: InjectStatus::Stub,
                detail: Some("no ADB — mock fleet stub inject".into()),
            };
        };

        let args = if virtual_display::parse_display_key(serial).is_some() {
            let rest = ["tap".to_string(), tap.x.to_string(), tap.y.to_string()];
            match self.virtual_input_args(serial, &rest).await {
                Ok(args) => args,
                Err(e) => {
                    return InjectResult {
                        status: InjectStatus::Error,
                        detail: Some(e),
                    }
                }
            }
        } else {
            adb_tap_args(serial, tap.x, tap.y)
        };
        match run_adb(&adb, &args).await {
            Ok(()) => {
                info!(serial, x = tap.x, y = tap.y, "[adb-inject] tap ok");
                InjectResult {
                    status: InjectStatus::Ok,
                    detail: None,
                }
            }
            Err(e) => {
                warn!(serial, error = %e, "[adb-inject] tap failed");
                InjectResult {
                    status: InjectStatus::Error,
                    detail: Some(e),
                }
            }
        }
    }

    /// Encoded picture size from the live pump. Zero until an SPS or a known source size exists.
    pub async fn video_display_size(&self, serial: &str) -> Option<(u32, u32)> {
        let guard = self.sessions.read().await;
        let pump = guard.get(serial)?.video.as_ref()?;
        let width = pump.display_width();
        let height = pump.display_height();
        if width == 0 || height == 0 {
            None
        } else {
            Some((width, height))
        }
    }

    /// Map a 0–1 point into the encoded video size and send one scrcpy touch.
    pub async fn inject_normalized(
        &self,
        serial: &str,
        phase: PointerPhase,
        x: f64,
        y: f64,
    ) -> InjectResult {
        if let Some(ios) = self.ios_for(serial) {
            // An iPhone takes the point as it is, so this also works before its picture is up.
            if matches!(phase, PointerPhase::Down | PointerPhase::Up) {
                self.video_hub.note_input(serial).await;
            }
            return Self::ios_result(ios.pointer(serial, phase, x, y).await);
        }
        let Some((width, height)) = self.video_display_size(serial).await else {
            return InjectResult {
                status: InjectStatus::Error,
                detail: Some("video size unknown — wait for the picture".into()),
            };
        };
        let px = (x.clamp(0.0, 1.0) * f64::from(width.saturating_sub(1))).round() as u32;
        let py = (y.clamp(0.0, 1.0) * f64::from(height.saturating_sub(1))).round() as u32;
        self.inject_pointer(serial, phase, PointerTool::Finger, px, py, width, height)
            .await
    }

    /// Write one scrcpy touch message. `width`/`height` are the encoded video size.
    pub async fn inject_pointer(
        &self,
        serial: &str,
        phase: PointerPhase,
        tool: PointerTool,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> InjectResult {
        if matches!(phase, PointerPhase::Down | PointerPhase::Up) {
            self.video_hub.note_input(serial).await;
        }
        if let Some(ios) = self.ios_for(serial) {
            let nx = f64::from(x) / f64::from(width.saturating_sub(1).max(1));
            let ny = f64::from(y) / f64::from(height.saturating_sub(1).max(1));
            return Self::ios_result(ios.pointer(serial, phase, nx, ny).await);
        }
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return InjectResult {
                status: InjectStatus::Error,
                detail: Some("scrcpy control is not connected".into()),
            };
        };
        match sender.touch(phase, tool, x, y, width, height).await {
            Ok(()) => {
                if matches!(
                    phase,
                    PointerPhase::Hover | PointerPhase::Leave | PointerPhase::Move
                ) {
                    debug!(serial, ?phase, ?tool, x, y, "[scrcpy-control] pointer");
                } else {
                    info!(serial, ?phase, ?tool, x, y, width, height, "[scrcpy-control] pointer");
                }
                InjectResult {
                    status: InjectStatus::Ok,
                    detail: Some("scrcpy".into()),
                }
            }
            Err(e) => {
                warn!(serial, error = %e, "[scrcpy-control] touch failed");
                InjectResult {
                    status: InjectStatus::Error,
                    detail: Some(e),
                }
            }
        }
    }

    /// ADB was found. Without it the mock fleet stubs input.
    pub fn adb_available(&self) -> bool {
        self.adb_path.is_some()
    }

    /// The scrcpy control socket is open for this phone.
    pub async fn has_control(&self, serial: &str) -> bool {
        let guard = self.sessions.read().await;
        guard
            .get(serial)
            .map(|live| live.control.is_some())
            .unwrap_or(false)
    }

    /// One finger on slot `slot` (0–9) for multi-touch macros.
    #[allow(clippy::too_many_arguments)]
    pub async fn inject_slot(
        &self,
        serial: &str,
        phase: PointerPhase,
        slot: u8,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> InjectResult {
        if matches!(phase, PointerPhase::Down | PointerPhase::Up) {
            self.video_hub.note_input(serial).await;
        }
        let sender = {
            let guard = self.sessions.read().await;
            guard.get(serial).and_then(|live| live.control.clone())
        };
        let Some(sender) = sender else {
            return InjectResult {
                status: InjectStatus::Error,
                detail: Some("scrcpy control is not connected".into()),
            };
        };
        match sender.touch_slot(phase, slot, x, y, width, height).await {
            Ok(()) => InjectResult {
                status: InjectStatus::Ok,
                detail: Some("scrcpy".into()),
            },
            Err(e) => InjectResult {
                status: InjectStatus::Error,
                detail: Some(e),
            },
        }
    }

    /// `adb shell input swipe X1 Y1 X2 Y2 MS` in device pixels. Plays a
    /// one-finger tap, hold or swipe when the live screen is not running.
    pub async fn adb_swipe(
        &self,
        serial: &str,
        from: (u32, u32),
        to: (u32, u32),
        duration_ms: u32,
    ) -> InjectResult {
        let Some(adb) = self.adb_path.clone() else {
            return InjectResult {
                status: InjectStatus::Stub,
                detail: Some("no ADB — mock fleet stub inject".into()),
            };
        };
        let swipe: Vec<String> = vec![
            "swipe".into(),
            from.0.to_string(),
            from.1.to_string(),
            to.0.to_string(),
            to.1.to_string(),
            duration_ms.max(1).to_string(),
        ];
        let args: Vec<String> = if virtual_display::parse_display_key(serial).is_some() {
            match self.virtual_input_args(serial, &swipe).await {
                Ok(args) => args,
                Err(e) => {
                    return InjectResult {
                        status: InjectStatus::Error,
                        detail: Some(e),
                    }
                }
            }
        } else {
            let mut args: Vec<String> = vec![
                "-s".into(),
                serial.into(),
                "shell".into(),
                "input".into(),
            ];
            args.extend(swipe);
            args
        };
        match run_adb(&adb, &args).await {
            Ok(()) => InjectResult {
                status: InjectStatus::Ok,
                detail: Some("adb input".into()),
            },
            Err(e) => InjectResult {
                status: InjectStatus::Error,
                detail: Some(e),
            },
        }
    }

    /// `adb -s SERIAL install -r PATH`. Missing ADB is an error, not a fake success.
    pub async fn install_apk(&self, serial: &str, apk: &std::path::Path) -> InjectResult {
        let Some(adb) = self.adb_path.clone() else {
            info!(serial, "[adb-install] no ADB — apk not installed");
            return InjectResult {
                status: InjectStatus::Error,
                detail: Some("adb is not available — cannot install APK".into()),
            };
        };

        info!(serial, path = %apk.display(), "[adb-install] adb install -r");
        // An app installs on the phone, whichever of its displays was asked.
        let phone = virtual_display::parse_display_key(serial)
            .map(|(real, _)| real)
            .unwrap_or(serial);
        match install_with_fallback(&adb, phone, apk).await {
            Ok(()) => {
                info!(serial, "[adb-install] ok");
                InjectResult {
                    status: InjectStatus::Ok,
                    detail: None,
                }
            }
            Err(e) => {
                warn!(serial, error = %e, "[adb-install] failed");
                InjectResult {
                    status: InjectStatus::Error,
                    detail: Some(e),
                }
            }
        }
    }

    /// Inject nav via `adb shell input keyevent`.
    pub async fn inject_nav(&self, serial: &str, action: NavActionType) -> InjectResult {
        self.video_hub.note_input(serial).await;
        let _ = self.ensure_session(serial).await;
        if let Some(ios) = self.ios_for(serial) {
            return Self::ios_result(ios.nav(serial, action).await);
        }
        let keycode = nav_keycode(action);

        let Some(adb) = self.adb_path.clone() else {
            info!(
                serial,
                ?action,
                keycode,
                "[stub-inject] nav (no ADB — not sent to device)"
            );
            return InjectResult {
                status: InjectStatus::Stub,
                detail: Some("no ADB — mock fleet stub inject".into()),
            };
        };

        let args = if virtual_display::parse_display_key(serial).is_some() {
            let rest = ["keyevent".to_string(), keycode.to_string()];
            match self.virtual_input_args(serial, &rest).await {
                Ok(args) => args,
                Err(e) => {
                    return InjectResult {
                        status: InjectStatus::Error,
                        detail: Some(e),
                    }
                }
            }
        } else {
            adb_keyevent_args(serial, keycode)
        };
        match run_adb(&adb, &args).await {
            Ok(()) => {
                info!(serial, ?action, keycode, "[adb-inject] nav ok");
                InjectResult {
                    status: InjectStatus::Ok,
                    detail: None,
                }
            }
            Err(e) => {
                warn!(serial, error = %e, "[adb-inject] nav failed");
                InjectResult {
                    status: InjectStatus::Error,
                    detail: Some(e),
                }
            }
        }
    }

    /// Reap exited scrcpy children and flip stream state to error/idle.
    pub async fn reap(&self) -> Vec<SessionStatus> {
        let mut changed = Vec::new();
        let mut finished_video = Vec::new();
        let mut stale_forwards = Vec::new();
        let mut audio_failed: Vec<(String, String)> = Vec::new();
        {
            let mut guard = self.sessions.write().await;
            for live in guard.values_mut() {
                if let Some(ref mut child) = live.child {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            live.child = None;
                            if let Some(port) = live.forward_port.take() {
                                stale_forwards.push((live.info.serial.clone(), port));
                            }
                            live.info.stream = StreamState::Error;
                            live.info.note = session_failure_note(
                                &format!("scrcpy-server process exited ({status})"),
                                live.server_log.as_ref(),
                            );
                            changed.push(live.info.clone());
                        }
                        Ok(None) => {}
                        Err(e) => {
                            live.child = None;
                            if let Some(port) = live.forward_port.take() {
                                stale_forwards.push((live.info.serial.clone(), port));
                            }
                            live.info.stream = StreamState::Error;
                            live.info.note = format!("scrcpy-server wait error: {e}");
                            changed.push(live.info.clone());
                        }
                    }
                }
                if let Some(ref mut audio) = live.audio_child {
                    match audio.try_wait() {
                        Ok(None) => {}
                        Ok(Some(status)) => {
                            let serial = live.info.serial.clone();
                            live.audio_child = None;
                            if let Some(port) = live.audio_port.take() {
                                stale_forwards.push((serial.clone(), port));
                            }
                            audio_failed.push((serial, format!("Audio server exited ({status}).")));
                        }
                        Err(e) => {
                            let serial = live.info.serial.clone();
                            live.audio_child = None;
                            if let Some(port) = live.audio_port.take() {
                                stale_forwards.push((serial.clone(), port));
                            }
                            audio_failed.push((serial, format!("Audio server wait error: {e}")));
                        }
                    }
                }
                if let Some(ref pump) = live.video {
                    if pump.is_finished() {
                        finished_video.push(live.info.serial.clone());
                    }
                }
            }
            for serial in &finished_video {
                if let Some(live) = guard.get_mut(serial) {
                    if let Some(pump) = live.video.take() {
                        drop(pump);
                    }
                    if live.info.stream == StreamState::Streaming {
                        live.info.stream = StreamState::Error;
                        live.info.note = if live.info.backend == "ios-native" {
                            "the iPhone's video ended (it turned, or it was disconnected)".into()
                        } else {
                            session_failure_note("the video stream ended (the scrcpy video socket closed)", live.server_log.as_ref())
                        };
                        changed.push(live.info.clone());
                    }
                }
            }
        }
        if let Some(adb) = self.adb_path.as_ref() {
            for (serial, port) in stale_forwards {
                cleanup_forward(adb, &serial, port).await;
            }
        }
        for serial in &finished_video {
            self.video_hub.clear_cache(serial).await;
        }
        for session in &changed {
            self.publish_video_status(session).await;
        }
        for (serial, note) in audio_failed {
            self.audio_hub
                .publish_status(opus_frame(&serial, StreamState::Error, note))
                .await;
        }
        changed
    }
}

/// Where an iPhone's picture comes from.
enum IosSource {
    Native(Arc<crate::hevc::feed::HevcFeed>),
    Mjpeg(u16),
}

/// How long a phone asked for H.265 has to send its first picture before H.264 is used instead.
const H265_FIRST_PICTURE: std::time::Duration = std::time::Duration::from_secs(8);

/// How often an outstanding reset's watch looks at the keyframe count.
const RESET_WATCH_POLL: std::time::Duration = std::time::Duration::from_millis(50);

fn log_answer(serial: &str, answer: &reset_gate::Answer) {
    info!(
        serial,
        latency_ms = answer.latency.as_millis() as u64,
        attempt = answer.attempt,
        merged = answer.merged,
        reasons = %answer.reasons,
        keyframes_before = answer.keyframes_before,
        "keyframe answered the reset"
    );
}

fn opus_frame(serial: &str, stream: StreamState, note: impl Into<String>) -> AudioStatusFrame {
    AudioStatusFrame {
        serial: serial.into(),
        stream,
        note: note.into(),
        codec: "opus".into(),
        sample_rate: 48_000,
        channels: 2,
        framing: "opus-pts".into(),
        description: None,
    }
}

fn clip_note(message: &str) -> String {
    let line = message.lines().next().unwrap_or(message).trim();
    if line.len() <= 180 {
        line.to_string()
    } else {
        let mut out = line.chars().take(177).collect::<String>();
        out.push_str("...");
        out
    }
}

fn session_failure_note(base: &str, log: Option<&ServerLog>) -> String {
    match log.map(ServerLog::tail).filter(|t| !t.is_empty()) {
        Some(tail) => format!("{base} | {tail}"),
        None => base.to_string(),
    }
}

/// adb's streamed install (the default) fails on some phones with
/// "failed to write; splice failed: EINVAL … Performing Streamed Install".
fn streamed_install_failed(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    ["streamed install", "splice failed", "failed to write", "einval"]
        .iter()
        .any(|needle| e.contains(needle))
}

const DEVICE_STAGED_APK: &str = "/data/local/tmp/adboard-install.apk";

/// `adb install -r`, then `--no-streaming` if the streamed path failed, then
/// push + `pm install` as a last resort.
async fn install_with_fallback(adb: &PathBuf, serial: &str, apk: &std::path::Path) -> Result<(), String> {
    let apk_path = apk.to_string_lossy().to_string();
    let first = match run_adb(adb, &adb_install_args(serial, &apk_path)).await {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    if !streamed_install_failed(&first) {
        return Err(first);
    }
    info!(serial, "[adb-install] streamed install failed — retrying with --no-streaming");
    let no_streaming: Vec<String> = vec![
        "-s".into(),
        serial.into(),
        "install".into(),
        "-r".into(),
        "--no-streaming".into(),
        apk_path.clone(),
    ];
    let second = match run_adb(adb, &no_streaming).await {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    info!(serial, error = %second, "[adb-install] --no-streaming failed — trying push + pm install");
    let push: Vec<String> = vec![
        "-s".into(),
        serial.into(),
        "push".into(),
        apk_path,
        DEVICE_STAGED_APK.into(),
    ];
    run_adb(adb, &push)
        .await
        .map_err(|e| format!("{second} | push fallback failed: {e}"))?;
    let pm: Vec<String> = vec![
        "-s".into(),
        serial.into(),
        "shell".into(),
        "pm".into(),
        "install".into(),
        "-r".into(),
        DEVICE_STAGED_APK.into(),
    ];
    let result = run_adb_output(adb, &pm).await;
    let cleanup: Vec<String> = vec![
        "-s".into(),
        serial.into(),
        "shell".into(),
        "rm".into(),
        "-f".into(),
        DEVICE_STAGED_APK.into(),
    ];
    let _ = run_adb(adb, &cleanup).await;
    match result {
        // pm exits 0 even on failure; the text says "Success" or "Failure [...]".
        Ok(output) if output.contains("Success") => Ok(()),
        Ok(output) => Err(format!("pm install failed: {}", output.trim())),
        Err(error) => Err(format!("pm install failed: {error}")),
    }
}

/// Like `run_adb`, returning stdout + stderr on success.
async fn run_adb_output(adb: &PathBuf, args: &[String]) -> Result<String, String> {
    let output = crate::adb::output_with_limit(adb, args, crate::adb::limit_for(args)).await?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        Ok(text)
    } else {
        Err(format!("adb {} failed ({}): {}", args.join(" "), output.status, text.trim()))
    }
}

async fn run_adb(adb: &PathBuf, args: &[String]) -> Result<(), String> {
    let output = crate::adb::output_with_limit(adb, args, crate::adb::limit_for(args)).await?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!(
            "adb {} failed ({}): {}{}",
            args.join(" "),
            output.status,
            stderr.trim(),
            if stdout.trim().is_empty() {
                String::new()
            } else {
                format!(" | {}", stdout.trim())
            }
        ))
    }
}

/// Resolve scrcpy binary: `SCRCPY_PATH`, vendored tree, then `which scrcpy`.
pub fn scrcpy_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SCRCPY_PATH") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(p) = crate::paths::vendored_scrcpy() {
        return Some(p);
    }
    if let Ok(path) = std::env::var("SCRCPY_SERVER_PATH") {
        let p = PathBuf::from(path);
        if p.is_file() {
            if let Some(cli) = which("scrcpy") {
                return Some(cli);
            }
            // Server-only installs still count as "scrcpy available" for health.
            return None;
        }
    }
    which("scrcpy")
}

fn which(bin: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    })
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod install_fallback_tests;

