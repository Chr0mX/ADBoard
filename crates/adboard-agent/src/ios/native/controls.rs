//! The phone's system controls as HID sequences: Home, Back, App Switcher, Volume Up/Down, Mute, Lock and Wake.
//!
//! Two separate dispatch paths, as on the phone itself:
//! - **Consumer Control** (HID usage page 0x0C) for the hardware keys: a button down, a hold, a button up.
//! - **Touchscreen** for the system gestures that replace the Home button on a Face ID iPhone: a finger that goes
//!   down at an edge, moves along a path and lifts.
//!
//! A control is first turned into a `Plan` (pure, tested), then `execute`d by the session thread one at a time, so
//! two controls never interleave on the wire. Every exit path of `execute` releases what it pressed: a failed
//! write, an error half way through a swipe, a hold that is cut short.
//!
//! Touch coordinates are the screen's normalised 0..=65535 space. The gesture paths below are written for the
//! screen as the person sees it and turned into the phone's own (portrait) space by `Orientation::to_native`.
//! (Developed from the public HID usage tables and the `idevice` crate's HID API; not from iPhone Link's code.)

use super::session::Contact;
use std::time::Duration;

/// HID usage page: Consumer Control.
pub const CONSUMER_PAGE: u64 = 0x0C;
pub const USAGE_POWER: u64 = 0x0030;
pub const USAGE_WAKE: u64 = 0x0040;
pub const USAGE_MUTE: u64 = 0x00E2;
pub const USAGE_VOLUME_UP: u64 = 0x00E9;
pub const USAGE_VOLUME_DOWN: u64 = 0x00EA;

/// How long a hardware key is held. A tap of a volume key or mute is short; Lock is a firm press.
pub const KEY_TAP_MS: u64 = 80;
pub const LOCK_HOLD_MS: u64 = 500;

/// Home: from near the bottom edge, centred, to the middle of the screen, fast enough that the phone does not
/// read it as the App Switcher.
pub const HOME_START: (u16, u16) = (32768, 65500);
pub const HOME_END: (u16, u16) = (32768, 26000);
pub const HOME_STEPS: u32 = 6;
pub const HOME_STEP_MS: u64 = 12;

/// Back: from the left edge to the right, at mid height.
pub const BACK_START: (u16, u16) = (2200, 32768);
pub const BACK_END: (u16, u16) = (38000, 32768);
pub const BACK_STEPS: u32 = 10;
pub const BACK_STEP_MS: u64 = 16;

/// App Switcher: from near the bottom edge, centred, up to about the middle, then a hold before letting go.
pub const SWITCHER_START: (u16, u16) = (32768, 64500);
pub const SWITCHER_END: (u16, u16) = (32768, 34000);
pub const SWITCHER_STEPS: u32 = 12;
pub const SWITCHER_STEP_MS: u64 = 14;
pub const SWITCHER_HOLD_MS: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemControl {
    Home,
    Back,
    AppSwitcher,
    VolumeUp,
    VolumeDown,
    Mute,
    Lock,
    Wake,
}

impl SystemControl {
    pub fn name(self) -> &'static str {
        match self {
            SystemControl::Home => "Home",
            SystemControl::Back => "Back",
            SystemControl::AppSwitcher => "App Switcher",
            SystemControl::VolumeUp => "Volume Up",
            SystemControl::VolumeDown => "Volume Down",
            SystemControl::Mute => "Mute",
            SystemControl::Lock => "Lock",
            SystemControl::Wake => "Wake",
        }
    }
}

/// How the screen is turned, as the person sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Portrait,
    PortraitUpsideDown,
    /// Turned a quarter turn counter-clockwise (the top of the phone points left).
    LandscapeLeft,
    /// Turned a quarter turn clockwise (the top of the phone points right).
    LandscapeRight,
}

impl Orientation {
    pub fn is_landscape(self) -> bool {
        matches!(
            self,
            Orientation::LandscapeLeft | Orientation::LandscapeRight
        )
    }

    /// From the picture's shape, plus the last rotation the phone reported (which tells left from right).
    pub fn from_picture(width: u32, height: u32, hint: Orientation) -> Orientation {
        if width > height {
            if hint.is_landscape() {
                hint
            } else {
                Orientation::LandscapeLeft
            }
        } else if hint == Orientation::PortraitUpsideDown {
            hint
        } else {
            Orientation::Portrait
        }
    }

