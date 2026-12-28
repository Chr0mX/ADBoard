//! A stand-in for the video of an iPhone on iOS 27 (`ADBOARD_MOCK_IOS=hevc`): ffmpeg's test pattern as HEVC, in real
//! time, handed over NAL unit by NAL unit the way the phone's depacketiser does. For tests and for work on the page.

use super::feed::{nal_type, nal_units, HevcFeed};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::io::AsyncReadExt;

/// Pictures between two keyframes: 3 s.
const KEYFRAME_EVERY: u32 = 90;

pub fn wanted() -> bool {
    crate::env::var("MOCK_IOS").is_ok_and(|v| v.trim() == "hevc")
}

/// The phone's feed. It runs from the first look at the phone until ADBoard stops, like a connected phone's.
pub fn of(serial: &str) -> Result<Arc<HevcFeed>, String> {
    static FEEDS: LazyLock<Mutex<HashMap<String, Arc<HevcFeed>>>> = LazyLock::new(Default::default);
    let mut feeds = FEEDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(feed) = feeds.get(serial) {
        return Ok(feed.clone());
    }
    let ffmpeg = crate::video::ffmpeg_binary().ok_or("the mock iPhone needs ffmpeg")?;
    let mut child = tokio::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-re", "-f", "lavfi", "-i", "testsrc=size=590x1278:rate=30", "-pix_fmt", "yuv420p"])
        .args(["-c:v", "libx265", "-preset", "ultrafast", "-tune", "zerolatency", "-x265-params"])
        .arg(format!("keyint={KEYFRAME_EVERY}:min-keyint={KEYFRAME_EVERY}:scenecut=0:bframes=0:slices=1:repeat-headers=1:log-level=none:pools=1"))
        .args(["-f", "hevc", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let mut out = child.stdout.take().ok_or("ffmpeg has no output")?;
    let feed = HevcFeed::new();
    feeds.insert(serial.to_string(), feed.clone());
    let source = feed.clone();
    tokio::spawn(async move {
        let _child = child;
        let mut pending: Vec<u8> = Vec::new();
        let mut buffer = vec![0u8; 64 * 1024];
        while let Ok(n @ 1..) = out.read(&mut buffer).await {
            pending.extend_from_slice(&buffer[..n]);
            // The last unit may go on in the next read.
            let units: Vec<Vec<u8>> = nal_units(&pending).into_iter().map(<[u8]>::to_vec).collect();
            let Some((last, whole)) = units.split_last() else { continue };
            for unit in whole {
                source.publish(&[&[0, 0, 0, 1], unit.as_slice()].concat());
                if nal_type(unit).is_some_and(|kind| kind < 32) {
                    source.picture_done();
                }
            }
            pending = [&[0, 0, 0, 1], last.as_slice()].concat();
        }
        source.close();
    });
    Ok(feed)
}
