//! One iPhone over USB: the CoreDevice tunnel, the screen stream and the touch/keyboard channels.
//!
//! Set-up follows the `screencapture` and `hid` tools of the `idevice` crate (MIT, (c) Jackson Coxson,
//! https://github.com/jkcoxson/idevice): CoreDeviceProxy tunnel over usbmuxd, RSD handshake, an audio stream to
//! open the screen-sharing session and a video stream on the same session id. The phone sends plain RTP/HEVC
//! to a UDP port inside the userspace tunnel. Touch, key and button events are only accepted by the phone while
//! that media stream is open (it holds dtuhidd's authentication gate), so the stream and the input channels
//! live in one session and one task.
//!
//! idevice's futures are not `Send`, so the session runs on its own thread with a current-thread runtime and is
//! driven through channels.

use super::controls::{self, HidSink, LockGate, Orientation, Plan};
use crate::hevc::feed::HevcFeed;
use super::keys;
use idevice::{
    core_device::{
        build_keyframe_request, build_liveness, build_screen_audio_offer, build_screen_video_offer,
        build_start_audio_parameters, build_start_video_parameters,
        hid::{
            ButtonState, IndigoHidClient, TouchscreenContact, UniversalHidServiceClient,
            TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE,
        },
        is_rtcp, CallInfoBlob, DisplayServiceClient, HevcDepacketizer, OrientationServiceClient,
        ReportBlock, RotationDirection, RtpPacket, SenderReport,
    },
    core_device_proxy::CoreDeviceProxy,
    rsd::RsdHandshake,
    tcp::handle::{AdapterHandle, UdpSocketHandle},
    usbmuxd::{UsbmuxdAddr, UsbmuxdConnection},
    IdeviceService, ReadWrite, RsdService,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// What the phone's own controller (Device Hub) sends; the device's larger mask makes the negotiator produce an
/// invalid video configuration.
const CLIENT_SUPPORTED_FEATURES: u64 = 140;
/// The phone's screen.
const MAIN_DISPLAY: i64 = 1;
/// Time for backboardd to match the HID surfaces to the newly authenticated stream.
const HID_SETTLE: Duration = Duration::from_millis(300);
/// Silence on the RTP socket this long (while the screen may well be still) is fine; this long on the tunnel
/// itself, with no RTCP either, means the phone is gone.
const DEAD_AFTER: Duration = Duration::from_secs(20);
const LIVENESS_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    Tunnel,
    /// Installing the Developer Disk Image (first connection only).
    Ddi(String),
    Display,
    Input,
    Streaming,
}

impl Stage {
    pub fn text(&self) -> &'static str {
        match self {
            Stage::Connecting => "Connecting to the iPhone over USB",
            Stage::Tunnel => "Opening the CoreDevice tunnel",
            Stage::Ddi(_) => "Preparing the Developer Disk Image",
            Stage::Display => "Starting the screen stream",
            Stage::Input => "Opening the touch and keyboard channels",
            Stage::Streaming => "Streaming",
        }
    }
}

/// A finger as the page sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contact {
    pub slot: u8,
    pub touching: bool,
    /// 0..=65535 across the screen.
    pub x: u16,
    pub y: u16,
}

pub enum Command {
    /// The complete set of fingers now (a finger that lifted stays in the list once, `touching: false`).
    Touch(Vec<Contact>),
    /// A system control (key or gesture), run to the end before anything else is sent; the answer is a short
    /// description of what was sent, or why it failed.
    Plan(Plan, oneshot::Sender<Result<controls::Report, String>>),
    Key {
        usage: u64,
        down: bool,
    },
    /// Type text (ASCII); other characters are skipped.
    Type(String, oneshot::Sender<usize>),
    /// Ask the phone's encoder for a keyframe.
    Keyframe,
    /// Turn the phone a quarter turn (true: clockwise); the answer says the orientation it ended up in.
    Rotate(bool, oneshot::Sender<Result<String, String>>),
    Stop,
}

