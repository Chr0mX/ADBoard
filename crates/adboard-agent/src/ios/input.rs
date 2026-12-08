//! Taps, swipes, typing and the buttons on an iPhone, through WebDriverAgent.
//!
//! WebDriverAgent plays a whole gesture per request: there is no live finger. A mouse press is therefore
//! remembered (`Finger`) and the gesture is sent when the button is released: a tap, a long press or a swipe,
//! with the time the person took. Moves in between are ignored. This is the same compromise the reference
//! project documents ("no live drag").

use super::manager::IosManager;
use super::runner::{PhoneHandle, Step};
use super::wda::Wda;
use adboard_protocol::{GestureStroke, NavActionType, PointerPhase};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A finger that is down: where (0..1 of the picture) and since when.
#[derive(Debug, Clone, Copy)]
pub struct Finger {
    pub x: f64,
    pub y: f64,
    pub at: Instant,
}

/// What a press and release add up to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Tap { x: f64, y: f64 },
    LongPress { x: f64, y: f64, hold_ms: u32 },
    Swipe { from: (f64, f64), to: (f64, f64), ms: u32 },
}

/// Movement under this many points is still a tap.
const SLOP_POINTS: f64 = 10.0;
/// Held this long without moving is a long press.
const LONG_PRESS: Duration = Duration::from_millis(500);

/// Decide the gesture. `down` and `up` are normalised, `size` is the screen in points, `held` how long the
/// button was down. The result is in points.
pub fn decide(down: (f64, f64), up: (f64, f64), held: Duration, size: (f64, f64)) -> Action {
    let pt = |p: (f64, f64)| (p.0.clamp(0.0, 1.0) * size.0, p.1.clamp(0.0, 1.0) * size.1);
    let (a, b) = (pt(down), pt(up));
    let dist = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    if dist < SLOP_POINTS {
        if held >= LONG_PRESS {
            Action::LongPress { x: b.0, y: b.1, hold_ms: held.as_millis().min(3000) as u32 }
        } else {
            Action::Tap { x: b.0, y: b.1 }
        }
    } else {
        Action::Swipe { from: a, to: b, ms: held.as_millis().clamp(60, 1500) as u32 }
    }
}

/// Phones with a Home button are 16:9 (667/375 = 1.78); Face ID phones are about 19.5:9 (2.17).
pub fn has_home_button(size: (f64, f64)) -> bool {
    let (long, short) = if size.0 > size.1 { (size.0, size.1) } else { (size.1, size.0) };
    short > 0.0 && long / short < 2.0
}

/// An Android keycode from the browser keyboard, as the text WebDriverAgent types. None: no iPhone equivalent.
pub fn key_text(keycode: u32) -> Option<&'static str> {
    match keycode {
        66 | 160 => Some("\n"),
        67 => Some("\u{8}"),
        61 => Some("\t"),
        62 => Some(" "),
        _ => None,
    }
}

impl IosManager {
    /// The phone's native session, when it runs on the native backend and streams.
    fn native_link(&self, serial: &str) -> Option<super::runner::NativeLink> {
        self.handle(serial)?.native.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// An error for a native phone whose session is not up yet (so its input is not sent to WebDriverAgent).
    fn native_not_ready(&self, serial: &str) -> Option<String> {
        let handle = self.handle(serial)?;
        if self.backend_of(serial) == Some(super::manager::Backend::Native) && handle.native.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            return Some(format!("the iPhone is not streaming yet: {}", handle.snapshot().message));
        }
        None
    }

    /// The phone's ready WebDriverAgent handle, or why not.
    fn ready_handle(&self, serial: &str) -> Result<Arc<PhoneHandle>, String> {
        let handle = self.handle(serial).ok_or_else(|| "this iPhone is not connected".to_string())?;
        let state = handle.snapshot();
        if state.step != Step::Ready {
            return Err(format!("WebDriverAgent is not ready yet: {}", state.message));
        }
        Ok(handle)
    }

