//! Minimal WebDriverAgent client over plain HTTP/1.1 (WDA listens on the phone's port 8100,
//! reached through a local USB forward, so there is no TLS and no proxy).
//!
//! Coordinates are iOS points in the current orientation, like WDA itself.

use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// A failed WDA request. `status` is the HTTP status (None when there was no answer) and
/// `error` the W3C error code from the body, e.g. "invalid session id".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WdaError {
    pub message: String,
    pub status: Option<u16>,
    pub error: Option<String>,
}

impl WdaError {
    fn transport(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: None, error: None }
    }

    /// The session id is gone (WDA restarted): make a new session and retry once.
    pub fn invalid_session(&self) -> bool {
        self.error.as_deref() == Some("invalid session id") || (self.status == Some(404) && self.error.is_none())
    }
}

impl std::fmt::Display for WdaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// HID usage of the Home button (consumer page, "Menu").
const HID_PAGE_CONSUMER: u32 = 0x0C;
const HID_USAGE_HOME: u32 = 0x40;

pub struct Wda {
    host: String,
    port: u16,
    timeout: Duration,
    session: Option<String>,
    size: Option<(f64, f64)>,
}

impl Wda {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self { host: host.into(), port, timeout: Duration::from_secs(15), session: None, size: None }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// One request on a fresh connection (a local forward is cheap, and it avoids stale
    /// keep-alive sockets after WDA restarts). Returns `(status, parsed JSON body)`.
    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), WdaError> {
        let work = async {
            let mut stream = TcpStream::connect((self.host.as_str(), self.port))
                .await
                .map_err(|e| WdaError::transport(format!("{method} {path} -> {}", describe_io(&e))))?;
            let data = body.map(|b| b.to_string()).unwrap_or_default();
            let mut req = format!(
                "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nAccept: application/json\r\nConnection: close\r\n",
                self.host, self.port
            );
            if body.is_some() {
                req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", data.len()));
            }
            req.push_str("\r\n");
            req.push_str(&data);
            stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| WdaError::transport(format!("{method} {path} -> {}", describe_io(&e))))?;
            // Read until the answer is complete by its own length. WDA's server keeps the connection open after
            // answering, so waiting for the socket to close would never end.
            let mut raw = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let n = stream
                    .read(&mut chunk)
                    .await
                    .map_err(|e| WdaError::transport(format!("{method} {path} -> {}", describe_io(&e))))?;
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
                if response_complete(&raw) {
                    break;
                }
            }
            parse_response(method, path, &raw)
        };
        tokio::time::timeout(self.timeout, work)
            .await
            .map_err(|_| WdaError::transport(format!("{method} {path} -> timed out")))?
    }

    async fn request(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, WdaError> {
        let body = if body.is_none() && method == "POST" { Some(json!({})) } else { body };
        let (status, payload) = self.send(method, path, body.as_ref()).await?;
        let value = payload.get("value").cloned().unwrap_or(Value::Null);
        if status >= 400 {
            let error = value.get("error").and_then(Value::as_str).map(str::to_owned);
            let msg = value.get("message").and_then(Value::as_str).map(first_line);
            let mut text = format!("{method} {path} -> HTTP {status}");
            if let Some(e) = &error {
                text.push(' ');
                text.push_str(e);
            }
            if let Some(m) = msg {
                text.push_str(": ");
                text.push_str(&m);
            }
            return Err(WdaError { message: text, status: Some(status), error });
        }
        // Pre-W3C builds answer 200 with a non-zero `status`.
        if let Some(legacy) = payload.get("status").and_then(Value::as_i64) {
            if legacy != 0 {
                let error = if legacy == 6 { "invalid session id" } else { "unknown error" };
                return Err(WdaError {
                    message: format!("{method} {path} -> status {legacy}: {value}"),
                    status: Some(status),
                    error: Some(error.into()),
                });
            }
        }
        Ok(payload)
    }

    /// `GET /status`: is WDA answering?
    pub async fn status(&self) -> Result<Value, WdaError> {
        let payload = self.request("GET", "/status", None).await?;
        Ok(payload.get("value").cloned().unwrap_or(Value::Null))
    }

    pub async fn new_session(&mut self) -> Result<String, WdaError> {
        let caps = json!({"capabilities": {"alwaysMatch": {"shouldWaitForQuiescence": false, "waitForIdleTimeout": 0}}});
        let payload = self.request("POST", "/session", Some(caps)).await?;
        let id = payload
            .get("sessionId")
            .or_else(|| payload.get("value").and_then(|v| v.get("sessionId")))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| WdaError::transport("WebDriverAgent did not return a session id"))?;
        self.session = Some(id.clone());
        self.size = None;
        // Snappy gestures: do not wait for animations or idle. Best effort.
        let settings = json!({"settings": {"waitForIdleTimeout": 0, "animationCoolOffTimeout": 0, "snapshotTimeout": 1}});
        let _ = self.request("POST", &format!("/session/{id}/appium/settings"), Some(settings)).await;
        Ok(id)
    }

    /// Run a session call; if the session is gone, open a new one and try once more.
    async fn session_call(&mut self, method: &str, path: &str, body: Option<Value>) -> Result<Value, WdaError> {
        for attempt in 0..2 {
            let id = match &self.session {
                Some(id) => id.clone(),
                None => self.new_session().await?,
            };
            match self.request(method, &format!("/session/{id}{path}"), body.clone()).await {
                Err(e) if attempt == 0 && e.invalid_session() => {
                    self.session = None;
                    continue;
                }
                other => return other,
            }
        }
        unreachable!("the loop returns on its second pass")
    }

    /// `POST appium/settings` (e.g. the MJPEG frame rate, scale and quality).
    pub async fn set_settings(&mut self, body: Value) -> Result<(), WdaError> {
        self.session_call("POST", "/appium/settings", Some(body)).await.map(|_| ())
    }

    /// Screen size in points for the current orientation (cached; `refresh` re-reads it).
    pub async fn window_size(&mut self, refresh: bool) -> Result<(f64, f64), WdaError> {
        if let (Some(size), false) = (self.size, refresh) {
            return Ok(size);
        }
        let payload = self.session_call("GET", "/window/size", None).await?;
        let v = payload.get("value").cloned().unwrap_or(Value::Null);
        let size = (
            v.get("width").and_then(Value::as_f64).unwrap_or(0.0),
            v.get("height").and_then(Value::as_f64).unwrap_or(0.0),
        );
        if size.0 <= 0.0 || size.1 <= 0.0 {
            return Err(WdaError::transport("could not read the screen size"));
        }
        self.size = Some(size);
        Ok(size)
    }

    async fn pointer(&mut self, steps: Vec<Value>) -> Result<(), WdaError> {
        let body = json!({"actions": [{"type": "pointer", "id": "finger1", "parameters": {"pointerType": "touch"}, "actions": steps}]});
        self.session_call("POST", "/actions", Some(body)).await.map(|_| ())
    }

    pub async fn tap(&mut self, x: f64, y: f64, hold_ms: u32) -> Result<(), WdaError> {
        self.pointer(vec![
            json!({"type": "pointerMove", "duration": 0, "x": x.round(), "y": y.round()}),
            json!({"type": "pointerDown"}),
            json!({"type": "pause", "duration": hold_ms}),
            json!({"type": "pointerUp"}),
        ])
        .await
    }

    pub async fn long_press(&mut self, x: f64, y: f64, hold_ms: u32) -> Result<(), WdaError> {
        self.tap(x, y, hold_ms.max(500)).await
    }

    pub async fn swipe(&mut self, from: (f64, f64), to: (f64, f64), duration_ms: u32) -> Result<(), WdaError> {
        self.pointer(vec![
            json!({"type": "pointerMove", "duration": 0, "x": from.0.round(), "y": from.1.round()}),
            json!({"type": "pointerDown"}),
            json!({"type": "pointerMove", "duration": duration_ms.max(1), "x": to.0.round(), "y": to.1.round()}),
            json!({"type": "pointerUp"}),
        ])
        .await
    }

    /// A swipe that holds at the end before lifting (the App Switcher gesture on phones without a Home button).
    pub async fn swipe_hold(&mut self, from: (f64, f64), to: (f64, f64), duration_ms: u32, hold_ms: u32) -> Result<(), WdaError> {
        self.pointer(vec![
            json!({"type": "pointerMove", "duration": 0, "x": from.0.round(), "y": from.1.round()}),
            json!({"type": "pointerDown"}),
            json!({"type": "pointerMove", "duration": duration_ms.max(1), "x": to.0.round(), "y": to.1.round()}),
            json!({"type": "pause", "duration": hold_ms}),
            json!({"type": "pointerUp"}),
        ])
        .await
    }

    /// One finger along a path: down at the first point, a timed move to each next point, up.
    pub async fn stroke(&mut self, points: &[(f64, f64)], total_ms: u32) -> Result<(), WdaError> {
        let Some(first) = points.first() else { return Ok(()) };
        let mut steps = vec![
            json!({"type": "pointerMove", "duration": 0, "x": first.0.round(), "y": first.1.round()}),
            json!({"type": "pointerDown"}),
        ];
        let legs = points.len().saturating_sub(1).max(1) as u32;
        let per = (total_ms / legs).max(1);
        if points.len() == 1 {
            steps.push(json!({"type": "pause", "duration": total_ms.max(40)}));
        }
        for p in points.iter().skip(1) {
            steps.push(json!({"type": "pointerMove", "duration": per, "x": p.0.round(), "y": p.1.round()}));
        }
        steps.push(json!({"type": "pointerUp"}));
        self.pointer(steps).await
    }

    pub async fn home(&mut self) -> Result<(), WdaError> {
        self.request("POST", "/wda/homescreen", None).await.map(|_| ())
    }

    /// Home through a HID event, for the App Switcher on phones with a Home button.
    pub async fn hid_home(&mut self) -> Result<(), WdaError> {
        let body = json!({"page": HID_PAGE_CONSUMER, "usage": HID_USAGE_HOME, "duration": 0.05});
        self.session_call("POST", "/wda/performIoHidEvent", Some(body)).await.map(|_| ())
    }

    pub async fn type_text(&mut self, text: &str) -> Result<(), WdaError> {
        if text.is_empty() {
            return Ok(());
        }
        let chars: Vec<String> = text.chars().map(String::from).collect();
        self.session_call("POST", "/wda/keys", Some(json!({"value": chars}))).await.map(|_| ())
    }

    /// `name` is a WDA hardware button: "home", "volumeUp", "volumeDown".
    pub async fn press_button(&mut self, name: &str) -> Result<(), WdaError> {
        self.session_call("POST", "/wda/pressButton", Some(json!({"name": name}))).await.map(|_| ())
    }

    pub async fn lock(&mut self) -> Result<(), WdaError> {
        self.session_call("POST", "/wda/lock", None).await.map(|_| ())
    }

    pub async fn unlock(&mut self) -> Result<(), WdaError> {
        self.session_call("POST", "/wda/unlock", None).await.map(|_| ())
    }

    /// PNG screenshot of the screen.
    pub async fn screenshot(&mut self) -> Result<Vec<u8>, WdaError> {
        let payload = self.request("GET", "/screenshot", None).await?;
        let b64 = payload
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| WdaError::transport("screenshot answer has no image"))?;
        decode_base64(b64).ok_or_else(|| WdaError::transport("screenshot is not valid base64"))
    }
}