#[derive(Clone)]
pub struct Control {
    tx: mpsc::UnboundedSender<Command>,
    feed: Option<Arc<HevcFeed>>,
    /// The orientation the phone last reported after a rotation (0 portrait, 1 upside down, 2 left, 3 right).
    hint: Arc<std::sync::atomic::AtomicU8>,
    lock: LockGate,
}

impl Control {
    pub fn new(tx: mpsc::UnboundedSender<Command>) -> Self {
        Self {
            tx,
            feed: None,
            hint: Arc::default(),
            lock: LockGate::default(),
        }
    }

    pub fn with_feed(mut self, feed: Arc<HevcFeed>) -> Self {
        self.feed = Some(feed);
        self
    }

    pub fn lock_gate(&self) -> &LockGate {
        &self.lock
    }

    /// Remember how the phone said it is turned (the picture alone cannot tell left from right).
    pub fn set_orientation_hint(&self, orientation: Orientation) {
        let v = match orientation {
            Orientation::Portrait => 0,
            Orientation::PortraitUpsideDown => 1,
            Orientation::LandscapeLeft => 2,
            Orientation::LandscapeRight => 3,
        };
        self.hint.store(v, std::sync::atomic::Ordering::Relaxed);
    }

    /// How the screen is turned now: the picture's shape, refined by the last rotation the phone reported.
    pub fn orientation(&self) -> Orientation {
        let hint = match self.hint.load(std::sync::atomic::Ordering::Relaxed) {
            1 => Orientation::PortraitUpsideDown,
            2 => Orientation::LandscapeLeft,
            3 => Orientation::LandscapeRight,
            _ => Orientation::Portrait,
        };
        match self.feed.as_ref().and_then(|f| f.dimensions()) {
            Some((w, h)) => Orientation::from_picture(w, h, hint),
            None => hint,
        }
    }

    pub fn send(&self, command: Command) -> Result<(), String> {
        self.tx
            .send(command)
            .map_err(|_| "the iPhone session has ended".to_string())
    }

    pub fn is_open(&self) -> bool {
        !self.tx.is_closed()
    }
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// `stop()` was called.
    Stopped,
    /// The phone went away or the tunnel broke; the message says what failed.
    Failed(String),
}

pub struct Session {
    pub control: Control,
    pub feed: Arc<HevcFeed>,
    /// Resolves when the session has ended.
    pub ended: oneshot::Receiver<Ended>,
}

impl Session {
    pub fn stop(&self) {
        let _ = self.control.send(Command::Stop);
    }
}

pub type Progress = Arc<dyn Fn(Stage) + Send + Sync>;

/// Ends the picture feed with the session's thread, however that ends.
struct EndOfStream(Arc<HevcFeed>);

impl Drop for EndOfStream {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Start a session for `udid` on its own thread. Returns at once; `progress` reports the stages.
pub fn start(
    udid: String,
    tools: std::path::PathBuf,
    progress: Progress,
) -> Result<Session, String> {
    let feed = HevcFeed::new();
    let (tx, rx) = mpsc::unbounded_channel();
    let (end_tx, end_rx) = oneshot::channel();
    let thread_feed = feed.clone();
    let ends = EndOfStream(feed.clone());
    std::thread::Builder::new()
        .name(format!(
            "ios-native-{}",
            udid.chars().take(8).collect::<String>()
        ))
        .spawn(move || {
            let _ends = ends;
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = end_tx.send(Ended::Failed(format!(
                        "cannot start the iPhone session: {e}"
                    )));
                    return;
                }
            };
            let result = runtime.block_on(run(udid, tools, thread_feed, rx, progress));
            let _ = end_tx.send(result);
        })
        .map_err(|e| format!("cannot start the iPhone session thread: {e}"))?;
    Ok(Session {
        control: Control::new(tx).with_feed(feed.clone()),
        feed,
        ended: end_rx,
    })
}

fn failed(what: &str, e: impl std::fmt::Debug) -> Ended {
    Ended::Failed(format!("{what}: {e:?}"))
}

