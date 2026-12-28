//! The iPhone's own HEVC for browsers that can decode it, and H.264 for the others.
//!
//! ```text
//! HevcFeed -> Assembler -> HEVC lane of the hub            (always; it only cuts the stream into pictures)
//!          \-> ffmpeg   -> H.264 lane of the hub           (while that lane has a viewer)
//! ```
//!
//! A page says that it can decode HEVC when it opens the video socket (`?codecs=hevc`). Pages that cannot, older pages
//! and pages whose decoder failed get H.264, as before.

use super::feed::{nal_type, HevcFeed};
use super::pictures::{Assembler, Format};
use super::transcode::start_hevc_pump;
use crate::video::{find_start_codes, Lane, VideoHub, VideoPump};
use adboard_protocol::{SessionStatus, StreamState, VideoStatusFrame};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

/// A phone that does not mark the end of a picture: with nothing new for this long, the picture is complete.
const PICTURE_ENDS_AFTER: Duration = Duration::from_millis(40);
/// How often the converter looks for viewers.
const LOOK_EVERY: Duration = Duration::from_millis(200);
/// ffmpeg keeps running this long without a viewer, so a page that reloads does not wait for it.
const CONVERTER_LINGERS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const CONVERTER_RETRY: Duration = Duration::from_secs(5);

pub const NO_FFMPEG: &str = "This browser cannot decode the phone's video, and ffmpeg, which converts it, was not found. Settings > iPhone tools > Download ffmpeg";

/// Where the HEVC comes from. An iPhone's picture size is fixed for a stream: a turn ends it and the session starts
/// again. Android's stream just carries on with new parameter sets, and its scrcpy session must not be torn down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Iphone,
    Android,
}

impl Origin {
    pub fn backend(self) -> &'static str {
        match self {
            Origin::Iphone => "ios-native",
            Origin::Android => "scrcpy",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Origin::Iphone => "iPhone HEVC",
            Origin::Android => "H.265",
        }
    }
    pub fn converted_note(self) -> String {
        format!("{} → ffmpeg H264 → WS annex-B", self.label())
    }
}

/// Off with `ADBOARD_IOS_PASSTHROUGH=0`: everybody gets H.264 again.
pub fn enabled() -> bool {
    crate::env::var("IOS_PASSTHROUGH").map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

#[derive(Debug, Clone, Default, PartialEq)]
enum H264 {
    /// Nobody needs it.
    #[default]
    Off,
    Starting,
    /// `None` until ffmpeg's first keyframe said how large the picture is.
    Running(Option<(String, u32, u32)>),
    Failed(String),
}

/// What each lane shows now, for the status frames of its viewers.
pub struct Lanes {
    origin: Origin,
    hevc: Mutex<Option<Format>>,
    h264: Mutex<H264>,
}

impl Lanes {
    fn new(origin: Origin) -> Self {
        Self { origin, hevc: Mutex::new(None), h264: Mutex::new(H264::Off) }
    }

    /// The size of the phone's picture; zero until its parameter sets arrived. Touches are sent in this size.
    pub fn size(&self) -> (u32, u32) {
        self.hevc.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or((0, 0), |format| (format.width, format.height))
    }

    pub fn frame(&self, session: &SessionStatus, lane: Lane) -> VideoStatusFrame {
        let mut frame = VideoStatusFrame::from_session(session);
        if session.stream != StreamState::Streaming {
            return frame;
        }
        frame.framing = Some("annexb".into());
        match lane {
            Lane::Hevc => {
                frame.note = format!("{}, decoded by the browser", self.origin.label());
                frame.codec = Some("hevc".into());
                if let Some(format) = self.hevc.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    frame.codec_string = Some(format.codec.clone());
                    (frame.width, frame.height) = (Some(format.width), Some(format.height));
                }
            }
            Lane::H264 => {
                frame.note = self.origin.converted_note();
                frame.codec = Some("h264".into());
                match &*self.h264.lock().unwrap_or_else(|e| e.into_inner()) {
                    H264::Running(Some((codec, width, height))) => {
                        frame.codec_string = Some(codec.clone());
                        (frame.width, frame.height) = (Some(*width), Some(*height));
                    }
                    H264::Failed(why) => {
                        frame.stream = StreamState::Error;
                        frame.note = why.clone();
                    }
                    // Not converted (yet): the size is known all the same.
                    _ => {
                        if let Some(format) = self.hevc.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                            (frame.width, frame.height) = (Some(format.width), Some(format.height));
                        }
                    }
                }
            }
        }
        frame
    }

    fn set_h264(&self, state: H264) -> bool {
        let mut now = self.h264.lock().unwrap_or_else(|e| e.into_inner());
        let changed = *now != state;
        *now = state;
        changed
    }
}