fn first_line(s: &str) -> String {
    s.trim().lines().next().unwrap_or("").chars().take(200).collect()
}

fn describe_io(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        ConnectionRefused => "connection refused".into(),
        TimedOut => "timed out".into(),
        ConnectionReset | ConnectionAborted | BrokenPipe => "connection lost".into(),
        _ => e.to_string(),
    }
}

/// True when `raw` holds a whole HTTP response: headers plus `Content-Length` bytes, or a chunked body up to its
/// last chunk. A response with neither is complete only when the connection closes.
fn response_complete(raw: &[u8]) -> bool {
    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let body = &raw[split + 4..];
    let mut length = None;
    let mut chunked = false;
    for line in head.lines() {
        if let Some(v) = line.strip_prefix("content-length:") {
            length = v.trim().parse::<usize>().ok();
        } else if line.starts_with("transfer-encoding:") && line.contains("chunked") {
            chunked = true;
        }
    }
    if chunked {
        return body.ends_with(b"0\r\n\r\n");
    }
    length.is_some_and(|n| body.len() >= n)
}

/// Why the readiness check failed, in words the person can act on.
pub fn why_not_answering(err: &WdaError) -> String {
    let m = err.message.as_str();
    if m.contains("connection refused") || m.contains("connection lost") || m.contains("closed without an answer") {
        format!("The USB forward cannot reach WebDriverAgent on the phone ({m}). Reconnect the cable, then press Restart.")
    } else if m.contains("timed out") {
        "WebDriverAgent accepted the connection but did not answer in time. Keep the iPhone unlocked, then press Restart.".to_string()
    } else if m.contains("not an HTTP answer") {
        format!("Something answered on the WebDriverAgent port that is not WebDriverAgent ({m}).")
    } else {
        format!("WebDriverAgent could not be reached: {m}")
    }
}