async fn run(
    udid: String,
    tools: std::path::PathBuf,
    feed: Arc<HevcFeed>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    progress: Progress,
) -> Ended {
    progress(Stage::Connecting);
    let mut mux = match UsbmuxdConnection::default().await {
        Ok(m) => m,
        Err(e) => return failed("cannot reach Apple's USB service (usbmuxd)", e),
    };
    let device = match mux.get_device(&udid).await {
        Ok(d) => d,
        Err(e) => return failed("the iPhone is not connected", e),
    };
    let provider = device.to_provider(UsbmuxdAddr::default(), "ADBoard");

    progress(Stage::Tunnel);
    let proxy = match CoreDeviceProxy::connect(&provider).await {
        Ok(p) => p,
        Err(e) => return failed(
            "cannot open the CoreDevice tunnel (is the iPhone unlocked, trusted and on iOS 27?)",
            e,
        ),
    };
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = match proxy.create_software_tunnel() {
        Ok(a) => a,
        Err(e) => return failed("cannot create the tunnel", e),
    };
    let mut adapter = adapter.to_async_handle();
    let stream = match adapter.connect(rsd_port).await {
        Ok(s) => s,
        Err(e) => return failed("cannot reach the phone's service directory (RSD)", e),
    };
    let mut handshake = match RsdHandshake::new(stream).await {
        Ok(h) => h,
        Err(e) => return failed("the RSD handshake failed", e),
    };

    // The Developer Disk Image (cryptex): installed once per phone. A failure here is not fatal, because the
    // screen service may work without it, but it is named if the screen stream then fails.
    progress(Stage::Ddi("Checking the Developer Disk Image".into()));
    let ddi_note = {
        let report = {
            let progress = progress.clone();
            move |m: String| progress(Stage::Ddi(m))
        };
        match super::ddi::ensure_installed(&mut adapter, &mut handshake, &tools, &report).await {
            Ok(outcome) => {
                tracing::info!(?outcome, "[ios-native] Developer Disk Image ready");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "[ios-native] Developer Disk Image step failed");
                Some(e)
            }
        }
    };

    progress(Stage::Display);
    let mut screen = match start_screen_stream(&mut adapter, &mut handshake).await {
        Ok(s) => s,
        Err(e) => {
            return Ended::Failed(match ddi_note {
                Some(note) => format!("{e}. Also: {note}"),
                None => e,
            })
        }
    };

    progress(Stage::Input);
    tokio::time::sleep(HID_SETTLE).await;
    let mut touch = match UniversalHidServiceClient::connect_rsd(&mut adapter, &mut handshake).await
    {
        Ok(c) => c,
        Err(e) => return failed("the touch service is not available", e),
    };
    let mut indigo = match IndigoHidClient::connect_rsd(&mut adapter, &mut handshake).await {
        Ok(c) => c,
        Err(e) => return failed("the keyboard and button service is not available", e),
    };

    progress(Stage::Streaming);
    let ended = pump(
        &mut screen,
        &feed,
        &mut commands,
        &mut touch,
        &mut indigo,
        &mut adapter,
        &mut handshake,
    )
    .await;
    // Closing the media stream also closes the input gate; tell the phone politely.
    let _ = screen.client.stop_media_stream().await;
    ended
}

struct ScreenStream {
    client: DisplayServiceClient<Box<dyn ReadWrite>>,
    /// Kept bound for the life of the stream: the phone sends audio RTP here.
    _audio_udp: UdpSocketHandle,
    video_udp: UdpSocketHandle,
    our_ssrc: u32,
}

