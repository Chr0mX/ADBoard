//! Which phones have their screen recorded now, whoever asked: a script, the web API or an MCP client. The device
//! command path notes every `recordStart` and `recordStop` here, so all of them see the same answer.

use adboard_protocol::DeviceOpResult;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Android's `screenrecord` stops by itself after this long.
pub const ANDROID_LIMIT_SECS: u64 = 180;

#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub started_ms: u64,
    started: Instant,
    /// Where the video is being written: a path on the phone, or for an iPhone one inside the Files folder.
    pub location: String,
    /// The recorder is on the phone (Android) and ends by itself.
    pub on_phone: bool,
}

#[derive(Default)]
pub struct Recordings(Mutex<HashMap<String, Recording>>);

/// What `recordStart` answered, as the place the video goes.
fn location(output: &str) -> (String, bool) {
    match output.strip_prefix("Recording on this computer: ") {
        Some(rel) => (rel.trim().to_string(), false),
        None => (output.split(" (").next().unwrap_or(output).trim().to_string(), true),
    }
}

impl Recordings {
    /// Note the outcome of a device command.
    pub fn note(&self, op: &str, results: &[DeviceOpResult]) {
        if !matches!(op, "recordStart" | "recordStop") {
            return;
        }
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for result in results {
            if op == "recordStop" {
                // Also when it failed: the recorder had ended by itself.
                all.remove(&result.device_id);
            } else if result.ok {
                let (location, on_phone) = location(result.output.as_deref().unwrap_or_default());
                all.insert(result.device_id.clone(), Recording { started_ms: adboard_protocol::now_ms(), started: Instant::now(), location, on_phone });
            }
        }
    }

    /// The recording running on this phone, if one is.
    pub fn active(&self, device_id: &str) -> Option<Recording> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let ended = |r: &Recording| r.on_phone && r.started.elapsed() > Duration::from_secs(ANDROID_LIMIT_SECS + 2);
        all.retain(|_, r| !ended(r));
        all.get(device_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(ok: bool, output: &str) -> DeviceOpResult {
        DeviceOpResult { device_id: "a".into(), device_name: "A".into(), ok, output: Some(output.into()), error: None }
    }

    #[test]
    fn starts_and_stops_from_anywhere_are_one_state() {
        let all = Recordings::default();
        all.note("recordStart", &[result(false, "no")]);
        assert_eq!(all.active("a"), None);
        all.note("recordStart", &[result(true, "/sdcard/Movies/adboard-1.mp4 (screenrecord has no audio; the device picks the frame rate)")]);
        let now = all.active("a").unwrap();
        assert_eq!((now.location.as_str(), now.on_phone), ("/sdcard/Movies/adboard-1.mp4", true));
        all.note("screenshot", &[result(true, "x")]);
        assert!(all.active("a").is_some());
        all.note("recordStop", &[result(false, "no process")]);
        assert_eq!(all.active("a"), None);
        all.note("recordStart", &[result(true, "Recording on this computer: Recordings/s/2.mp4")]);
        let iphone = all.active("a").unwrap();
        assert_eq!((iphone.location.as_str(), iphone.on_phone), ("Recordings/s/2.mp4", false));
    }
}