    /// From the orientation text the phone sends after a rotation ("landscapeLeft", "LandscapeRight", ...).
    pub fn from_text(text: &str) -> Option<Orientation> {
        match text.to_ascii_lowercase().as_str() {
            "portrait" => Some(Orientation::Portrait),
            "portraitupsidedown" => Some(Orientation::PortraitUpsideDown),
            "landscapeleft" => Some(Orientation::LandscapeLeft),
            "landscaperight" => Some(Orientation::LandscapeRight),
            _ => None,
        }
    }

    /// A point on the screen as the person sees it (0..=65535 in x and y) in the phone's own, portrait-upright space.
    pub fn to_native(self, (x, y): (u16, u16)) -> (u16, u16) {
        const MAX: u16 = u16::MAX;
        match self {
            Orientation::Portrait => (x, y),
            Orientation::PortraitUpsideDown => (MAX - x, MAX - y),
            Orientation::LandscapeLeft => (y, MAX - x),
            Orientation::LandscapeRight => (MAX - y, x),
        }
    }
}

/// One touch frame and how long to wait after sending it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub contact: Contact,
    pub wait_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// A Consumer Control key: down, hold, up.
    Key { usage: u64, hold_ms: u64 },
    /// One finger. The last step lifts it.
    Swipe(Vec<Step>),
}

fn contact(touching: bool, (x, y): (u16, u16)) -> Contact {
    Contact {
        slot: 0,
        touching,
        x,
        y,
    }
}

fn lerp(a: u16, b: u16, t: f64) -> u16 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u16
}

/// Down at `start`, `steps` moves to `end` (the last one lands on it), a hold, then up at `end`.
fn swipe(
    orientation: Orientation,
    start: (u16, u16),
    end: (u16, u16),
    steps: u32,
    step_ms: u64,
    hold_ms: u64,
) -> Plan {
    let at = |p: (u16, u16)| orientation.to_native(p);
    let mut out = vec![Step {
        contact: contact(true, at(start)),
        wait_ms: step_ms,
    }];
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let p = (lerp(start.0, end.0, t), lerp(start.1, end.1, t));
        let wait = if i == steps { hold_ms } else { step_ms };
        out.push(Step {
            contact: contact(true, at(p)),
            wait_ms: wait,
        });
    }
    out.push(Step {
        contact: contact(false, at(end)),
        wait_ms: 0,
    });
    Plan::Swipe(out)
}

pub fn plan(control: SystemControl, orientation: Orientation) -> Plan {
    match control {
        SystemControl::Home => swipe(
            orientation,
            HOME_START,
            HOME_END,
            HOME_STEPS,
            HOME_STEP_MS,
            0,
        ),
        SystemControl::Back => swipe(
            orientation,
            BACK_START,
            BACK_END,
            BACK_STEPS,
            BACK_STEP_MS,
            0,
        ),
        SystemControl::AppSwitcher => swipe(
            orientation,
            SWITCHER_START,
            SWITCHER_END,
            SWITCHER_STEPS,
            SWITCHER_STEP_MS,
            SWITCHER_HOLD_MS,
        ),
        SystemControl::VolumeUp => Plan::Key {
            usage: USAGE_VOLUME_UP,
            hold_ms: KEY_TAP_MS,
        },
        SystemControl::VolumeDown => Plan::Key {
            usage: USAGE_VOLUME_DOWN,
            hold_ms: KEY_TAP_MS,
        },
        SystemControl::Mute => Plan::Key {
            usage: USAGE_MUTE,
            hold_ms: KEY_TAP_MS,
        },
        SystemControl::Lock => Plan::Key {
            usage: USAGE_POWER,
            hold_ms: LOCK_HOLD_MS,
        },
        SystemControl::Wake => Plan::Key {
            usage: USAGE_WAKE,
            hold_ms: KEY_TAP_MS,
        },
    }
}

/// Where the plan's HID reports go. The session implements it with the phone's two HID clients; tests with a
/// recorder that can be told to fail.
pub trait HidSink {
    /// One touchscreen frame with the given contacts.
    async fn touch(&mut self, frame: &[Contact]) -> Result<(), String>;
    /// A Consumer Control key going down (`true`) or up (`false`).
    async fn key(&mut self, page: u64, usage: u64, down: bool) -> Result<(), String>;
    async fn pause(&mut self, ms: u64);
}