/// Ends a task when it is dropped.
struct Together(tokio::task::JoinHandle<()>);
impl Drop for Together {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Ends ffmpeg and its reader when it is dropped.
struct Converter(VideoPump);
impl Drop for Converter {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Source {
    hub: Arc<VideoHub>,
    serial: String,
    lanes: Arc<Lanes>,
}

impl Source {
    async fn tell(&self, lane: Lane) {
        let session = SessionStatus { serial: self.serial.clone(), stream: StreamState::Streaming, note: String::new(), backend: self.lanes.origin.backend().into() };
        self.hub.publish_status_on(&self.serial, lane, self.lanes.frame(&session, lane)).await;
    }
}

/// Pass the phone's stream on. The pump ends when the phone's stream goes away, and for an iPhone also when the
/// picture's size changes (the phone turned).
pub async fn start(hub: Arc<VideoHub>, serial: String, origin: Origin, ffmpeg: Option<PathBuf>, feed: Arc<HevcFeed>, fps: u32) -> VideoPump {
    let lanes = Arc::new(Lanes::new(origin));
    hub.set_passed_through(&serial, true).await;
    let source = Arc::new(Source { hub, serial, lanes: lanes.clone() });
    let handle = tokio::spawn(async move {
        let _converter = Together(tokio::spawn(convert(source.clone(), ffmpeg, feed.clone(), fps)));
        relay(source, feed).await;
    });
    VideoPump::passthrough(origin.backend(), handle, lanes)
}

/// Longer than this without a start code and what was read is not a video stream.
const MAX_PENDING: usize = 32 * 1024 * 1024;

/// scrcpy's raw H.265 is one stream of bytes. Whole NAL units go into the feed; when what follows already begins the
/// next picture, the one before it is complete.
pub async fn read_annexb(mut reader: impl AsyncRead + Unpin, feed: Arc<HevcFeed>) {
    let mut pending: Vec<u8> = Vec::with_capacity(128 * 1024);
    let mut buffer = vec![0u8; 64 * 1024];
    while let Ok(n @ 1..) = reader.read(&mut buffer).await {
        pending.extend_from_slice(&buffer[..n]);
        let starts = find_start_codes(&pending);
        // The last unit may go on in the next read.
        let Some(&end) = starts.last() else {
            if pending.len() > MAX_PENDING {
                pending.clear();
            }
            continue;
        };
        if end > 0 {
            feed.publish(&pending[..end]);
            pending.drain(..end);
        }
        if begins_picture(&pending) {
            feed.picture_done();
        }
        if pending.len() > MAX_PENDING {
            pending.clear();
        }
    }
    feed.close();
}

/// Does the unit at the start of `data` begin a new picture? Only its header is needed.
fn begins_picture(data: &[u8]) -> bool {
    let header = if data.starts_with(&[0, 0, 0, 1]) { &data[4..] } else if data.starts_with(&[0, 0, 1]) { &data[3..] } else { return false };
    let Some(kind) = nal_type(header) else { return false };
    match kind {
        0..=31 => header.get(2).is_some_and(|b| b & 0x80 != 0),
        // Parameter sets, a delimiter or leading information: the picture before them is over.
        32..=35 | 39 => true,
        _ => false,
    }
}

/// The same for an Android phone asked for H.265: its stream comes from a socket, which is read as long as the pump
/// runs.
pub async fn start_android(hub: Arc<VideoHub>, serial: String, ffmpeg: Option<PathBuf>, reader: impl AsyncRead + Unpin + Send + 'static, feed: Arc<HevcFeed>, fps: u32) -> VideoPump {
    let lanes = Arc::new(Lanes::new(Origin::Android));
    hub.set_passed_through(&serial, true).await;
    let source = Arc::new(Source { hub, serial, lanes: lanes.clone() });
    let handle = tokio::spawn(async move {
        let _reader = Together(tokio::spawn(read_annexb(reader, feed.clone())));
        let _converter = Together(tokio::spawn(convert(source.clone(), ffmpeg, feed.clone(), fps)));
        relay(source, feed).await;
    });
    VideoPump::passthrough(Origin::Android.backend(), handle, lanes)
}

/// Cut the stream into pictures for the HEVC lane.
async fn relay(source: Arc<Source>, feed: Arc<HevcFeed>) {
    let mut generation = feed.generation();
    let mut pictures = Assembler::default();
    let (snapshot, mut chunks) = feed.subscribe();
    let mut done = pictures.push(&snapshot);
    loop {
        for picture in done.drain(..) {
            let format = pictures.format().cloned();
            let news = {
                let mut now = source.lanes.hevc.lock().unwrap_or_else(|e| e.into_inner());
                let news = format.is_some() && *now != format;
                if news {
                    *now = format;
                }
                news
            };
            if news {
                source.tell(Lane::Hevc).await;
            }
            source.hub.publish_hevc(&source.serial, picture.data, picture.key).await;
        }
        let next = if pictures.waiting() {
            match tokio::time::timeout(PICTURE_ENDS_AFTER, chunks.recv()).await {
                Ok(next) => next,
                Err(_) => {
                    done.extend(pictures.finish());
                    continue;
                }
            }
        } else {
            chunks.recv().await
        };
        match next {
            Ok(chunk) => {
                if feed.generation() != generation {
                    if source.lanes.origin == Origin::Iphone {
                        break;
                    }
                    generation = feed.generation();
                }
                if chunk.is_empty() {
                    done.extend(pictures.finish());
                } else {
                    done = pictures.push(&chunk);
                }
            }
            Err(RecvError::Lagged(_)) => {
                // Pictures were missed. Start again from the last keyframe; viewers are told by the keyframe itself.
                source.hub.forget_hevc_group(&source.serial).await;
                pictures = Assembler::default();
                let (snapshot, fresh) = feed.subscribe();
                chunks = fresh;
                done = pictures.push(&snapshot);
            }
            Err(RecvError::Closed) => break,
        }
    }
}

/// Run ffmpeg while somebody watches the H.264 lane.
async fn convert(source: Arc<Source>, ffmpeg: Option<PathBuf>, feed: Arc<HevcFeed>, fps: u32) {
    let origin = source.lanes.origin;
    let mut running: Option<Converter> = None;
    // The size the running converter was started for: a turned Android phone needs a new one.
    let mut generation = feed.generation();
    let mut wanted_at = Instant::now();
    let mut retry_at = Instant::now();
    let mut tick = tokio::time::interval(LOOK_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let now = Instant::now();
        let wanted = source.hub.viewers(&source.serial, Lane::H264).await > 0;
        if wanted {
            wanted_at = now;
        }
        let state = match &running {
            Some(converter) if converter.0.is_finished() => {
                running = None;
                if origin == Origin::Android && feed.generation() != generation {
                    retry_at = now;
                    H264::Starting
                } else {
                    retry_at = now + CONVERTER_RETRY;
                    H264::Failed("The video converter (ffmpeg) stopped. Trying again".into())
                }
            }
            Some(converter) => {
                if now.saturating_duration_since(wanted_at) >= CONVERTER_LINGERS {
                    tracing::info!(serial = %source.serial, "nobody needs H.264 any more: the phone's video is not converted");
                    running = None;
                    H264::Off
                } else {
                    let size = (converter.0.display_width(), converter.0.display_height());
                    H264::Running((size.0 > 0 && size.1 > 0).then(|| (converter.0.codec_string.clone(), size.0, size.1)))
                }
            }
            None if !wanted => H264::Off,
            None if now < retry_at => continue,
            None => match &ffmpeg {
                None => {
                    retry_at = now + CONVERTER_RETRY;
                    H264::Failed(NO_FFMPEG.into())
                }
                Some(ffmpeg) => {
                    source.lanes.set_h264(H264::Starting);
                    generation = feed.generation();
                    match start_hevc_pump(source.hub.clone(), source.serial.clone(), origin, ffmpeg, feed.clone(), fps).await {
                        Ok(pump) => {
                            tracing::info!(serial = %source.serial, "a viewer needs H.264: converting the phone's video");
                            running = Some(Converter(pump));
                            wanted_at = Instant::now();
                            H264::Running(None)
                        }
                        Err(why) => {
                            retry_at = Instant::now() + CONVERTER_RETRY;
                            H264::Failed(format!("The video could not be converted: {why}"))
                        }
                    }
                }
            },
        };
        if source.lanes.set_h264(state) && wanted {
            source.tell(Lane::H264).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::feed::{nal_type, nal_units};
    use super::super::pictures::tests::clip;
    use super::*;
    use crate::video::VideoPacket;
    use std::process::Stdio;

    /// Hands a clip over like the phone does, about 30 pictures a second, until it is dropped.
    fn play(feed: Arc<HevcFeed>, clip: Vec<u8>, ms: u64) -> Together {
        Together(tokio::spawn(async move {
            for unit in nal_units(&clip) {
                feed.publish(&[&[0, 0, 0, 1], unit].concat());
                if nal_type(unit).is_some_and(|kind| kind < 32) {
                    feed.picture_done();
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
            }
        }))
    }

    fn status(pump: &VideoPump, serial: &str, lane: Lane) -> VideoStatusFrame {
        let session = SessionStatus { serial: serial.into(), stream: StreamState::Streaming, note: String::new(), backend: "ios-native".into() };
        pump.lanes().unwrap().frame(&session, lane)
    }

    /// How many pictures ffmpeg gets out of a stream, and what it complained about.
    fn decode(stream: &[u8]) -> (usize, String) {
        use std::io::Write;
        let mut child = std::process::Command::new(crate::video::ffmpeg_binary().unwrap())
            .args(["-hide_banner", "-loglevel", "warning", "-f", "hevc", "-i", "pipe:0", "-f", "framemd5", "-fps_mode", "passthrough", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let bytes = stream.to_vec();
        let writer = std::thread::spawn(move || drop(stdin.write_all(&bytes)));
        let out = child.wait_with_output().unwrap();
        writer.join().unwrap();
        let pictures = String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count();
        (pictures, String::from_utf8_lossy(&out.stderr).into_owned())
    }

    /// The main case: a page that decodes HEVC gets the phone's own pictures, a late one included, and no ffmpeg runs.
    #[tokio::test]
    async fn hevc_viewers_get_the_phones_pictures_and_nothing_is_converted() {
        let Some(clip) = clip("202x438", 90, "keyint=60") else { return };
        let (hub, feed) = (VideoHub::new(), HevcFeed::new());
        let pump = start(hub.clone(), "p-hevc".into(), Origin::Iphone, crate::video::ffmpeg_binary(), feed.clone(), 30).await;
        let (group, mut early) = hub.join("p-hevc", Lane::Hevc).await;
        assert!(group.is_empty());
        let _phone = play(feed.clone(), clip, 5);
        let mut stream = Vec::new();
        let mut pictures = 0;
        while pictures < 20 {
            if let Ok(Ok(VideoPacket::Hevc { au, key })) = tokio::time::timeout(Duration::from_secs(5), early.recv()).await.map_err(|_| panic!("no picture")) {
                assert_eq!(key, pictures == 0, "the first one is the keyframe");
                stream.extend_from_slice(&au);
                pictures += 1;
            }
        }
        assert_eq!(decode(&stream), (20, String::new()), "ffmpeg decodes each picture and has nothing to say");
        // Somebody joins later: everything since the keyframe, then the next picture, with nothing missing in between.
        let (group, mut late) = hub.join("p-hevc", Lane::Hevc).await;
        assert!(group.len() >= 20, "{}", group.len());
        let mut joined: Vec<u8> = group.iter().flat_map(|au| au.to_vec()).collect();
        for _ in 0..5 {
            match late.recv().await.unwrap() {
                VideoPacket::Hevc { au, .. } => joined.extend_from_slice(&au),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(decode(&joined), (group.len() + 5, String::new()));
        let seen = status(&pump, "p-hevc", Lane::Hevc);
        assert_eq!((seen.codec.as_deref(), seen.width, seen.height), (Some("hevc"), Some(202), Some(438)));
        assert!(seen.codec_string.unwrap().starts_with("hev1.1.6."));
        tokio::time::sleep(LOOK_EVERY * 2).await;
        assert_eq!(*pump.lanes().unwrap().h264.lock().unwrap(), H264::Off, "nobody asked for H.264");
        assert_eq!(hub.lane_stats("p-hevc", Lane::H264).await.frames, 0);
        assert!(hub.source_stats("p-hevc").await.frames >= 25, "the phone's pictures are counted");
        assert_eq!(hub.subscriber_count("p-hevc").await, 2);
        pump.stop().await;
    }

    #[tokio::test]
    async fn an_h264_viewer_starts_the_converter_and_the_last_one_ends_it() {
        let Some(clip) = clip("202x438", 600, "keyint=60") else { return };
        let (hub, feed) = (VideoHub::new(), HevcFeed::new());
        let pump = start(hub.clone(), "p-both".into(), Origin::Iphone, crate::video::ffmpeg_binary(), feed.clone(), 30).await;
        let _phone = play(feed.clone(), clip, 20);
        let (_, mut hevc) = hub.join("p-both", Lane::Hevc).await;
        let mut h264 = hub.subscribe("p-both").await;
        let converted = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Ok(VideoPacket::AnnexB(au)) = h264.recv().await {
                    break crate::video::annexb_is_keyframe(&au);
                }
            }
        });
        assert_eq!(converted.await, Ok(true), "H.264 begins with a keyframe");
        tokio::time::sleep(LOOK_EVERY * 3).await;
        let seen = status(&pump, "p-both", Lane::H264);
        assert_eq!((seen.codec.as_deref(), seen.stream, seen.width), (Some("h264"), StreamState::Streaming, Some(202)));
        assert!(matches!(hevc.try_recv(), Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))), "the other lane goes on");
        drop(h264);
        tokio::time::sleep(CONVERTER_LINGERS + LOOK_EVERY * 4).await;
        assert_eq!(*pump.lanes().unwrap().h264.lock().unwrap(), H264::Off);
        let after = hub.lane_stats("p-both", Lane::H264).await.frames;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(hub.lane_stats("p-both", Lane::H264).await.frames, after, "ffmpeg is gone");
        pump.stop().await;
    }

    #[tokio::test]
    async fn without_ffmpeg_hevc_still_plays_and_the_others_are_told_why_they_see_nothing() {
        let Some(clip) = clip("202x438", 60, "keyint=30") else { return };
        let (hub, feed) = (VideoHub::new(), HevcFeed::new());
        let pump = start(hub.clone(), "p-none".into(), Origin::Iphone, None, feed.clone(), 30).await;
        let mut old = hub.subscribe("p-none").await;
        let _phone = play(feed, clip, 2);
        let told = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(VideoPacket::Status(frame)) = old.recv().await {
                    break frame;
                }
            }
        });
        let told = told.await.expect("a status");
        assert_eq!((told.stream, told.note.as_str()), (StreamState::Error, NO_FFMPEG));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!hub.join("p-none", Lane::Hevc).await.0.is_empty());
        pump.stop().await;
    }