/// Open the screen-sharing session: an audio stream first, then video on the same session id.
async fn start_screen_stream(
    adapter: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) -> Result<ScreenStream, String> {
    let mut client = DisplayServiceClient::connect_rsd(adapter, handshake)
        .await
        .map_err(|e| {
            format!("the phone offers no screen service (needs iOS 27 or later): {e:?}")
        })?;
    let audio_udp = adapter
        .bind_udp(0)
        .await
        .map_err(|e| format!("cannot open the audio port: {e}"))?;
    let video_udp = adapter
        .bind_udp(0)
        .await
        .map_err(|e| format!("cannot open the video port: {e}"))?;
    let receiver_ip = adapter.host_ip().to_string();
    let sender_ip = adapter.peer_ip().to_string();

    let call_info = CallInfoBlob {
        call_id: 0,
        client_version: 1,
        device_type: "Mac17,7".into(),
        framework_version: "2205.3.1".into(),
        os_version: "25F71".into(),
        device_name: None,
        audio_device_uid: None,
    };
    let client_session_id = uuid::Uuid::new_v4();

    let audio_call_id = uuid::Uuid::new_v4().to_string().to_uppercase();
    let audio_offer = build_screen_audio_offer(&audio_call_id, &call_info)
        .map_err(|e| format!("audio offer: {e:?}"))?;
    let audio_params = build_start_audio_parameters(
        &receiver_ip,
        audio_udp.local_port(),
        &sender_ip,
        50000,
        audio_offer,
        CLIENT_SUPPORTED_FEATURES,
        client_session_id,
    );
    client
        .start_media_stream(audio_params)
        .await
        .map_err(|e| screen_error("audio stream", e))?;

    let call_id = uuid::Uuid::new_v4().to_string().to_uppercase();
    let our_ssrc = uuid::Uuid::new_v4().as_u128() as u32;
    let offer = build_screen_video_offer(&call_id, &call_info, our_ssrc)
        .map_err(|e| format!("video offer: {e:?}"))?;
    let params = build_start_video_parameters(
        &receiver_ip,
        video_udp.local_port(),
        &sender_ip,
        50001,
        offer,
        CLIENT_SUPPORTED_FEATURES,
        MAIN_DISPLAY,
        client_session_id,
    );
    client
        .start_media_stream(params)
        .await
        .map_err(|e| screen_error("video stream", e))?;
    Ok(ScreenStream {
        client,
        _audio_udp: audio_udp,
        video_udp,
        our_ssrc,
    })
}

fn screen_error(what: &str, e: idevice::IdeviceError) -> String {
    let text = format!("{e:?}");
    if text.contains("9022") {
        format!("the {what} was refused: the iPhone is busy with another screen session (close other screen-sharing apps, or reboot the phone)")
    } else {
        format!("the {what} could not start: {text}")
    }
}

/// The main loop: RTP in (to the feed), RTCP liveness out, commands to the touch and keyboard channels.
async fn pump(
    screen: &mut ScreenStream,
    feed: &Arc<HevcFeed>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    touch: &mut UniversalHidServiceClient<Box<dyn ReadWrite>>,
    indigo: &mut IndigoHidClient<Box<dyn ReadWrite>>,
    adapter: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
) -> Ended {
    let mut fingers: BTreeMap<u8, Contact> = BTreeMap::new();
    let ended = pump_loop(
        screen,
        feed,
        commands,
        touch,
        indigo,
        adapter,
        handshake,
        &mut fingers,
    )
    .await;
    // Whatever way the loop ended, no finger is left on the glass.
    let lifted: Vec<Contact> = fingers
        .values()
        .filter(|c| c.touching)
        .map(|c| Contact {
            touching: false,
            ..*c
        })
        .collect();
    if !lifted.is_empty() {
        let _ = send_touch(touch, &mut fingers, &lifted).await;
    }
    ended
}

