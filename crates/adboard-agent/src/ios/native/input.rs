//! The page's input for a phone on the native backend: real touch (a finger that follows the pointer), several
//! fingers, keys and buttons, sent to the session as commands.
//!
//! Touch positions are the screen's own normalised 0..=65535 space, so a page position (0..1 of the picture)
//! maps straight across. The phone is assumed upright: whether the digitizer space turns with the screen in
//! landscape is not verified (docs/ios2.md).

use super::controls::{self, Orientation, SystemControl};
use super::keys;
use super::session::{Command, Contact, Control};
use adboard_protocol::{GestureStroke, NavActionType, PointerPhase};
use std::time::Duration;
use tokio::sync::oneshot;

fn unit(v: f64) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn contact(slot: u8, touching: bool, x: f64, y: f64) -> Contact {
    Contact {
        slot,
        touching,
        x: unit(x),
        y: unit(y),
    }
}

/// A tap: a short press and release.
pub async fn tap(control: &Control, x: f64, y: f64) -> Result<(), String> {
    control.send(Command::Touch(vec![contact(0, true, x, y)]))?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    control.send(Command::Touch(vec![contact(0, false, x, y)]))
}

/// One mouse event on the picture. Down, Move and Up follow the pointer live. `down` tells whether a finger is
/// already down (so a stray Move or Leave does not touch the screen).
pub fn pointer(
    control: &Control,
    phase: PointerPhase,
    x: f64,
    y: f64,
    down: &mut bool,
) -> Result<(), String> {
    match phase {
        PointerPhase::Down => {
            *down = true;
            control.send(Command::Touch(vec![contact(0, true, x, y)]))
        }
        PointerPhase::Move if *down => control.send(Command::Touch(vec![contact(0, true, x, y)])),
        PointerPhase::Up | PointerPhase::Cancel | PointerPhase::Leave if *down => {
            *down = false;
            control.send(Command::Touch(vec![contact(0, false, x, y)]))
        }
        _ => Ok(()),
    }
}

/// Play a timed gesture of up to five fingers.
pub async fn gesture(control: &Control, strokes: &[GestureStroke]) -> Result<(), String> {
    if strokes.iter().any(|s| s.pointer > 4) {
        return Err("an iPhone takes at most five fingers".into());
    }
    let events = crate::gesture::timeline(strokes)?;
    let started = tokio::time::Instant::now();
    let mut lifted_all = true;
    let mut down = std::collections::BTreeMap::new();
    for e in &events {
        tokio::time::sleep_until(started + Duration::from_millis(u64::from(e.at_ms))).await;
        let touching = matches!(e.phase, PointerPhase::Down | PointerPhase::Move);
        control.send(Command::Touch(vec![contact(e.slot, touching, e.x, e.y)]))?;
        if touching {
            down.insert(e.slot, (e.x, e.y));
        } else {
            down.remove(&e.slot);
        }
        lifted_all = down.is_empty();
    }
    if !lifted_all {
        // Never leave a finger on the glass.
        for (slot, (x, y)) in down {
            let _ = control.send(Command::Touch(vec![contact(slot, false, x, y)]));
        }
    }
    Ok(())
}

/// Send one system control and wait until the session has finished sending it (the answer says what was sent or
/// why it failed). The controls run one at a time inside the session, so two never interleave.
pub async fn system(control: &Control, which: SystemControl) -> Result<String, String> {
    // Lock is refused while a Lock is already being sent.
    let _guard = if which == SystemControl::Lock {
        Some(control.lock_gate().try_begin()?)
    } else {
        None
    };
    let orientation = control.orientation();
    let plan = controls::plan(which, orientation);
    let limit = controls::duration(&plan) + Duration::from_secs(8);
    let (tx, rx) = oneshot::channel();
    control.send(Command::Plan(plan, tx))?;
    let report = tokio::time::timeout(limit, rx)
        .await
        .map_err(|_| format!("{} was not confirmed by the iPhone session", which.name()))?
        .map_err(|_| "the iPhone session ended".to_string())?
        .map_err(|e| format!("{}: {e}", which.name()))?;
    let text = format!(
        "{} sent ({} touch frames, {} key events, {} ms{})",
        which.name(),
        report.frames,
        report.keys,
        report.held_ms,
        if orientation == Orientation::Portrait {
            String::new()
        } else {
            format!(", {orientation:?}")
        }
    );
    tracing::info!(
        control = which.name(),
        frames = report.frames,
        keys = report.keys,
        held_ms = report.held_ms,
        ?orientation,
        "[ios-native] system control sent"
    );
    Ok(text)
}

/// Back, Home, Recent, volume, Power, and the iPhone-only Mute and Wake.
pub async fn nav(control: &Control, action: NavActionType) -> Result<(), String> {
    let which = match action {
        NavActionType::Home => SystemControl::Home,
        NavActionType::Back => SystemControl::Back,
        NavActionType::Recent => SystemControl::AppSwitcher,
        NavActionType::VolumeUp => SystemControl::VolumeUp,
        NavActionType::VolumeDown => SystemControl::VolumeDown,
        NavActionType::Mute => SystemControl::Mute,
        NavActionType::Power => SystemControl::Lock,
        NavActionType::Wake => SystemControl::Wake,
    };
    system(control, which).await.map(|_| ())
}

