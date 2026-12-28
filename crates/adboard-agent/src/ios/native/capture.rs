//! Screenshots and screen recordings of an iPhone, made on the ADBoard computer from the phone's HEVC stream.
//! (An Android recording stays on the phone; an iPhone has no such tool, so the file is saved next to the
//! screenshots in ADBoard's Files folder.)

use crate::hevc::feed::HevcFeed;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::broadcast::error::RecvError;

fn ffmpeg(ffmpeg: &Path) -> Command {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Save the picture on the phone's screen now as a PNG at `path`. Decodes the feed's latest keyframe group and
/// keeps the last picture of it.
pub async fn screenshot(feed: &HevcFeed, ffmpeg_path: &Path, path: &Path) -> Result<(), String> {
    let (snapshot, _rx) = feed.subscribe();
    if snapshot.is_empty() {
        return Err("no picture from the iPhone yet".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut cmd = ffmpeg(ffmpeg_path);
    cmd.args([
        "-f",
        "hevc",
        "-i",
        "pipe:0",
        "-update",
        "1",
        "-frames:v",
        "100000",
    ])
    .arg(path);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg input is missing".to_string())?;
    let mut stderr = child.stderr.take();
    stdin
        .write_all(&snapshot)
        .await
        .map_err(|e| format!("ffmpeg stopped: {e}"))?;
    drop(stdin); // end of input: ffmpeg writes the last picture and exits
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait())
        .await
        .map_err(|_| "ffmpeg did not finish the screenshot".to_string())?
        .map_err(|e| e.to_string())?;
    if !status.success() || !path.is_file() {
        let mut text = String::new();
        if let Some(err) = stderr.as_mut() {
            let _ = tokio::time::timeout(
                Duration::from_millis(300),
                tokio::io::AsyncReadExt::read_to_string(err, &mut text),
            )
            .await;
        }
        let _ = std::fs::remove_file(path);
        return Err(format!(
            "the screenshot failed{}",
            text.lines()
                .last()
                .map(|l| format!(": {l}"))
                .unwrap_or_default()
        ));
    }
    Ok(())
}

struct Recording {
    path: PathBuf,
    rel: String,
    child: Child,
    writer: tokio::task::JoinHandle<()>,
}

fn recordings() -> &'static Mutex<std::collections::HashMap<String, Recording>> {
    static R: OnceLock<Mutex<std::collections::HashMap<String, Recording>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// False again once the phone was unplugged or turned: that ends the file.
pub fn is_recording(serial: &str) -> bool {
    recordings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(serial)
        .is_some_and(|r| !r.writer.is_finished())
}

/// Start recording the phone's screen to `<files_root>/Recordings/<serial>/<time>.mp4` (the HEVC stream is stored
/// as it is: no re-encoding, so it costs almost no CPU). A rotation ends the recording, because an mp4 cannot
/// change its picture size. Returns the path relative to the Files folder.
pub async fn record_start(
    serial: &str,
    feed: Arc<HevcFeed>,
    ffmpeg_path: &Path,
    files_root: &Path,
) -> Result<String, String> {
    if is_recording(serial) {
        return Err("already recording this iPhone".into());
    }
    // One that ended by itself is a finished file. Only its ffmpeg is still to be collected.
    let _ = record_stop(serial).await;
    let rel = format!("Recordings/{serial}/{}.mp4", now_ms());
    let path = files_root.join(&rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let (snapshot, mut rx) = feed.subscribe();
    if snapshot.is_empty() {
        return Err("no picture from the iPhone yet".into());
    }
    let mut cmd = ffmpeg(ffmpeg_path);
    // The stream carries no timestamps: stamp each picture when it arrives.
    cmd.args([
        "-use_wallclock_as_timestamps",
        "1",
        "-f",
        "hevc",
        "-i",
        "pipe:0",
        "-c:v",
        "copy",
        "-tag:v",
        "hvc1",
        "-movflags",
        "+faststart",
    ])
    .arg(&path);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg input is missing".to_string())?;
    let generation = feed.generation();
    let writer_feed = feed.clone();
    let writer = tokio::spawn(async move {
        if stdin.write_all(&snapshot).await.is_err() {
            return;
        }
        loop {
            match rx.recv().await {
                Ok(chunk) => {
                    if writer_feed.generation() != generation
                        || stdin.write_all(&chunk).await.is_err()
                    {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
        let _ = stdin.shutdown().await;
    });
    recordings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            serial.to_string(),
            Recording {
                path,
                rel: rel.clone(),
                child,
                writer,
            },
        );
    Ok(rel)
}

/// Finish the recording and return its path relative to the Files folder.
pub async fn record_stop(serial: &str) -> Result<String, String> {
    let rec = recordings()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(serial);
    let Some(mut rec) = rec else {
        return Err("this iPhone is not being recorded".into());
    };
    rec.writer.abort(); // drops the pipe: ffmpeg sees the end of input and finishes the file
    let _ = tokio::time::timeout(Duration::from_secs(20), rec.child.wait()).await;
    match std::fs::metadata(&rec.path) {
        Ok(m) if m.len() > 0 => Ok(rec.rel),
        _ => Err("the recording is empty (no picture arrived)".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hevc_clip(ffmpeg: &Path) -> Option<Vec<u8>> {
        let out = std::process::Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=202x438:rate=30",
                "-frames:v",
                "90",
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

    fn feed_with(clip: &[u8]) -> Arc<HevcFeed> {
        let feed = HevcFeed::new();
        let cut = (clip.len() / 2..clip.len())
            .find(|&i| clip[i..].starts_with(&[0, 0, 0, 1]))
            .unwrap_or(clip.len());
        feed.publish(&clip[..cut]);
        feed
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("adboard-ios-cap-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn a_screenshot_is_a_png_of_the_phones_screen() {
        let Some(ff) = crate::video::ffmpeg_binary() else {
            return;
        };
        let Some(clip) = hevc_clip(&ff) else { return };
        let dir = temp("shot");
        let path = dir.join("Screenshots/x/a.png");
        screenshot(&feed_with(&clip), &ff, &path)
            .await
            .expect("screenshot");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"\x89PNG");
        // 202x438, as the phone sent it.
        assert_eq!(
            (
                u32::from_be_bytes(bytes[16..20].try_into().unwrap()),
                u32::from_be_bytes(bytes[20..24].try_into().unwrap())
            ),
            (202, 438)
        );
        assert!(screenshot(&HevcFeed::new(), &ff, &dir.join("none.png"))
            .await
            .unwrap_err()
            .contains("no picture"));
    }

    #[tokio::test]
    async fn a_recording_is_an_mp4_that_plays_and_a_second_start_is_refused() {
        let Some(ff) = crate::video::ffmpeg_binary() else {
            return;
        };
        let Some(clip) = hevc_clip(&ff) else { return };
        let root = temp("rec");
        let feed = feed_with(&clip);
        let rel = record_start("REC-TEST", feed.clone(), &ff, &root)
            .await
            .expect("starts");
        assert!(is_recording("REC-TEST"));
        assert!(record_start("REC-TEST", feed.clone(), &ff, &root)
            .await
            .unwrap_err()
            .contains("already"));
        // More pictures arrive while recording.
        let cut = (clip.len() / 2..clip.len())
            .find(|&i| clip[i..].starts_with(&[0, 0, 0, 1]))
            .unwrap();
        for part in clip[cut..].chunks(2048) {
            feed.publish(part);
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let done = record_stop("REC-TEST").await.expect("stops");
        assert_eq!(done, rel);
        assert!(!is_recording("REC-TEST"));
        // ffprobe-free check: ffmpeg can decode the file.
        let out = std::process::Command::new(&ff)
            .args(["-v", "error", "-i"])
            .arg(root.join(&rel))
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(record_stop("REC-TEST")
            .await
            .unwrap_err()
            .contains("not being recorded"));
    }

    /// An unplugged iPhone ends its recording: the file is finished and plays, and the next one can start.
    #[tokio::test]
    async fn a_recording_ends_with_the_phones_stream() {
        let Some(ff) = crate::video::ffmpeg_binary() else {
            return;
        };
        let Some(clip) = hevc_clip(&ff) else { return };
        let root = temp("gone");
        let feed = feed_with(&clip);
        let first = record_start("REC-GONE", feed.clone(), &ff, &root)
            .await
            .expect("starts");
        feed.close();
        for _ in 0..100 {
            if !is_recording("REC-GONE") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!is_recording("REC-GONE"));
        let second = record_start("REC-GONE", feed_with(&clip), &ff, &root)
            .await
            .expect("a new one starts");
        assert_ne!(first, second);
        assert!(is_recording("REC-GONE"));
        // Stopped at once, so this one may be empty: only the first file matters here.
        let _ = record_stop("REC-GONE").await;
        let played = std::process::Command::new(&ff)
            .args(["-v", "error", "-i"])
            .arg(root.join(&first))
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        assert!(played.status.success(), "{}", String::from_utf8_lossy(&played.stderr));
    }
}