#[allow(clippy::too_many_arguments)]
async fn pump_loop(
    screen: &mut ScreenStream,
    feed: &Arc<HevcFeed>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    touch: &mut UniversalHidServiceClient<Box<dyn ReadWrite>>,
    indigo: &mut IndigoHidClient<Box<dyn ReadWrite>>,
    adapter: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    fingers: &mut BTreeMap<u8, Contact>,
) -> Ended {
    let mut depacketizer = HevcDepacketizer::new();
    let mut media_ssrc: Option<u32> = None;
    let mut peer_port: Option<u16> = None;
    let mut highest_seq: u32 = 0;
    let mut fir_seq: u8 = 0;
    let mut last_seen = tokio::time::Instant::now();
    let mut liveness = tokio::time::interval(LIVENESS_EVERY);
    liveness.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let cname = "adboard";

    loop {
        tokio::select! {
            datagram = screen.video_udp.recv() => {
                let dg = match datagram {
                    Ok(dg) => dg,
                    Err(e) => return failed("the screen stream ended", e),
                };
                last_seen = tokio::time::Instant::now();
                peer_port = Some(dg.source_port);
                if is_rtcp(&dg.data) {
                    if let Some(sr) = SenderReport::parse_first(&dg.data) {
                        media_ssrc = Some(sr.ssrc);
                    }
                } else if let Some(pkt) = RtpPacket::parse(&dg.data) {
                    media_ssrc = Some(pkt.ssrc);
                    highest_seq = highest_seq.max(u32::from(pkt.sequence_number));
                    depacketizer.push(pkt.sequence_number, pkt.timestamp, pkt.payload);
                    let out = depacketizer.take_output();
                    if !out.is_empty() {
                        feed.publish(&out);
                        // The last packet of a picture is marked (RFC 7798). With output it also came in order.
                        if pkt.marker {
                            feed.picture_done();
                        }
                    }
                }
            }
            _ = liveness.tick() => {
                if last_seen.elapsed() > DEAD_AFTER {
                    return Ended::Failed("the iPhone stopped sending the screen".into());
                }
                if let (Some(ssrc), Some(port)) = (media_ssrc, peer_port) {
                    let block = ReportBlock { source_ssrc: ssrc, highest_seq, ..Default::default() };
                    let _ = screen.video_udp.send_to(port, build_liveness(screen.our_ssrc, cname, &[block])).await;
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return Ended::Stopped };
                match command {
                    Command::Stop => return Ended::Stopped,
                    Command::Keyframe => {
                        if let (Some(ssrc), Some(port)) = (media_ssrc, peer_port) {
                            fir_seq = fir_seq.wrapping_add(1);
                            let block = ReportBlock { source_ssrc: ssrc, highest_seq, ..Default::default() };
                            let _ = screen.video_udp.send_to(port, build_keyframe_request(screen.our_ssrc, cname, ssrc, &[block], fir_seq)).await;
                        }
                    }
                    Command::Rotate(right, done) => {
                        let direction = if right { RotationDirection::Right } else { RotationDirection::Left };
                        let result = match OrientationServiceClient::connect_rsd(adapter, handshake).await {
                            Ok(mut client) => client.rotate(direction).await.map(|state| format!("{:?}", state.orientation)).map_err(|e| format!("the phone refused to rotate: {e:?}")),
                            Err(e) => Err(format!("the rotation service is not available: {e:?}")),
                        };
                        let _ = done.send(result);
                    }
                    Command::Touch(contacts) => {
                        if let Err(e) = send_touch(touch, fingers, &contacts).await {
                            return failed("the touch channel failed", e);
                        }
                    }
                    Command::Plan(plan, done) => {
                        let mut sink = Sink { touch: &mut *touch, indigo: &mut *indigo, fingers: &mut *fingers, held_key: None };
                        let limit = controls::duration(&plan) + Duration::from_secs(5);
                        let result = match tokio::time::timeout(limit, controls::execute(&plan, &mut sink)).await {
                            Ok(r) => r,
                            Err(_) => {
                                // Cut short: let go of whatever is still down.
                                sink.release_all().await;
                                Err("the iPhone did not take the control in time (released)".to_string())
                            }
                        };
                        let _ = done.send(result);
                    }
                    Command::Key { usage, down } => {
                        let state = if down { ButtonState::Down } else { ButtonState::Up };
                        if let Err(e) = indigo.send_keyboard(usage, state).await {
                            return failed("the keyboard channel failed", e);
                        }
                    }
                    Command::Type(text, done) => {
                        let mut typed = 0;
                        for ch in text.chars() {
                            let Some((usage, shift)) = keys::ascii_to_usage(ch) else { continue };
                            if let Err(e) = type_key(indigo, usage, shift).await {
                                return failed("the keyboard channel failed", e);
                            }
                            typed += 1;
                        }
                        let _ = done.send(typed);
                    }
                }
            }
        }
    }
}

