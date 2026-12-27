//! The iPhone picture: WebDriverAgent's MJPEG stream (forwarded over USB) turned into H.264 by ffmpeg and
//! fed to the same Annex-B pump every other video source uses.
//!
//! `WDA :9100 -> ffmpeg (mjpeg in, x264 out, a keyframe every second) -> start_annexb_reader_pump -> hub`

use crate::video::{start_annexb_reader_pump, AnnexBPumpMeta, VideoHub, VideoPump};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// What WDA is asked to send, and the frame rate ffmpeg encodes at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MjpegSettings {
    /// Frames per second WDA is asked for (1 to 60); also the encoder's frame rate and keyframe interval.
    pub fps: u32,
    /// Percent of the screen size (1 to 100).
    pub scale: u32,
    /// JPEG quality (1 to 100).
    pub quality: u32,
}

impl Default for MjpegSettings {
    fn default() -> Self {
        Self { fps: 30, scale: 70, quality: 60 }
    }
}

impl MjpegSettings {
    /// `ADBOARD_IOS_FPS`, `ADBOARD_IOS_SCALE`, `ADBOARD_IOS_QUALITY`; bad values keep the default.
    pub fn from_env() -> Self {
        Self::from_values(
            crate::env::var("IOS_FPS").ok().as_deref(),
            crate::env::var("IOS_SCALE").ok().as_deref(),
            crate::env::var("IOS_QUALITY").ok().as_deref(),
        )
    }

    pub fn from_values(fps: Option<&str>, scale: Option<&str>, quality: Option<&str>) -> Self {
        let d = Self::default();
        let pick = |v: Option<&str>, min: u32, max: u32, default: u32| {
            v.and_then(|s| s.trim().parse::<u32>().ok()).filter(|n| (min..=max).contains(n)).unwrap_or(default)
        };
        Self { fps: pick(fps, 1, 60, d.fps), scale: pick(scale, 1, 100, d.scale), quality: pick(quality, 1, 100, d.quality) }
    }

    /// The body for WDA's `appium/settings` call.
    pub fn wda_settings(&self) -> Value {
        json!({"settings": {
            "mjpegServerFramerate": self.fps,
            "mjpegScalingFactor": self.scale,
            "mjpegServerScreenshotQuality": self.quality,
        }})
    }
}

pub fn ffmpeg_args(url: &str, fps: u32) -> Vec<String> {
    let fps = fps.max(1).to_string();
    let vf = format!("fps={fps},scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p");
    [
        "-hide_banner", "-loglevel", "error",
        // Read the live stream with as little buffering as possible.
        "-fflags", "nobuffer", "-flags", "low_delay", "-probesize", "32768", "-analyzeduration", "0",
        "-f", "mpjpeg", "-i", url,
        // `fps` repeats the last picture, so a still screen still produces frames (the stall watchers stay quiet).
        "-vf", &vf,
        // One encoder thread: `zerolatency` otherwise splits every picture into one slice per thread, and the
        // browser's decoder needs exactly one slice per access unit.
        "-c:v", "libx264", "-threads", "1", "-preset", "ultrafast", "-tune", "zerolatency", "-profile:v", "baseline",
        // A keyframe every second: a viewer that joins late, or a lost frame, recovers within a second.
        "-g", &fps, "-keyint_min", &fps, "-sc_threshold", "0", "-bf", "0",
        // One-slice IDRs with repeated SPS/PPS: clean access units for WebCodecs.
        "-x264-params", "repeat-headers=1:intra-refresh=0:slices=1",
        "-an", "-f", "h264", "pipe:1",
    ]
    .map(String::from)
    .into()
}

/// Start ffmpeg on the phone's forwarded MJPEG port and pump its H.264 into the hub.
pub async fn start_ios_pump(hub: Arc<VideoHub>, serial: String, ffmpeg: &Path, mjpeg_port: u16, fps: u32) -> Result<VideoPump, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(ffmpeg_args(&format!("http://127.0.0.1:{mjpeg_port}/"), fps))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = cmd.spawn().map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    super::tie::to_agent(&child);
    let stdout = child.stdout.take().ok_or_else(|| "ffmpeg output is missing".to_string())?;
    let mut stderr = child.stderr.take();

    let meta = AnnexBPumpMeta {
        backend: "ios-mjpeg".into(),
        note: "iPhone MJPEG → ffmpeg H264 → WS annex-B".into(),
        width: 0,
        height: 0,
        codec_string: "avc1.42C01F".into(),
    };
    let mut pump = start_annexb_reader_pump(hub.clone(), serial.clone(), stdout, meta).await;

    // Wait for the first keyframe. If ffmpeg cannot connect it exits: say why instead of leaving a silent,
    // empty stream. A slow phone is not an error: after the wait the stream just goes on.
    let started = tokio::time::Instant::now();
    while started.elapsed() < Duration::from_secs(3) {
        if let Ok(Some(status)) = child.try_wait() {
            let mut text = String::new();
            if let Some(err) = stderr.as_mut() {
                let _ = tokio::time::timeout(Duration::from_millis(300), err.read_to_string(&mut text)).await;
            }
            pump.stop().await;
            let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            return Err(format!("ffmpeg stopped right away ({status}){}", if last.is_empty() { String::new() } else { format!(": {last}") }));
        }
        if hub.has_keyframe(&serial).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    pump.attach_child(child, true);
    Ok(pump)
}

/// Portrait or landscape, from WDA's screen size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Portrait,
    Landscape,
}

pub fn orientation(size: (f64, f64)) -> Orientation {
    if size.0 > size.1 { Orientation::Landscape } else { Orientation::Portrait }
}