/// What `execute` did, for the log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub frames: usize,
    pub keys: usize,
    pub held_ms: u64,
}

/// Run a plan to the end. If any write fails, whatever is down is released (best effort) before the error returns:
/// the finger on the glass, or the key that is held.
pub async fn execute<S: HidSink>(plan: &Plan, sink: &mut S) -> Result<Report, String> {
    let mut report = Report::default();
    match plan {
        Plan::Key { usage, hold_ms } => {
            sink.key(CONSUMER_PAGE, *usage, true)
                .await
                .map_err(|e| format!("key {usage:#06x} down failed: {e}"))?;
            report.keys += 1;
            sink.pause(*hold_ms).await;
            report.held_ms = *hold_ms;
            // The release is retried once: a held key must never stay down.
            let mut up = sink.key(CONSUMER_PAGE, *usage, false).await;
            if up.is_err() {
                sink.pause(20).await;
                up = sink.key(CONSUMER_PAGE, *usage, false).await;
            }
            up.map_err(|e| {
                format!("key {usage:#06x} release failed (the key may be stuck down): {e}")
            })?;
            report.keys += 1;
        }
        Plan::Swipe(steps) => {
            let mut last_down: Option<Contact> = None;
            for (n, step) in steps.iter().enumerate() {
                if let Err(e) = sink.touch(&[step.contact]).await {
                    if let Some(c) = last_down {
                        let mut lift = c;
                        lift.touching = false;
                        let _ = sink.touch(&[lift]).await;
                    }
                    return Err(format!(
                        "touch frame {} of {} failed (finger lifted): {e}",
                        n + 1,
                        steps.len()
                    ));
                }
                report.frames += 1;
                last_down = step.contact.touching.then_some(step.contact);
                if step.wait_ms > 0 {
                    sink.pause(step.wait_ms).await;
                    report.held_ms += step.wait_ms;
                }
            }
            // A plan always ends with a lift; if it did not, lift now.
            if let Some(mut c) = last_down {
                c.touching = false;
                sink.touch(&[c])
                    .await
                    .map_err(|e| format!("final lift failed: {e}"))?;
                report.frames += 1;
            }
        }
    }
    Ok(report)
}