/// The phone's two HID clients as a `HidSink`: touch frames go to the touchscreen service, keys to the
/// Consumer Control (Indigo button) service, so the two paths never share a channel.
struct Sink<'a> {
    touch: &'a mut UniversalHidServiceClient<Box<dyn ReadWrite>>,
    indigo: &'a mut IndigoHidClient<Box<dyn ReadWrite>>,
    fingers: &'a mut BTreeMap<u8, Contact>,
    held_key: Option<(u64, u64)>,
}

impl HidSink for Sink<'_> {
    async fn touch(&mut self, frame: &[Contact]) -> Result<(), String> {
        send_touch(self.touch, self.fingers, frame)
            .await
            .map_err(|e| format!("{e:?}"))
    }

    async fn key(&mut self, page: u64, usage: u64, down: bool) -> Result<(), String> {
        let state = if down {
            ButtonState::Down
        } else {
            ButtonState::Up
        };
        self.indigo
            .send_button(page, usage, state)
            .await
            .map_err(|e| format!("{e:?}"))?;
        self.held_key = down.then_some((page, usage));
        Ok(())
    }

    async fn pause(&mut self, ms: u64) {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
}

impl Sink<'_> {
    /// Lift every finger and release the held key, ignoring errors (this is the last resort).
    async fn release_all(&mut self) {
        let lifted: Vec<Contact> = self
            .fingers
            .values()
            .filter(|c| c.touching)
            .map(|c| Contact {
                touching: false,
                ..*c
            })
            .collect();
        if !lifted.is_empty() {
            let _ = send_touch(self.touch, self.fingers, &lifted).await;
        }
        if let Some((page, usage)) = self.held_key.take() {
            let _ = self.indigo.send_button(page, usage, ButtonState::Up).await;
        }
    }
}

async fn type_key(
    indigo: &mut IndigoHidClient<Box<dyn ReadWrite>>,
    usage: u64,
    shift: bool,
) -> Result<(), idevice::IdeviceError> {
    if shift {
        indigo
            .send_keyboard(keys::LEFT_SHIFT, ButtonState::Down)
            .await?;
    }
    indigo.send_keyboard(usage, ButtonState::Down).await?;
    indigo.send_keyboard(usage, ButtonState::Up).await?;
    if shift {
        indigo
            .send_keyboard(keys::LEFT_SHIFT, ButtonState::Up)
            .await?;
    }
    // A short gap so the phone's input stack sees separate key strokes.
    tokio::time::sleep(Duration::from_millis(12)).await;
    Ok(())
}

/// Update the fingers and send one touchscreen report: a single contact uses the single-contact report, more
/// use the multi-contact one (up to five). A finger that lifted is reported once as released, then dropped.
pub fn plan_touch(fingers: &mut BTreeMap<u8, Contact>, update: &[Contact]) -> Vec<Contact> {
    for c in update {
        fingers.insert(c.slot, *c);
    }
    let frame: Vec<Contact> = fingers.values().copied().take(5).collect();
    fingers.retain(|_, c| c.touching);
    frame
}