    async fn with_wda<T>(
        &self,
        serial: &str,
        work: impl for<'a> FnOnce(&'a mut Wda, (f64, f64)) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, String>> + Send + 'a>>,
    ) -> Result<T, String> {
        let handle = self.ready_handle(serial)?;
        let mut guard = handle.wda.lock().await;
        let wda = guard.as_mut().ok_or_else(|| "WebDriverAgent is not running on this iPhone yet".to_string())?;
        let known = *handle.size.lock().unwrap_or_else(|e| e.into_inner());
        let size = match known {
            Some(size) => size,
            None => wda.window_size(false).await.map_err(|e| e.to_string())?,
        };
        work(wda, size).await
    }

    /// A tap at a normalised point.
    pub async fn tap(&self, serial: &str, nx: f64, ny: f64) -> Result<(), String> {
        if let Some(link) = self.native_link(serial) {
            return super::native::input::tap(&link.control, nx, ny).await;
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        self.with_wda(serial, move |wda, size| {
            Box::pin(async move {
                let (x, y) = (nx.clamp(0.0, 1.0) * size.0, ny.clamp(0.0, 1.0) * size.1);
                wda.tap(x, y, 40).await.map_err(|e| e.to_string())
            })
        })
        .await
    }

    /// One mouse event on the picture. Down is remembered; Up sends the gesture; the rest is ignored.
    pub async fn pointer(&self, serial: &str, phase: PointerPhase, nx: f64, ny: f64) -> Result<(), String> {
        let handle = self.handle(serial).ok_or_else(|| "this iPhone is not connected".to_string())?;
        if let Some(link) = self.native_link(serial) {
            // Native: the finger follows the pointer live.
            let mut finger = handle.finger.lock().unwrap_or_else(|e| e.into_inner());
            let mut down = finger.is_some();
            let r = super::native::input::pointer(&link.control, phase, nx, ny, &mut down);
            *finger = down.then(|| Finger { x: nx, y: ny, at: Instant::now() });
            return r;
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        match phase {
            PointerPhase::Down => {
                *handle.finger.lock().unwrap_or_else(|e| e.into_inner()) = Some(Finger { x: nx, y: ny, at: Instant::now() });
                Ok(())
            }
            PointerPhase::Up => {
                let finger = handle.finger.lock().unwrap_or_else(|e| e.into_inner()).take();
                let Some(finger) = finger else { return Ok(()) };
                let held = finger.at.elapsed();
                self.with_wda(serial, move |wda, size| {
                    Box::pin(async move {
                        match decide((finger.x, finger.y), (nx, ny), held, size) {
                            Action::Tap { x, y } => wda.tap(x, y, 40).await,
                            Action::LongPress { x, y, hold_ms } => wda.long_press(x, y, hold_ms).await,
                            Action::Swipe { from, to, ms } => wda.swipe(from, to, ms).await,
                        }
                        .map_err(|e| e.to_string())
                    })
                })
                .await
            }
            PointerPhase::Cancel | PointerPhase::Leave => {
                *handle.finger.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(())
            }
            PointerPhase::Move | PointerPhase::Hover => Ok(()),
        }
    }

    /// A one-finger gesture (macros, swipes from the page). More fingers are not supported through WebDriverAgent here.
    pub async fn gesture(&self, serial: &str, strokes: &[GestureStroke]) -> Result<(), String> {
        if let Some(link) = self.native_link(serial) {
            return super::native::input::gesture(&link.control, strokes).await;
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        if strokes.len() != 1 {
            return Err("multi-finger gestures are not supported on an iPhone yet".into());
        }
        let stroke = strokes[0].clone();
        if stroke.start_ms > 0 {
            tokio::time::sleep(Duration::from_millis(u64::from(stroke.start_ms))).await;
        }
        self.with_wda(serial, move |wda, size| {
            Box::pin(async move {
                let points: Vec<(f64, f64)> = stroke
                    .points
                    .iter()
                    .map(|p| (p.x.clamp(0.0, 1.0) * size.0, p.y.clamp(0.0, 1.0) * size.1))
                    .collect();
                wda.stroke(&points, stroke.duration_ms.max(10)).await.map_err(|e| e.to_string())
            })
        })
        .await
    }

    /// The Back / Home / Recent / volume / Power buttons of the page.
    pub async fn nav(&self, serial: &str, action: NavActionType) -> Result<(), String> {
        if let Some(link) = self.native_link(serial) {
            return super::native::input::nav(&link.control, action).await;
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        self.with_wda(serial, move |wda, size| {
            Box::pin(async move {
                let r = match action {
                    NavActionType::Home => wda.home().await,
                    NavActionType::VolumeUp => wda.press_button("volumeUp").await,
                    NavActionType::VolumeDown => wda.press_button("volumeDown").await,
                    NavActionType::Power => wda.lock().await,
                    NavActionType::Mute | NavActionType::Wake => Err(super::wda::WdaError { message: "Mute and Wake need the native iPhone backend (iOS 27 and later)".into(), status: None, error: None }),
                    // iOS has no Back button: the edge swipe goes back in most apps.
                    NavActionType::Back => wda.swipe((2.0, size.1 * 0.5), (size.0 * 0.6, size.1 * 0.5), 250).await,
                    NavActionType::Recent => {
                        if has_home_button(size) {
                            // Double press of the Home button.
                            match wda.hid_home().await {
                                Ok(()) => {
                                    tokio::time::sleep(Duration::from_millis(80)).await;
                                    wda.hid_home().await
                                }
                                Err(e) => Err(e),
                            }
                        } else {
                            wda.swipe_hold((size.0 * 0.5, size.1 - 2.0), (size.0 * 0.5, size.1 * 0.55), 350, 500).await
                        }
                    }
                };
                r.map_err(|e| e.to_string())
            })
        })
        .await
    }

    /// Type text into the focused field.
    pub async fn type_text(&self, serial: &str, text: &str) -> Result<(), String> {
        if let Some(link) = self.native_link(serial) {
            return super::native::input::type_text(&link.control, text).await.map(|_| ());
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        let text = text.to_string();
        self.with_wda(serial, move |wda, _| Box::pin(async move { wda.type_text(&text).await.map_err(|e| e.to_string()) })).await
    }

    /// A key from the browser (Android keycode): Enter, Backspace, Tab and Space only. Key up is ignored.
    pub async fn key(&self, serial: &str, action: u8, keycode: u32) -> Result<(), String> {
        if let Some(link) = self.native_link(serial) {
            return super::native::input::key(&link.control, action, keycode);
        }
        if let Some(why) = self.native_not_ready(serial) {
            return Err(why);
        }
        if action != 0 {
            return Ok(());
        }
        match key_text(keycode) {
            Some(text) => self.type_text(serial, text).await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ios::pmd3::UsbPhone;
    use serde_json::Value;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn a_press_and_release_becomes_a_tap_a_long_press_or_a_swipe() {
        let size = (393.0, 852.0);
        let ms = Duration::from_millis;
        assert_eq!(decide((0.5, 0.5), (0.5, 0.5), ms(80), size), Action::Tap { x: 196.5, y: 426.0 });
        assert!(matches!(decide((0.5, 0.5), (0.501, 0.5), ms(120), size), Action::Tap { .. }), "a tiny shake is still a tap");
        assert!(matches!(decide((0.5, 0.5), (0.5, 0.5), ms(800), size), Action::LongPress { hold_ms: 800, .. }));
        assert!(matches!(decide((0.5, 0.5), (0.5, 0.5), ms(9000), size), Action::LongPress { hold_ms: 3000, .. }));
        match decide((0.5, 0.8), (0.5, 0.2), ms(10), size) {
            Action::Swipe { from, to, ms } => {
                assert_eq!((from.1, to.1), (0.8 * 852.0, 0.2 * 852.0));
                assert_eq!(ms, 60, "the time is kept within 60 to 1500 ms");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(decide((0.0, 0.0), (1.0, 1.0), ms(9000), size), Action::Swipe { ms: 1500, .. }));
    }

    #[test]
    fn home_button_phones_are_told_apart_by_shape() {
        assert!(has_home_button((375.0, 667.0)));
        assert!(!has_home_button((393.0, 852.0)));
        assert!(!has_home_button((852.0, 393.0)), "landscape too");
    }

    #[test]
    fn browser_keys_map_to_typed_characters() {
        assert_eq!(key_text(66), Some("\n"));
        assert_eq!(key_text(67), Some("\u{8}"));
        assert_eq!(key_text(29), None);
    }

    type Log = Arc<Mutex<Vec<(String, Value)>>>;

    /// A fake WDA that records `(path, json body)` and answers 200 to everything (a session for POST /session).
    async fn fake_wda() -> (u16, Log) {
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

    async fn ready_phone(udid: &str, port: u16, size: (f64, f64)) -> Arc<IosManager> {
        let mgr = IosManager::new();
        let handle = PhoneHandle::new();
        {
            let mut s = handle.state.lock().unwrap();
            s.step = Step::Ready;
            s.wda_port = Some(port);
        }
        *handle.size.lock().unwrap() = Some(size);
        *handle.wda.lock().await = Some(Wda::new("127.0.0.1", port));
        let phone = UsbPhone { udid: udid.into(), name: "T".into(), product_type: String::new(), version: "17.5".into(), trusted: true };
        mgr.add_for_test(phone, handle);
        mgr
    }

    fn actions(log: &Log) -> Vec<Value> {
        log.lock().unwrap().iter().filter(|(p, _)| p.ends_with("/actions")).map(|(_, b)| b["actions"][0]["actions"].clone()).collect()
    }

    #[tokio::test]
    async fn a_click_taps_and_a_drag_swipes_in_points_when_the_button_is_released() {
        let (port, log) = fake_wda().await;
        let mgr = ready_phone("IOS-INPUT-1", port, (393.0, 852.0)).await;
        mgr.pointer("IOS-INPUT-1", PointerPhase::Down, 0.5, 0.5).await.unwrap();
        mgr.pointer("IOS-INPUT-1", PointerPhase::Move, 0.5, 0.4).await.unwrap();
        assert!(actions(&log).is_empty(), "nothing is sent while the button is down");
        mgr.pointer("IOS-INPUT-1", PointerPhase::Up, 0.5, 0.5).await.unwrap();
        mgr.pointer("IOS-INPUT-1", PointerPhase::Down, 0.5, 0.8).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        mgr.pointer("IOS-INPUT-1", PointerPhase::Up, 0.5, 0.2).await.unwrap();
        let sent = actions(&log);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0][0], serde_json::json!({"type": "pointerMove", "duration": 0, "x": 197.0, "y": 426.0}));
        assert_eq!(sent[0][2]["type"], "pause");
        assert_eq!((sent[1][0]["y"].as_f64(), sent[1][2]["y"].as_f64()), (Some(682.0), Some(170.0)));
        assert!(sent[1][2]["duration"].as_u64().unwrap() >= 150, "the swipe takes as long as the drag did");
        mgr.pointer("IOS-INPUT-1", PointerPhase::Up, 0.1, 0.1).await.unwrap();
        assert_eq!(actions(&log).len(), 2, "an Up without a Down sends nothing");
        crate::ios::unregister_serial("IOS-INPUT-1");
    }

    #[tokio::test]
    async fn buttons_typing_and_keys_reach_webdriveragent() {
        let (port, log) = fake_wda().await;
        let mgr = ready_phone("IOS-INPUT-2", port, (393.0, 852.0)).await;
        mgr.nav("IOS-INPUT-2", NavActionType::Home).await.unwrap();
        mgr.nav("IOS-INPUT-2", NavActionType::VolumeUp).await.unwrap();
        mgr.nav("IOS-INPUT-2", NavActionType::Back).await.unwrap();
        mgr.nav("IOS-INPUT-2", NavActionType::Recent).await.unwrap();
        mgr.type_text("IOS-INPUT-2", "hi").await.unwrap();
        mgr.key("IOS-INPUT-2", 0, 67).await.unwrap();
        mgr.key("IOS-INPUT-2", 1, 67).await.unwrap();
        mgr.key("IOS-INPUT-2", 0, 29).await.unwrap();
        let paths: Vec<String> = log.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
        assert!(paths.contains(&"/wda/homescreen".to_string()));
        let l = log.lock().unwrap();
        assert!(l.iter().any(|(p, b)| p.ends_with("/wda/pressButton") && b["name"] == "volumeUp"));
        let keys: Vec<&Value> = l.iter().filter(|(p, _)| p.ends_with("/wda/keys")).map(|(_, b)| &b["value"]).collect();
        assert_eq!(keys, vec![&serde_json::json!(["h", "i"]), &serde_json::json!(["\u{8}"])], "key up and unknown keys send nothing");
        let swipes: Vec<&Value> = l.iter().filter(|(p, _)| p.ends_with("/actions")).map(|(_, b)| &b["actions"][0]["actions"]).collect();
        assert_eq!(swipes[0][0]["x"], 2.0, "Back is an edge swipe from the left");
        assert_eq!(swipes[1][3]["type"], "pause", "Recent holds at the end of the swipe up");
        crate::ios::unregister_serial("IOS-INPUT-2");
    }

    #[tokio::test]
    async fn a_one_finger_gesture_follows_its_path_and_more_fingers_are_refused() {
        let (port, log) = fake_wda().await;
        let mgr = ready_phone("IOS-INPUT-3", port, (400.0, 800.0)).await;
        let p = |x, y| adboard_protocol::NormalizedPoint { x, y };
        let one = GestureStroke { pointer: 0, start_ms: 0, duration_ms: 300, points: vec![p(0.5, 0.9), p(0.5, 0.5), p(0.5, 0.1)] };
        mgr.gesture("IOS-INPUT-3", &[one.clone()]).await.unwrap();
        let sent = actions(&log);
        assert_eq!(sent[0].as_array().unwrap().len(), 5, "move, down, two timed moves, up");
        assert_eq!(sent[0][3]["duration"], 150);
        assert_eq!(sent[0][3]["y"], 80.0);
        assert!(mgr.gesture("IOS-INPUT-3", &[one.clone(), one]).await.unwrap_err().contains("multi-finger"));
        crate::ios::unregister_serial("IOS-INPUT-3");
    }

    #[tokio::test]
    async fn input_says_why_when_the_phone_is_not_ready() {
        let mgr = IosManager::new();
        assert!(mgr.tap("nope", 0.5, 0.5).await.unwrap_err().contains("not connected"));
        let (port, _) = fake_wda().await;
        let mgr = ready_phone("IOS-INPUT-4", port, (393.0, 852.0)).await;
        mgr.handle("IOS-INPUT-4").unwrap().state.lock().unwrap().step = Step::Mounting;
        mgr.handle("IOS-INPUT-4").unwrap().state.lock().unwrap().message = "Mounting".into();
        assert!(mgr.tap("IOS-INPUT-4", 0.5, 0.5).await.unwrap_err().contains("not ready yet: Mounting"));
        crate::ios::unregister_serial("IOS-INPUT-4");
    }

    /// A phone on the native backend (iOS 27): input goes to its session as commands, never to WebDriverAgent;
    /// before the session streams the error says so.
    #[tokio::test]
    async fn a_native_phone_sends_touch_and_keys_to_its_session() {
        use crate::ios::native::session::{Command, Control};
        let mgr = IosManager::new();
        let handle = PhoneHandle::new();
        handle.state.lock().unwrap().step = Step::Ready;
        let phone = UsbPhone { udid: "IOS-NATIVE-IN".into(), name: "T".into(), product_type: String::new(), version: "27.0.1".into(), trusted: true };
        mgr.add_for_test(phone, handle.clone());
        assert_eq!(mgr.backend_of("IOS-NATIVE-IN"), Some(crate::ios::manager::Backend::Native));
        // The session is not up yet.
        handle.state.lock().unwrap().message = "Opening the CoreDevice tunnel".into();
        let err = mgr.tap("IOS-NATIVE-IN", 0.5, 0.5).await.unwrap_err();
        assert!(err.contains("not streaming yet") && err.contains("tunnel"), "{err}");
        // The session streams.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        *handle.native.lock().unwrap() = Some(crate::ios::runner::NativeLink { control: Control::new(tx), feed: crate::ios::native::feed::HevcFeed::new() });
        mgr.pointer("IOS-NATIVE-IN", PointerPhase::Down, 0.5, 0.5).await.unwrap();
        mgr.pointer("IOS-NATIVE-IN", PointerPhase::Move, 0.5, 0.4).await.unwrap();
        mgr.pointer("IOS-NATIVE-IN", PointerPhase::Up, 0.5, 0.4).await.unwrap();
        mgr.key("IOS-NATIVE-IN", 0, 66).await.unwrap();
        let mut seen = Vec::new();
        while let Ok(c) = rx.try_recv() {
            seen.push(match c {
                Command::Touch(v) => format!("touch:{}", v[0].touching),
                Command::Key { usage, down } => format!("key:{usage}:{down}"),
                _ => "other".into(),
            });
        }
        assert_eq!(seen, ["touch:true", "touch:true", "touch:false", "key:40:true"]);
        crate::ios::unregister_serial("IOS-NATIVE-IN");
    }
}