/// True when the phone turned: the encoder's size is fixed, so the stream has to start again.
pub fn turned(before: Option<(f64, f64)>, now: (f64, f64)) -> bool {
    before.is_some_and(|b| orientation(b) != orientation(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::{VideoPacket, VideoHub};
    use tokio::io::AsyncWriteExt;

    #[test]
    fn settings_use_defaults_for_bad_values() {
        assert_eq!(MjpegSettings::from_values(None, None, None), MjpegSettings::default());
        let s = MjpegSettings::from_values(Some("15"), Some("50"), Some("80"));
        assert_eq!((s.fps, s.scale, s.quality), (15, 50, 80));
        let bad = MjpegSettings::from_values(Some("0"), Some("500"), Some("abc"));
        assert_eq!(bad, MjpegSettings::default());
        let body = MjpegSettings::default().wda_settings();
        assert_eq!(body["settings"]["mjpegServerFramerate"], 30);
        assert_eq!(body["settings"]["mjpegScalingFactor"], 70);
        assert_eq!(body["settings"]["mjpegServerScreenshotQuality"], 60);
    }

    #[test]
    fn ffmpeg_reads_mjpeg_and_makes_a_keyframe_every_second() {
        let a = ffmpeg_args("http://127.0.0.1:9100/", 24);
        let at = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone());
        assert_eq!(at("-f").as_deref(), Some("mpjpeg"));
        assert_eq!(at("-i").as_deref(), Some("http://127.0.0.1:9100/"));
        assert_eq!(at("-g").as_deref(), Some("24"));
        assert_eq!(at("-keyint_min").as_deref(), Some("24"));
        assert!(at("-vf").unwrap().starts_with("fps=24,"));
        assert!(a.contains(&"baseline".to_string()) && a.contains(&"pipe:1".to_string()));
        assert_eq!(at("-bf").as_deref(), Some("0"));
        assert_eq!(at("-threads").as_deref(), Some("1"));
    }

    #[test]
    fn a_turn_is_a_change_of_orientation_only() {
        assert!(!turned(None, (393.0, 852.0)));
        assert!(!turned(Some((393.0, 852.0)), (390.0, 844.0)));
        assert!(turned(Some((393.0, 852.0)), (852.0, 393.0)));
        assert!(turned(Some((852.0, 393.0)), (393.0, 852.0)));
    }

    /// A tiny WDA MJPEG server: sends `jpeg` over and over as multipart/x-mixed-replace.
    async fn mjpeg_server(jpeg: Vec<u8>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let jpeg = jpeg.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = tokio::io::AsyncReadExt::read(&mut s, &mut buf).await;
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=--BoundaryString\r\nConnection: close\r\n\r\n";
                    if s.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    loop {
                        let part = format!("--BoundaryString\r\nContent-type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpeg.len());
                        if s.write_all(part.as_bytes()).await.is_err() || s.write_all(&jpeg).await.is_err() || s.write_all(b"\r\n").await.is_err() {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(40)).await;
                    }
                });
            }
        });
        port
    }

    /// Slice NAL units (types 1 and 5) in an Annex-B access unit.
    fn slice_count(au: &[u8]) -> usize {
        au.windows(3).enumerate().filter(|(i, w)| *w == [0, 0, 1] && matches!(au.get(i + 3).map(|b| b & 0x1f), Some(1) | Some(5))).count()
    }

    fn make_jpeg(ffmpeg: &Path) -> Option<Vec<u8>> {
        let out = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=202x438:rate=1", "-frames:v", "1", "-f", "image2pipe", "-c:v", "mjpeg", "pipe:1"])
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }

    /// Needs ffmpeg on PATH (skipped without it): a still picture from the "phone" still produces
    /// keyframes, with the picture's size (even) learned from the stream.
    #[tokio::test]
    async fn a_still_mjpeg_phone_becomes_h264_keyframes_at_the_picture_size() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else {
            eprintln!("skipped: no ffmpeg");
            return;
        };
        let Some(jpeg) = make_jpeg(&ffmpeg) else { return };
        let port = mjpeg_server(jpeg).await;
        let hub = VideoHub::new();
        let mut rx = hub.subscribe("ios-test").await;
        let pump = start_ios_pump(hub.clone(), "ios-test".into(), &ffmpeg, port, 10).await.expect("pump starts");
        assert!(pump.is_live_ffmpeg());
        let mut frames = 0;
        let mut size = None;
        let mut slices_per_au: Vec<usize> = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        while tokio::time::Instant::now() < deadline && (frames < 15 || size.is_none()) {
            match tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
                Ok(Ok(VideoPacket::AnnexB(au))) => {
                    frames += 1;
                    slices_per_au.push(slice_count(&au));
                }
                Ok(Ok(VideoPacket::Status(s))) => {
                    if let (Some(w), Some(h)) = (s.width, s.height) {
                        size = Some((w, h));
                        assert_eq!(s.backend, "ios-mjpeg");
                    }
                }
                _ => break,
            }
        }
        assert!(frames >= 15, "frames: {frames}");
        assert!(slices_per_au.iter().all(|n| *n == 1), "every picture is one slice (WebCodecs needs that): {slices_per_au:?}");
        assert_eq!(size, Some((202, 438)));
        assert!(hub.keyframe_count("ios-test").await >= 1, "at least one keyframe");
        pump.stop().await;
    }

    #[tokio::test]
    async fn nothing_to_connect_to_is_a_clear_error() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else { return };
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let err = start_ios_pump(VideoHub::new(), "ios-none".into(), &ffmpeg, port, 10).await.err().expect("fails");
        assert!(err.contains("ffmpeg stopped right away"), "{err}");
    }
}
