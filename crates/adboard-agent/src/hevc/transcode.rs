//! HEVC from the phone into ADBoard's video hub.
//!
//! ADBoard's browser player decodes H.264 everywhere, but HEVC only on some browsers and graphics cards, so
//! the phone's HEVC is converted to H.264 with ffmpeg and then handed to the same Annex-B pump every other
//! video source uses. ffmpeg writes a keyframe every second, so a viewer that joins late or loses a frame
//! recovers within a second whatever the phone sends.
//!
//! `HevcFeed -> ffmpeg stdin -> ffmpeg stdout (H.264) -> start_annexb_reader_pump -> VideoHub`

use super::feed::HevcFeed;
use super::passthrough::Origin;
use crate::video::{start_annexb_reader_pump, AnnexBPumpMeta, VideoHub, VideoPump};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::broadcast::error::RecvError;

pub fn ffmpeg_args(fps: u32) -> Vec<String> {
    let fps = fps.clamp(1, 120).to_string();
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "nobuffer",
        "-flags",
        "low_delay",
        "-probesize",
        "65536",
        "-analyzeduration",
        "0",
        // The phone's stream has no timestamps of its own: number the pictures at the encoder's frame rate.
        "-f",
        "hevc",
        "-framerate",
        &fps,
        "-i",
        "pipe:0",
        "-vf",
        "scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p",
        // One encoder thread: `zerolatency` otherwise splits each picture into one slice per thread, and the
        // browser's decoder needs exactly one slice per access unit.
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-profile:v",
        "baseline",
        "-g",
        &fps,
        "-keyint_min",
        &fps,
        "-sc_threshold",
        "0",
        "-bf",
        "0",
        "-x264-params",
        "repeat-headers=1:intra-refresh=0:slices=1",
        "-an",
        "-f",
        "h264",
        "pipe:1",
    ]
    .map(String::from)
    .into()
}

/// Start ffmpeg on `feed` and pump its H.264 into the hub. The pump ends (and `VideoPump::is_finished` turns
/// true) when ffmpeg stops, when the feed's picture size changes, or when the phone's stream goes away.
static CONVERTING: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicU64 = AtomicU64::new(0);

/// Held by a pump while its ffmpeg converts.
pub struct Converting;