/// The Lock key must not be sent twice at once (a double click, or the page retrying): the second request is
/// refused while the first is still being sent.
#[derive(Debug, Default, Clone)]
pub struct LockGate(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[derive(Debug)]
pub struct LockGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl LockGate {
    pub fn try_begin(&self) -> Result<LockGuard, String> {
        use std::sync::atomic::Ordering;
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| LockGuard(self.0.clone()))
            .map_err(|_| "Lock is already being sent to the iPhone".to_string())
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Total time the plan takes to send (for timeouts and tests).
pub fn duration(plan: &Plan) -> Duration {
    match plan {
        Plan::Key { hold_ms, .. } => Duration::from_millis(*hold_ms),
        Plan::Swipe(steps) => Duration::from_millis(steps.iter().map(|s| s.wait_ms).sum()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        log: Vec<String>,
        /// Fail the n-th call (1-based) of touch, or of key.
        fail_touch_at: Option<usize>,
        fail_key_up: usize,
        touches: usize,
    }

    impl HidSink for Recorder {
        async fn touch(&mut self, frame: &[Contact]) -> Result<(), String> {
            self.touches += 1;
            if self.fail_touch_at == Some(self.touches) {
                return Err("usb write failed".into());
            }
            let c = frame[0];
            self.log.push(format!(
                "touch {} {} {}",
                if c.touching { "down" } else { "up" },
                c.x,
                c.y
            ));
            Ok(())
        }
        async fn key(&mut self, page: u64, usage: u64, down: bool) -> Result<(), String> {
            if !down && self.fail_key_up > 0 {
                self.fail_key_up -= 1;
                self.log.push("key up failed".into());
                return Err("usb write failed".into());
            }
            self.log.push(format!(
                "key {page:#x}:{usage:#x} {}",
                if down { "down" } else { "up" }
            ));
            Ok(())
        }
        async fn pause(&mut self, ms: u64) {
            self.log.push(format!("wait {ms}"));
        }
    }

    #[test]
    fn the_consumer_control_usages_are_the_standard_ones() {
        assert_eq!(CONSUMER_PAGE, 0x0C);
        assert_eq!(USAGE_POWER, 0x0030);
        assert_eq!(USAGE_WAKE, 0x0040);
        assert_eq!(USAGE_MUTE, 0x00E2);
        assert_eq!(USAGE_VOLUME_UP, 0x00E9);
        assert_eq!(USAGE_VOLUME_DOWN, 0x00EA);
    }

    #[test]
    fn keys_map_to_their_usage_and_hold_time() {
        let key = |c| match plan(c, Orientation::Portrait) {
            Plan::Key { usage, hold_ms } => (usage, hold_ms),
            other => panic!("{other:?}"),
        };
        assert_eq!(key(SystemControl::VolumeUp), (0xE9, KEY_TAP_MS));
        assert_eq!(key(SystemControl::VolumeDown), (0xEA, KEY_TAP_MS));
        assert_eq!(key(SystemControl::Mute), (0xE2, KEY_TAP_MS));
        assert_eq!(key(SystemControl::Wake), (0x40, KEY_TAP_MS));
        assert_eq!(
            key(SystemControl::Lock),
            (0x30, 500),
            "Lock is Power held for 500 ms"
        );
    }

    fn steps(p: Plan) -> Vec<Step> {
        match p {
            Plan::Swipe(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn home_is_a_fast_centred_swipe_up_from_the_bottom_edge() {
        let s = steps(plan(SystemControl::Home, Orientation::Portrait));
        assert_eq!(
            (s[0].contact.x, s[0].contact.y, s[0].contact.touching),
            (32768, 65500, true)
        );
        let last_move = s[s.len() - 2].contact;
        assert_eq!((last_move.x, last_move.y), (32768, 26000));
        let lift = s.last().unwrap().contact;
        assert_eq!((lift.x, lift.y, lift.touching), (32768, 26000, false));
        assert!(s.iter().all(|st| st.contact.x == 32768), "stays centred");
        assert!(
            s.windows(2).all(|w| w[0].contact.y >= w[1].contact.y),
            "moves only upwards"
        );
        let total = duration(&Plan::Swipe(s));
        assert!(
            total <= Duration::from_millis(100),
            "fast, so it is not read as the App Switcher: {total:?}"
        );
    }

    #[test]
    fn back_is_a_left_edge_swipe_in_about_ten_steps() {
        let s = steps(plan(SystemControl::Back, Orientation::Portrait));
        assert_eq!((s[0].contact.x, s[0].contact.y), (2200, 32768));
        assert_eq!(
            s.iter().filter(|st| st.contact.touching).count(),
            1 + BACK_STEPS as usize,
            "down plus ten moves"
        );
        assert_eq!(s[s.len() - 2].contact.x, 38000);
        assert!(s.windows(2).all(|w| w[0].contact.x <= w[1].contact.x));
        assert!(!s.last().unwrap().contact.touching);
    }

    #[test]
    fn the_app_switcher_swipes_up_and_holds_about_180_ms_before_release() {
        let s = steps(plan(SystemControl::AppSwitcher, Orientation::Portrait));
        assert_eq!((s[0].contact.x, s[0].contact.y), (32768, 64500));
        let end = s[s.len() - 2];
        assert_eq!((end.contact.x, end.contact.y), (32768, 34000));
        assert_eq!(
            end.wait_ms, 180,
            "the hold is the wait after the last move, before the lift"
        );
        let lift = s.last().unwrap();
        assert!(!lift.contact.touching && lift.contact.y == 34000);
    }

    #[test]
    fn rotation_turns_gesture_paths_into_the_phones_own_space() {
        // Portrait: unchanged. Upside down: both axes flip.
        assert_eq!(Orientation::Portrait.to_native((100, 200)), (100, 200));
        assert_eq!(
            Orientation::PortraitUpsideDown.to_native((100, 200)),
            (65435, 65335)
        );
        // A quarter turn: the screen's bottom edge becomes a side edge of the phone.
        assert_eq!(
            Orientation::LandscapeLeft.to_native((32768, 65500)),
            (65500, 32767)
        );
        assert_eq!(
            Orientation::LandscapeRight.to_native((32768, 65500)),
            (35, 32768)
        );
        // Turning twice (left then the opposite right) gets back to the start.
        let (left, right) = (Orientation::LandscapeLeft, Orientation::LandscapeRight);
        assert_eq!(right.to_native(left.to_native((1234, 40000))), (1234, 40000));
        assert_eq!(left.to_native(right.to_native((1234, 40000))), (1234, 40000));
        // The same Home gesture in landscape moves along the phone's x axis.
        let s = steps(plan(SystemControl::Home, Orientation::LandscapeLeft));
        assert_eq!(s[0].contact.x, 65500);
        assert_eq!(s[s.len() - 2].contact.x, 26000);
        assert!(s.iter().all(|st| st.contact.y == 32767));
    }

    #[test]
    fn the_orientation_comes_from_the_picture_shape_and_the_last_rotation() {
        use Orientation::*;
        assert_eq!(Orientation::from_picture(1206, 2622, Portrait), Portrait);
        assert_eq!(
            Orientation::from_picture(2622, 1206, Portrait),
            LandscapeLeft,
            "landscape with no hint: left"
        );
        assert_eq!(
            Orientation::from_picture(2622, 1206, LandscapeRight),
            LandscapeRight
        );
        assert_eq!(
            Orientation::from_picture(1206, 2622, PortraitUpsideDown),
            PortraitUpsideDown
        );
        assert_eq!(
            Orientation::from_picture(1206, 2622, LandscapeRight),
            Portrait,
            "a stale landscape hint is ignored"
        );
        assert_eq!(Orientation::from_text("landscapeLeft"), Some(LandscapeLeft));
        assert_eq!(Orientation::from_text("faceUp"), None);
    }

    #[tokio::test]
    async fn a_key_is_pressed_held_and_released_in_order() {
        let mut r = Recorder::default();
        let report = execute(&plan(SystemControl::Lock, Orientation::Portrait), &mut r)
            .await
            .unwrap();
        assert_eq!(r.log, ["key 0xc:0x30 down", "wait 500", "key 0xc:0x30 up"]);
        assert_eq!((report.keys, report.held_ms), (2, 500));
    }

    #[tokio::test]
    async fn a_key_release_that_fails_once_is_retried_and_one_that_keeps_failing_is_reported() {
        let mut r = Recorder {
            fail_key_up: 1,
            ..Default::default()
        };
        execute(&plan(SystemControl::Mute, Orientation::Portrait), &mut r)
            .await
            .unwrap();
        assert_eq!(
            r.log.iter().filter(|l| l.ends_with("up")).count(),
            1,
            "the retry released it"
        );
        let mut r = Recorder {
            fail_key_up: 2,
            ..Default::default()
        };
        let err = execute(&plan(SystemControl::Mute, Orientation::Portrait), &mut r)
            .await
            .unwrap_err();
        assert!(err.contains("stuck down"), "{err}");
    }

    #[tokio::test]
    async fn a_swipe_that_fails_half_way_lifts_the_finger_and_says_where() {
        let mut r = Recorder {
            fail_touch_at: Some(4),
            ..Default::default()
        };
        let err = execute(&plan(SystemControl::Back, Orientation::Portrait), &mut r)
            .await
            .unwrap_err();
        assert!(
            err.contains("frame 4") && err.contains("finger lifted"),
            "{err}"
        );
        // Frames 1-3 were sent, frame 4 failed, then a lift frame at the last good position.
        let downs = r.log.iter().filter(|l| l.starts_with("touch down")).count();
        let ups: Vec<&String> = r.log.iter().filter(|l| l.starts_with("touch up")).collect();
        assert_eq!((downs, ups.len()), (3, 1), "{:?}", r.log);
    }

    #[tokio::test]
    async fn a_complete_swipe_sends_every_frame_and_ends_with_exactly_one_lift() {
        let mut r = Recorder::default();
        let report = execute(
            &plan(SystemControl::AppSwitcher, Orientation::Portrait),
            &mut r,
        )
        .await
        .unwrap();
        assert_eq!(report.frames, 1 + SWITCHER_STEPS as usize + 1);
        assert_eq!(
            r.log.iter().filter(|l| l.starts_with("touch up")).count(),
            1
        );
        assert!(r.log.contains(&"wait 180".to_string()));
        assert!(r.log.last().unwrap().starts_with("touch up"));
    }

    #[test]
    fn lock_cannot_be_sent_twice_at_once() {
        let gate = LockGate::default();
        let first = gate.try_begin().unwrap();
        assert!(gate.try_begin().unwrap_err().contains("already being sent"));
        drop(first);
        assert!(
            gate.try_begin().is_ok(),
            "free again once the first finished"
        );
    }
}
