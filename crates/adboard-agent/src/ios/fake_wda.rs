//! Tests only: a WebDriverAgent that writes down what it is asked, and an iPhone on iOS 17 that uses it.

use super::pmd3::UsbPhone;
use super::runner::{PhoneHandle, Step};
use super::wda::Wda;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// `(path, json body)` of every request, in order.
pub(crate) type Log = Arc<Mutex<Vec<(String, Value)>>>;

/// Answers 200 to everything (a session for `POST /session`). Returns its port and what it was asked.
pub(crate) async fn fake_wda() -> (u16, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let seen = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else { return };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&buf[..p]).to_string();
                    let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    if buf.len() < p + 4 + len {
                        continue;
                    }
                    let path = head.lines().next().unwrap().split_whitespace().nth(1).unwrap().to_string();
                    let body = serde_json::from_slice(&buf[p + 4..p + 4 + len]).unwrap_or(Value::Null);
                    seen.lock().unwrap().push((path.clone(), body));
                    let reply = if path == "/session" { r#"{"sessionId":"S1","value":{"sessionId":"S1"}}"# } else { r#"{"value":null}"# };
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).as_bytes()).await;
                    return;
                }
            });
        }
    });
    (port, log)
}

/// An iPhone whose WebDriverAgent is up on `port`, with a screen of `size` points.
pub(crate) async fn ready_handle(port: u16, size: (f64, f64)) -> Arc<PhoneHandle> {
    let handle = PhoneHandle::new();
    {
        let mut s = handle.state.lock().unwrap();
        s.step = Step::Ready;
        s.wda_port = Some(port);
    }
    *handle.size.lock().unwrap() = Some(size);
    *handle.wda.lock().await = Some(Wda::new("127.0.0.1", port));
    handle
}

/// iOS 17: driven through WebDriverAgent.
pub(crate) fn older_phone(udid: &str) -> UsbPhone {
    UsbPhone { udid: udid.into(), name: "T".into(), product_type: String::new(), version: "17.5".into(), trusted: true }
}