async fn send_touch(
    touch: &mut UniversalHidServiceClient<Box<dyn ReadWrite>>,
    fingers: &mut BTreeMap<u8, Contact>,
    update: &[Contact],
) -> Result<(), idevice::IdeviceError> {
    let frame = plan_touch(fingers, update);
    match frame.as_slice() {
        [] => Ok(()),
        [one] => {
            let state = if one.touching {
                TOUCHSCREEN_STATE_CONTACT
            } else {
                TOUCHSCREEN_STATE_RELEASE
            };
            touch.send_touchscreen(state, one.x, one.y, None).await
        }
        many => {
            let contacts: Vec<TouchscreenContact> = many
                .iter()
                .enumerate()
                .map(|(i, c)| TouchscreenContact {
                    identity: i as u8,
                    touching: c.touching,
                    x: c.x,
                    y: c.y,
                })
                .collect();
            touch.send_multitouch(&contacts, None).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(slot: u8, touching: bool, x: u16, y: u16) -> Contact {
        Contact {
            slot,
            touching,
            x,
            y,
        }
    }

    #[test]
    fn one_finger_goes_down_moves_and_lifts() {
        let mut f = BTreeMap::new();
        assert_eq!(
            plan_touch(&mut f, &[c(0, true, 100, 200)]),
            vec![c(0, true, 100, 200)]
        );
        assert_eq!(
            plan_touch(&mut f, &[c(0, true, 110, 220)]),
            vec![c(0, true, 110, 220)]
        );
        assert_eq!(
            plan_touch(&mut f, &[c(0, false, 110, 220)]),
            vec![c(0, false, 110, 220)],
            "the lift is reported once"
        );
        assert!(f.is_empty(), "and the finger is forgotten");
    }

    #[test]
    fn a_second_finger_makes_a_two_contact_frame_and_keeps_the_first_until_it_lifts() {
        let mut f = BTreeMap::new();
        plan_touch(&mut f, &[c(0, true, 10, 10)]);
        let two = plan_touch(&mut f, &[c(1, true, 20, 20)]);
        assert_eq!(two, vec![c(0, true, 10, 10), c(1, true, 20, 20)]);
        let lift_first = plan_touch(&mut f, &[c(0, false, 10, 10)]);
        assert_eq!(lift_first, vec![c(0, false, 10, 10), c(1, true, 20, 20)]);
        assert_eq!(
            plan_touch(&mut f, &[c(1, true, 25, 25)]),
            vec![c(1, true, 25, 25)]
        );
    }

    #[test]
    fn at_most_five_contacts_are_sent() {
        let mut f = BTreeMap::new();
        let all: Vec<Contact> = (0..7).map(|i| c(i, true, i as u16 * 100, 5)).collect();
        assert_eq!(plan_touch(&mut f, &all).len(), 5);
    }

    #[test]
    fn a_session_for_a_phone_that_is_not_there_ends_with_a_clear_reason() {
        // No usbmuxd on this machine (or no such phone): the session must end, not hang.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let stages = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = stages.clone();
            let session = start(
                "00000000-NO-SUCH-PHONE".into(),
                std::env::temp_dir(),
                Arc::new(move |s| seen.lock().unwrap().push(s)),
            )
            .unwrap();
            let ended = tokio::time::timeout(Duration::from_secs(20), session.ended)
                .await
                .expect("ends in time")
                .unwrap();
            match ended {
                Ended::Failed(msg) => assert!(
                    msg.contains("usbmuxd") || msg.contains("not connected"),
                    "{msg}"
                ),
                Ended::Stopped => panic!("nobody stopped it"),
            }
            assert_eq!(stages.lock().unwrap().first(), Some(&Stage::Connecting));
            assert!(!session.control.is_open() || session.control.send(Command::Stop).is_ok());
        });
    }

    /// The orientation follows the picture's shape and the last rotation the phone reported.
    #[test]
    fn the_control_knows_how_the_screen_is_turned() {
        let Some(ff) = crate::video::ffmpeg_binary() else {
            return;
        };
        let clip = |size: &str| {
            std::process::Command::new(&ff)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc=size={size}:rate=30"),
                    "-frames:v",
                    "3",
                    "-c:v",
                    "libx265",
                    "-x265-params",
                    "repeat-headers=1:log-level=none",
                    "-f",
                    "hevc",
                    "pipe:1",
                ])
                .output()
                .map(|o| o.stdout)
                .unwrap_or_default()
        };
        let (portrait, landscape) = (clip("202x438"), clip("438x202"));
        if portrait.is_empty() || landscape.is_empty() {
            return;
        }
        let (tx, _rx) = mpsc::unbounded_channel();
        let feed = HevcFeed::new();
        let control = Control::new(tx).with_feed(feed.clone());
        assert_eq!(
            control.orientation(),
            Orientation::Portrait,
            "no picture yet: upright"
        );
        feed.publish(&portrait);
        assert_eq!(control.orientation(), Orientation::Portrait);
        feed.publish(&landscape);
        assert_eq!(
            control.orientation(),
            Orientation::LandscapeLeft,
            "landscape, direction unknown: left"
        );
        control.set_orientation_hint(Orientation::LandscapeRight);
        assert_eq!(
            control.orientation(),
            Orientation::LandscapeRight,
            "the phone said right"
        );
    }
}