/// Type text; returns how many characters could be typed (others are skipped).
pub async fn type_text(control: &Control, text: &str) -> Result<usize, String> {
    let (tx, rx) = oneshot::channel();
    control.send(Command::Type(text.to_string(), tx))?;
    tokio::time::timeout(Duration::from_secs(30), rx)
        .await
        .map_err(|_| "typing timed out".to_string())?
        .map_err(|_| "the iPhone session ended".to_string())
}

/// A key from the page (an Android keycode). Keys with no iPhone equivalent are ignored.
pub fn key(control: &Control, action: u8, keycode: u32) -> Result<(), String> {
    match keys::android_keycode_to_usage(keycode) {
        Some(usage) => control.send(Command::Key {
            usage,
            down: action == 0,
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adboard_protocol::NormalizedPoint;
    use tokio::sync::mpsc;

    fn link() -> (Control, mpsc::UnboundedReceiver<Command>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Control::new(tx), rx)
    }

    fn drain(rx: &mut mpsc::UnboundedReceiver<Command>) -> Vec<Command> {
        let mut out = Vec::new();
        while let Ok(c) = rx.try_recv() {
            out.push(c);
        }
        out
    }

    fn touches(cmds: &[Command]) -> Vec<Vec<Contact>> {
        cmds.iter()
            .filter_map(|c| {
                if let Command::Touch(v) = c {
                    Some(v.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn positions_scale_to_the_sixteen_bit_screen_space() {
        assert_eq!(unit(0.0), 0);
        assert_eq!(unit(1.0), 65535);
        assert_eq!(unit(0.5), 32768);
        assert_eq!(unit(-3.0), 0);
        assert_eq!(unit(7.0), 65535);
    }

    #[test]
    fn the_finger_follows_the_pointer_live_and_stray_moves_do_not_touch() {
        let (c, mut rx) = link();
        let mut down = false;
        pointer(&c, PointerPhase::Move, 0.5, 0.5, &mut down).unwrap();
        pointer(&c, PointerPhase::Hover, 0.5, 0.5, &mut down).unwrap();
        assert!(drain(&mut rx).is_empty(), "no finger down: nothing is sent");
        pointer(&c, PointerPhase::Down, 0.5, 0.8, &mut down).unwrap();
        pointer(&c, PointerPhase::Move, 0.5, 0.6, &mut down).unwrap();
        pointer(&c, PointerPhase::Move, 0.5, 0.4, &mut down).unwrap();
        pointer(&c, PointerPhase::Up, 0.5, 0.4, &mut down).unwrap();
        pointer(&c, PointerPhase::Up, 0.5, 0.4, &mut down).unwrap();
        let t = touches(&drain(&mut rx));
        assert_eq!(
            t.len(),
            4,
            "down, two moves, one lift; the second Up is ignored"
        );
        assert!(t[0][0].touching && t[1][0].touching && t[2][0].touching && !t[3][0].touching);
        assert_eq!(t[2][0].y, unit(0.4));
        assert!(!down);
    }

    #[tokio::test]
    async fn a_tap_presses_then_releases_at_the_same_point() {
        let (c, mut rx) = link();
        tap(&c, 0.25, 0.75).await.unwrap();
        let t = touches(&drain(&mut rx));
        assert_eq!(
            t,
            vec![
                vec![contact(0, true, 0.25, 0.75)],
                vec![contact(0, false, 0.25, 0.75)]
            ]
        );
    }

    #[tokio::test]
    async fn a_two_finger_gesture_uses_two_slots_and_lifts_both() {
        let (c, mut rx) = link();
        let p = |x, y| NormalizedPoint { x, y };
        let strokes = vec![
            GestureStroke {
                pointer: 0,
                start_ms: 0,
                duration_ms: 60,
                points: vec![p(0.4, 0.5), p(0.3, 0.5)],
            },
            GestureStroke {
                pointer: 1,
                start_ms: 0,
                duration_ms: 60,
                points: vec![p(0.6, 0.5), p(0.7, 0.5)],
            },
        ];
        gesture(&c, &strokes).await.unwrap();
        let t = touches(&drain(&mut rx));
        assert!(t.iter().any(|f| f[0].slot == 0) && t.iter().any(|f| f[0].slot == 1));
        let last_by_slot = |slot: u8| t.iter().rev().find(|f| f[0].slot == slot).unwrap()[0];
        assert!(
            !last_by_slot(0).touching && !last_by_slot(1).touching,
            "every finger is lifted"
        );
        let six = vec![GestureStroke {
            pointer: 6,
            start_ms: 0,
            duration_ms: 20,
            points: vec![p(0.5, 0.5)],
        }];
        assert!(gesture(&c, &six)
            .await
            .unwrap_err()
            .contains("five fingers"));
    }

    /// Answers every Plan the way the session would: sends Ok and records the plan.
    fn serve(
        mut rx: mpsc::UnboundedReceiver<Command>,
        plans: std::sync::Arc<std::sync::Mutex<Vec<controls::Plan>>>,
    ) {
        tokio::spawn(async move {
            while let Some(c) = rx.recv().await {
                if let Command::Plan(p, done) = c {
                    plans.lock().unwrap().push(p);
                    let _ = done.send(Ok(controls::Report {
                        frames: 3,
                        keys: 2,
                        held_ms: 10,
                    }));
                }
            }
        });
    }

    #[tokio::test]
    async fn every_system_control_becomes_one_plan_sent_to_the_session() {
        let (c, rx) = link();
        let plans = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        serve(rx, plans.clone());
        for a in [
            NavActionType::Home,
            NavActionType::Back,
            NavActionType::Recent,
            NavActionType::VolumeUp,
            NavActionType::VolumeDown,
            NavActionType::Mute,
            NavActionType::Power,
            NavActionType::Wake,
        ] {
            nav(&c, a).await.unwrap();
        }
        let plans = plans.lock().unwrap();
        assert_eq!(plans.len(), 8);
        let key = |i: usize| match &plans[i] {
            controls::Plan::Key { usage, hold_ms } => (*usage, *hold_ms),
            other => panic!("{other:?}"),
        };
        assert!(
            matches!(plans[0], controls::Plan::Swipe(_)),
            "Home is a gesture"
        );
        assert!(
            matches!(plans[1], controls::Plan::Swipe(_)),
            "Back is a gesture"
        );
        assert!(
            matches!(plans[2], controls::Plan::Swipe(_)),
            "Recent is the App Switcher gesture"
        );
        assert_eq!(
            (key(3), key(4), key(5)),
            ((0xE9, 80), (0xEA, 80), (0xE2, 80))
        );
        assert_eq!(key(6), (0x30, 500), "Power is Lock: 500 ms");
        assert_eq!(key(7), (0x40, 80), "Wake");
    }

    #[tokio::test]
    async fn the_reply_says_what_was_sent_and_a_failure_names_the_control() {
        let (c, mut rx) = link();
        tokio::spawn(async move {
            while let Some(cmd) = rx.recv().await {
                if let Command::Plan(_, done) = cmd {
                    let _ = done.send(Err(
                        "touch frame 2 of 8 failed (finger lifted): usb write failed".into(),
                    ));
                }
            }
        });
        let err = system(&c, SystemControl::Home).await.unwrap_err();
        assert!(
            err.starts_with("Home:") && err.contains("finger lifted"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn a_second_lock_while_the_first_is_being_sent_is_refused() {
        let (c, mut rx) = link();
        let first = {
            let c = c.clone();
            tokio::spawn(async move { system(&c, SystemControl::Lock).await })
        };
        // The first Lock is now waiting for its answer from the session.
        let held = loop {
            if let Ok(Command::Plan(_, done)) = rx.try_recv() {
                break done;
            }
            tokio::task::yield_now().await;
        };
        let err = system(&c, SystemControl::Lock).await.unwrap_err();
        assert!(err.contains("already being sent"), "{err}");
        held.send(Ok(controls::Report::default())).unwrap();
        assert!(first.await.unwrap().is_ok());
        // Free again.
        let again = {
            let c = c.clone();
            tokio::spawn(async move { system(&c, SystemControl::Lock).await })
        };
        loop {
            if let Ok(Command::Plan(_, done)) = rx.try_recv() {
                done.send(Ok(controls::Report::default())).unwrap();
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(again.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn buttons_keys_and_text_become_commands() {
        let (c, mut rx) = link();
        key(&c, 0, 66).unwrap();
        key(&c, 1, 66).unwrap();
        key(&c, 0, 4).unwrap(); // Android Back: no key
        let cmds = drain(&mut rx);
        assert!(matches!(
            cmds[0],
            Command::Key {
                usage: 0x28,
                down: true
            }
        ));
        assert!(matches!(
            cmds[1],
            Command::Key {
                usage: 0x28,
                down: false
            }
        ));
        assert_eq!(
            cmds.len(),
            2,
            "a key with no iPhone equivalent sends nothing"
        );
        let typed = tokio::spawn({
            let c = c.clone();
            async move { type_text(&c, "hi!").await }
        });
        match rx.recv().await {
            Some(Command::Type(text, done)) => {
                assert_eq!(text, "hi!");
                done.send(3).unwrap();
            }
            _ => panic!("expected a Type command"),
        }
        assert_eq!(typed.await.unwrap().unwrap(), 3);
    }

    #[tokio::test]
    async fn sending_to_a_session_that_ended_is_an_error() {
        let (c, rx) = link();
        drop(rx);
        assert!(tap(&c, 0.5, 0.5).await.unwrap_err().contains("ended"));
    }
}