    #[tokio::test]
    async fn turning_the_phone_or_unplugging_it_ends_the_pump() {
        let (Some(upright), Some(turned)) = (clip("202x438", 30, "keyint=30"), clip("438x202", 30, "keyint=30")) else { return };
        for unplugged in [false, true] {
            let (hub, feed) = (VideoHub::new(), HevcFeed::new());
            let pump = start(hub, "p-turn".into(), Origin::Iphone, None, feed.clone(), 30).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            feed.publish(&upright);
            tokio::time::sleep(Duration::from_millis(80)).await;
            assert!(!pump.is_finished());
            if unplugged {
                feed.close();
            } else {
                feed.publish(&turned);
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
            assert!(pump.is_finished(), "unplugged: {unplugged}");
        }
    }

    /// Android's H.265 comes as one stream of bytes, cut anywhere.
    #[tokio::test]
    async fn a_byte_stream_from_android_becomes_whole_pictures() {
        use tokio::io::AsyncWriteExt;
        let Some(clip) = clip("202x438", 60, "keyint=30:slices=2") else { return };
        let (hub, feed) = (VideoHub::new(), HevcFeed::new());
        let (mut phone, socket) = tokio::io::duplex(4096);
        let pump = start_android(hub.clone(), "a-bytes".into(), None, socket, feed.clone(), 30).await;
        let (_, mut viewer) = hub.join("a-bytes", Lane::Hevc).await;
        let feeding = tokio::spawn(async move {
            // Odd sizes, so units and start codes are cut in every place.
            for (n, part) in clip.chunks(7).enumerate() {
                phone.write_all(part).await.unwrap();
                if n % 200 == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        });
        let mut stream = Vec::new();
        let mut pictures = 0;
        while pictures < 59 {
            let packet = tokio::time::timeout(Duration::from_secs(5), viewer.recv()).await.expect("a picture").unwrap();
            if let VideoPacket::Hevc { au, .. } = packet {
                stream.extend_from_slice(&au);
                pictures += 1;
            }
        }
        assert_eq!(decode(&stream), (pictures, String::new()));
        feeding.await.unwrap();
        // The socket is closed: the pump ends, so the session starts again.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(pump.is_finished());
        pump.stop().await;
    }

    /// A turned Android phone goes on in the same stream: the pump must not end, the sizes must follow, and the
    /// converter starts again for the new one.
    #[tokio::test]
    async fn a_turned_android_phone_goes_on_and_is_converted_again() {
        let (Some(upright), Some(turned)) = (clip("202x438", 90, "keyint=30"), clip("438x202", 90, "keyint=30")) else { return };
        let (hub, feed) = (VideoHub::new(), HevcFeed::new());
        let (mut phone, socket) = tokio::io::duplex(64 * 1024);
        let pump = start_android(hub.clone(), "a-turn".into(), crate::video::ffmpeg_binary(), socket, feed.clone(), 30).await;
        let mut old = hub.subscribe("a-turn").await;
        let feeding = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            for clip in [upright, turned] {
                for unit in nal_units(&clip) {
                    phone.write_all(&[&[0, 0, 0, 1], unit].concat()).await.unwrap();
                    if nal_type(unit).is_some_and(|kind| kind < 32) {
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        let seen = tokio::time::timeout(Duration::from_secs(12), async {
            let mut sizes = Vec::new();
            loop {
                if let Ok(VideoPacket::Status(frame)) = old.recv().await {
                    if let (Some(w), Some(h)) = (frame.width, frame.height) {
                        if sizes.last() != Some(&(w, h)) {
                            sizes.push((w, h));
                        }
                        if (w, h) == (438, 202) {
                            break sizes;
                        }
                    }
                }
            }
        })
        .await
        .expect("the converted stream reaches the new size");
        assert_eq!(seen.first(), Some(&(202, 438)), "{seen:?}");
        assert!(!pump.is_finished(), "turning does not end the stream");
        assert_eq!(pump.display_width(), 438, "touches are sent in the new size");
        // Somebody joins the converted lane: what is kept starts at a keyframe.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (group, _) = hub.join("a-turn", Lane::H264).await;
        assert!(!group.is_empty() && crate::video::annexb_is_keyframe(&group[0]), "{}", group.len());
        feeding.abort();
        pump.stop().await;
    }
}