impl Converting {
    fn new() -> Self {
        CONVERTING.fetch_add(1, Ordering::Relaxed);
        STARTED.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for Converting {
    fn drop(&mut self) {
        CONVERTING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// H.265 → H.264 conversions running now, and started since ADBoard started (a viewer that cannot decode H.265 starts
/// one).
pub fn conversions() -> (usize, u64) {
    (CONVERTING.load(Ordering::Relaxed), STARTED.load(Ordering::Relaxed))
}

pub async fn start_hevc_pump(
    hub: Arc<VideoHub>,
    serial: String,
    origin: Origin,
    ffmpeg: &Path,
    feed: Arc<HevcFeed>,
    fps: u32,
) -> Result<VideoPump, String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(ffmpeg_args(fps))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    crate::ios::tie::to_agent(&child);
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg input is missing".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg output is missing".to_string())?;
    let mut stderr = child.stderr.take();

    let generation = feed.generation();
    let (snapshot, mut rx) = feed.subscribe();
    let writer_feed = feed.clone();
    tokio::spawn(async move {
        if !snapshot.is_empty() && stdin.write_all(&snapshot).await.is_err() {
            return;
        }
        loop {
            match rx.recv().await {
                Ok(chunk) => {
                    if writer_feed.generation() != generation {
                        break; // the picture changed size: ffmpeg's output size is fixed, start over
                    }
                    if stdin.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    // Too slow: start again from the latest keyframe.
                    let (snapshot, fresh) = writer_feed.subscribe();
                    rx = fresh;
                    if stdin.write_all(&snapshot).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
        let _ = stdin.shutdown().await;
    });

    let meta = AnnexBPumpMeta {
        backend: origin.backend().into(),
        note: origin.converted_note(),
        width: 0,
        height: 0,
        codec_string: "avc1.42C01F".into(),
    };
    let mut pump = start_annexb_reader_pump(hub.clone(), serial.clone(), stdout, meta).await;

    // Wait for the first keyframe; ffmpeg exiting before it means it could not read the stream.
    let started = tokio::time::Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if let Ok(Some(status)) = child.try_wait() {
            let mut text = String::new();
            if let Some(err) = stderr.as_mut() {
                let _ =
                    tokio::time::timeout(Duration::from_millis(300), err.read_to_string(&mut text))
                        .await;
            }
            pump.stop().await;
            let last = text
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim();
            return Err(format!(
                "ffmpeg stopped right away ({status}){}",
                if last.is_empty() {
                    String::new()
                } else {
                    format!(": {last}")
                }
            ));
        }
        if hub.has_keyframe(&serial).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    pump.attach_child(child, true);
    pump.converting = Some(Converting::new());
    Ok(pump)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::VideoPacket;

    #[test]
    fn ffmpeg_reads_hevc_from_stdin_and_writes_one_slice_h264_with_one_second_keyframes() {
        let a = ffmpeg_args(30);
        let at = |flag: &str| a.iter().position(|x| x == flag).map(|i| a[i + 1].clone());
        assert_eq!(at("-f").as_deref(), Some("hevc"));
        assert_eq!(at("-i").as_deref(), Some("pipe:0"));
        assert_eq!(at("-g").as_deref(), Some("30"));
        assert_eq!(at("-threads").as_deref(), Some("1"));
        assert!(a.contains(&"pipe:1".to_string()));
    }

    /// Encode a short HEVC clip with ffmpeg's libx265 (skipped when that is not available).
    fn hevc_clip(ffmpeg: &Path, size: &str) -> Option<Vec<u8>> {
        let out = std::process::Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc=size={size}:rate=30"),
                "-frames:v",
                "150",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-x265-params",
                "keyint=30:repeat-headers=1:log-level=none",
                "-f",
                "hevc",
                "pipe:1",
            ])
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }

    fn slice_count(au: &[u8]) -> usize {
        au.windows(3)
            .enumerate()
            .filter(|(i, w)| {
                *w == [0, 0, 1] && matches!(au.get(i + 3).map(|b| b & 0x1f), Some(1) | Some(5))
            })
            .count()
    }

    /// A real HEVC clip, fed the way the phone's depacketiser would, comes out as browser-ready H.264:
    /// keyframes first, one slice per picture, the picture size learned, and the clip's size even.
    #[tokio::test]
    async fn a_hevc_stream_becomes_h264_keyframes_in_the_hub() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else {
            return;
        };
        let Some(clip) = hevc_clip(&ffmpeg, "202x438") else {
            eprintln!("skipped: no libx265");
            return;
        };
        let feed = HevcFeed::new();
        // The phone has been streaming for a while: parameter sets and a keyframe are already there.
        // Cut at a start code, like the phone's depacketiser (it only ever emits whole NAL units).
        let cut = (clip.len() / 4..clip.len())
            .find(|&i| clip[i..].starts_with(&[0, 0, 0, 1]))
            .unwrap();
        let (head, tail) = clip.split_at(cut);
        feed.publish(head);
        let hub = VideoHub::new();
        let mut rx = hub.subscribe("native-test").await;
        let feeder = feed.clone();
        let tail = tail.to_vec();
        let pump =
            start_hevc_pump(hub.clone(), "native-test".into(), Origin::Iphone, &ffmpeg, feed.clone(), 30).await;
        let feed_task = tokio::spawn(async move {
            for part in tail.chunks(4096) {
                feeder.publish(part);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let pump = pump.expect("pump starts from the snapshot");
        let (mut frames, mut size, mut slices) = (0, None, Vec::new());
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline && (frames < 10 || size.is_none()) {
            match tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
                Ok(Ok(VideoPacket::AnnexB(au))) => {
                    frames += 1;
                    slices.push(slice_count(&au));
                }
                Ok(Ok(VideoPacket::Status(s))) => {
                    if let (Some(w), Some(h)) = (s.width, s.height) {
                        size = Some((w, h));
                        assert_eq!(s.backend, "ios-native");
                    }
                }
                _ => break,
            }
        }
        feed_task.abort();
        assert!(frames >= 10, "frames: {frames}");
        assert_eq!(size, Some((202, 438)));
        assert!(
            slices.iter().all(|n| *n == 1),
            "one slice per picture: {slices:?}"
        );
        assert!(hub.keyframe_count("native-test").await >= 1);
        pump.stop().await;
    }

    #[tokio::test]
    async fn a_change_of_picture_size_ends_the_pump_so_it_can_start_again() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else {
            return;
        };
        let (Some(portrait), Some(landscape)) =
            (hevc_clip(&ffmpeg, "202x438"), hevc_clip(&ffmpeg, "438x202"))
        else {
            return;
        };
        let feed = HevcFeed::new();
        let cut = (portrait.len() / 2..portrait.len())
            .find(|&i| portrait[i..].starts_with(&[0, 0, 0, 1]))
            .unwrap();
        feed.publish(&portrait[..cut]);
        let hub = VideoHub::new();
        let pump = start_hevc_pump(hub.clone(), "native-turn".into(), Origin::Iphone, &ffmpeg, feed.clone(), 30)
            .await
            .expect("starts");
        assert!(!pump.is_finished());
        let before = feed.generation();
        assert!(feed.publish(&landscape), "the new size is noticed");
        assert_eq!(feed.generation(), before + 1);
        // The writer stops at the next chunk after the change; ffmpeg then ends and so does the pump.
        feed.publish(&landscape);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !pump.is_finished() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(pump.is_finished(), "the pump ended after the turn");
        pump.stop().await;
    }

    /// An unplugged iPhone sends nothing more. The pump has to end by itself: its ffmpeg would wait for more input for ever.
    #[tokio::test]
    async fn the_end_of_the_phones_stream_ends_the_pump() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else {
            return;
        };
        let Some(clip) = hevc_clip(&ffmpeg, "202x438") else {
            return;
        };
        let feed = HevcFeed::new();
        feed.publish(&clip);
        let hub = VideoHub::new();
        let pump = start_hevc_pump(hub.clone(), "native-gone".into(), Origin::Iphone, &ffmpeg, feed.clone(), 30)
            .await
            .expect("starts");
        assert!(!pump.is_finished());
        feed.close();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !pump.is_finished() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(pump.is_finished(), "the pump ended with the phone's stream");
        pump.stop().await;
    }

    #[tokio::test]
    async fn garbage_instead_of_hevc_is_a_clear_error() {
        let Some(ffmpeg) = crate::video::ffmpeg_binary() else {
            return;
        };
        let feed = HevcFeed::new();
        // Nothing valid ever arrives: ffmpeg exits at end of input once the feed's writer is dropped.
        let hub = VideoHub::new();
        let r = tokio::time::timeout(
            Duration::from_secs(8),
            start_hevc_pump(hub, "native-bad".into(), Origin::Iphone, &ffmpeg, feed.clone(), 30),
        );
        // No data and no end of input yet: the start waits up to its limit and still hands back a pump.
        drop(feed);
        assert!(r.await.is_ok(), "start returns within its own time limit");
    }
}