/// Split an HTTP/1.1 response (`Connection: close`) into status and JSON body. Handles
/// `Content-Length` and chunked bodies.
fn parse_response(method: &str, path: &str, raw: &[u8]) -> Result<(u16, Value), WdaError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| WdaError::transport(format!("{method} {path} -> connection closed without an answer")))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| WdaError::transport(format!("{method} {path} -> not an HTTP answer")))?;
    let chunked = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = &raw[split + 4..];
    let body = if chunked { dechunk(body) } else { body.to_vec() };
    let value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice::<Value>(&body).unwrap_or_else(|_| json!({}))
    };
    let value = if value.is_object() { value } else { json!({ "value": value }) };
    Ok((status, value))
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = data.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&data[..eol])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok());
        let Some(size) = size else { break };
        if size == 0 || data.len() < eol + 2 + size {
            break;
        }
        out.extend_from_slice(&data[eol + 2..eol + 2 + size]);
        data = &data[(eol + 2 + size + 2).min(data.len())..];
    }
    out
}

/// Standard base64 (WDA screenshots). Ignores whitespace; None on any other bad byte.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    type Log = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// A fake WDA: answers each request with `respond(method, path)` -> (status, body), and
    /// records `(method, path, json body)`.
    async fn fake_wda(respond: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (u16, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let log: Log = Arc::default();
        let seen = log.clone();
        let respond = Arc::new(respond);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let (seen, respond) = (seen.clone(), respond.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = s.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..p]).to_string();
                            let len = head
                                .lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                                .unwrap_or(0);
                            if buf.len() >= p + 4 + len {
                                let mut first = head.lines().next().unwrap().split_whitespace();
                                let (m, path) = (first.next().unwrap().to_string(), first.next().unwrap().to_string());
                                let body = serde_json::from_slice(&buf[p + 4..p + 4 + len]).unwrap_or(Value::Null);
                                let (status, text) = respond(&m, &path);
                                seen.lock().unwrap().push((m, path, body));
                                let resp = format!(
                                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                                    text.len()
                                );
                                let _ = s.write_all(resp.as_bytes()).await;
                                return;
                            }
                        }
                    }
                });
            }
        });
        (port, log)
    }

    fn ok_wda(path: &str, method: &str) -> (u16, String) {
        match (method, path) {
            ("POST", "/session") => (200, r#"{"value":{"sessionId":"S1","capabilities":{}},"sessionId":"S1"}"#.into()),
            ("GET", "/session/S1/window/size") => (200, r#"{"value":{"width":393,"height":852}}"#.into()),
            ("GET", "/screenshot") => (200, r#"{"value":"aGVsbG8="}"#.into()),
            _ => (200, r#"{"value":null}"#.into()),
        }
    }

    #[tokio::test]
    async fn opens_a_session_and_reads_the_size_once() {
        let (port, log) = fake_wda(|m, p| ok_wda(p, m)).await;
        let mut wda = Wda::new("127.0.0.1", port);
        assert_eq!(wda.window_size(false).await.unwrap(), (393.0, 852.0));
        assert_eq!(wda.window_size(false).await.unwrap(), (393.0, 852.0));
        let paths: Vec<String> = log.lock().unwrap().iter().map(|(_, p, _)| p.clone()).collect();
        assert_eq!(paths.iter().filter(|p| *p == "/session/S1/window/size").count(), 1, "cached: {paths:?}");
        assert_eq!(paths[0], "/session");
    }

    #[tokio::test]
    async fn tap_and_swipe_send_w3c_pointer_actions() {
        let (port, log) = fake_wda(|m, p| ok_wda(p, m)).await;
        let mut wda = Wda::new("127.0.0.1", port);
        wda.tap(100.4, 200.6, 40).await.unwrap();
        wda.swipe((10.0, 20.0), (30.0, 40.0), 250).await.unwrap();
        let log = log.lock().unwrap();
        let actions: Vec<&Value> = log.iter().filter(|(_, p, _)| p == "/session/S1/actions").map(|(_, _, b)| b).collect();
        assert_eq!(actions.len(), 2);
        let tap = &actions[0]["actions"][0]["actions"];
        assert_eq!(tap[0], json!({"type": "pointerMove", "duration": 0, "x": 100.0, "y": 201.0}));
        assert_eq!(tap[2], json!({"type": "pause", "duration": 40}));
        let swipe = &actions[1]["actions"][0]["actions"];
        assert_eq!(swipe[2]["duration"], 250);
        assert_eq!(swipe[2]["x"], 30.0);
        assert_eq!(actions[0]["actions"][0]["parameters"]["pointerType"], "touch");
    }

    #[tokio::test]
    async fn a_lost_session_is_reopened_once() {
        let calls = Arc::new(Mutex::new(0));
        let seen = calls.clone();
        let (port, log) = fake_wda(move |m, p| {
            if p.ends_with("/wda/keys") {
                let mut n = seen.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    return (404, r#"{"value":{"error":"invalid session id","message":"gone"}}"#.into());
                }
            }
            ok_wda(p, m)
        })
        .await;
        let mut wda = Wda::new("127.0.0.1", port);
        wda.type_text("hi").await.unwrap();
        let log = log.lock().unwrap();
        assert_eq!(log.iter().filter(|(_, p, _)| p == "/session").count(), 2);
        let keys = log.iter().rev().find(|(_, p, _)| p.ends_with("/wda/keys")).unwrap();
        assert_eq!(keys.2, json!({"value": ["h", "i"]}));
    }

    #[tokio::test]
    async fn errors_carry_the_w3c_code_and_first_message_line() {
        let (port, _) = fake_wda(|m, p| {
            if p.ends_with("/wda/lock") {
                (500, r#"{"value":{"error":"unknown error","message":"cannot lock\nstack"}}"#.into())
            } else {
                ok_wda(p, m)
            }
        })
        .await;
        let mut wda = Wda::new("127.0.0.1", port);
        let err = wda.lock().await.unwrap_err();
        assert_eq!(err.status, Some(500));
        assert_eq!(err.error.as_deref(), Some("unknown error"));
        assert!(err.message.contains("cannot lock") && !err.message.contains("stack"), "{}", err.message);
    }

    #[tokio::test]
    async fn screenshot_decodes_base64() {
        let (port, _) = fake_wda(|m, p| ok_wda(p, m)).await;
        assert_eq!(Wda::new("127.0.0.1", port).screenshot().await.unwrap(), b"hello");
    }

    #[tokio::test]
    async fn nothing_listening_is_a_clear_transport_error() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let err = Wda::new("127.0.0.1", port).status().await.unwrap_err();
        assert_eq!(err.status, None);
        assert!(err.message.contains("connection refused"), "{}", err.message);
    }

    #[test]
    fn a_response_is_complete_by_its_own_length() {
        assert!(!response_complete(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nab"));
        assert!(response_complete(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabcde"));
        assert!(!response_complete(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n"));
        assert!(response_complete(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n"));
        assert!(!response_complete(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n"));
        assert!(!response_complete(b"HTTP/1.1 200 OK\r\n\r\nno length: only the close ends it"));
    }

    #[test]
    fn failures_are_explained() {
        let e = |m: &str| WdaError { message: m.into(), status: None, error: None };
        assert!(why_not_answering(&e("GET /status -> connection refused")).contains("USB forward"));
        assert!(why_not_answering(&e("GET /status -> timed out")).contains("did not answer in time"));
        assert!(why_not_answering(&e("GET /status -> not an HTTP answer")).contains("not WebDriverAgent"));
    }

    /// WDA's server keeps the connection open after it answers (the pipe through the USB forward stays open
    /// too): the client must stop at the end of the body, not wait for the socket to close.
    async fn keep_open_server(chunked: bool) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let body = r#"{"value":{"ready":true},"sessionId":"S9"}"#;
                    let resp = if chunked {
                        format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len())
                    } else {
                        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                    };
                    let _ = s.write_all(resp.as_bytes()).await;
                    // Never closes: hold the socket open like WDA does.
                    tokio::time::sleep(Duration::from_secs(30)).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn an_answer_on_a_connection_that_stays_open_is_read_at_once() {
        for chunked in [false, true] {
            let port = keep_open_server(chunked).await;
            let started = std::time::Instant::now();
            let value = Wda::new("127.0.0.1", port).with_timeout(Duration::from_secs(5)).status().await.expect("status answers");
            assert_eq!(value["ready"], true, "chunked={chunked}");
            assert!(started.elapsed() < Duration::from_secs(2), "did not wait for the close: {:?}", started.elapsed());
        }
    }

    #[tokio::test]
    async fn a_server_that_accepts_and_stays_silent_times_out_with_a_clear_message() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = listener.accept().await {
                held.push(s);
            }
        });
        let err = Wda::new("127.0.0.1", port).with_timeout(Duration::from_millis(300)).status().await.unwrap_err();
        assert!(err.message.contains("timed out"), "{}", err.message);
        assert!(why_not_answering(&err).contains("did not answer in time"));
    }

    #[test]
    fn parses_chunked_bodies() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"val\r\n9\r\nue\":null}\r\n0\r\n\r\n";
        let (status, v) = parse_response("GET", "/x", raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(v, json!({"value": null}));
    }
}
