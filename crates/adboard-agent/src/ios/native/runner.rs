//! Keeps one iPhone's native session up: connect, wait for the first picture, watch it, start again when it
//! drops. The counterpart of `ios::runner::run_phone` (WebDriverAgent) with the same states, so the page
//! shows the same checklist for both.

use super::super::pmd3::UsbPhone;
use super::super::runner::{NativeLink, PhoneHandle, Step, Timing};
use super::session::{self, Command, Ended, Stage};
use crate::backoff::Backoff;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

type OnChange = Arc<dyn Fn() + Send + Sync>;

fn set(
    handle: &PhoneHandle,
    on_change: &OnChange,
    step: Step,
    message: impl Into<String>,
    blocked: bool,
) {
    {
        let mut s = handle.state.lock().unwrap_or_else(|e| e.into_inner());
        s.step = step;
        s.message = message.into();
        s.blocked = blocked;
    }
    on_change();
}

async fn nap(d: Duration, cancel: &mut watch::Receiver<bool>) -> bool {
    if *cancel.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(d) => *cancel.borrow(),
        _ = cancel.changed() => true,
    }
}

/// A plain-English reason for a session that ended, with what to do about it.
pub fn explain(message: &str) -> String {
    let m = message.to_ascii_lowercase();
    if m.contains("usbmuxd") {
        "Apple's USB driver is not running. Install iTunes from apple.com or the Apple Devices app, then reconnect the iPhone.".into()
    } else if m.contains("no screen service") || m.contains("ios 27") {
        format!("{message}. The native screen stream needs iOS 27 or later.")
    } else if m.contains("coredevice tunnel") {
        format!("{message}. Unlock the iPhone, tap Trust if it asks, and keep it awake.")
    } else {
        message.to_string()
    }
}

pub async fn run_native_phone(
    phone: UsbPhone,
    handle: Arc<PhoneHandle>,
    mut cancel: watch::Receiver<bool>,
    timing: Timing,
    on_change: OnChange,
) {
    let mut backoff = Backoff::new(timing.backoff_base, timing.backoff_max);
    loop {
        if *cancel.borrow() {
            break;
        }
        handle
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .attempts += 1;
        if !phone.trusted {
            set(
                &handle,
                &on_change,
                Step::Trust,
                "The iPhone has not trusted this computer. Unlock it and tap Trust.",
                true,
            );
            if nap(timing.person_retry, &mut cancel).await {
                break;
            }
            continue;
        }

        let progress_handle = handle.clone();
        let progress_change = on_change.clone();
        let session = match session::start(
            phone.udid.clone(),
            crate::paths::ios_tools_dir(),
            Arc::new(move |stage: Stage| {
                let step = match stage {
                    Stage::Connecting => Step::Searching,
                    Stage::Tunnel => Step::Launching,
                    Stage::Ddi(_) => Step::Mounting,
                    Stage::Display | Stage::Input => Step::Waiting,
                    Stage::Streaming => Step::Waiting,
                };
                let message = match &stage {
                    Stage::Streaming => "Waiting for the first picture".to_string(),
                    Stage::Ddi(text) => text.clone(),
                    other => other.text().to_string(),
                };
                let mut s = progress_handle
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                s.step = step;
                s.message = message;
                s.blocked = false;
                drop(s);
                progress_change();
            }),
        ) {
            Ok(s) => s,
            Err(e) => {
                set(&handle, &on_change, Step::Failed, e, true);
                if nap(backoff.next_delay(), &mut cancel).await {
                    break;
                }
                continue;
            }
        };
        let session::Session {
            control,
            feed,
            mut ended,
        } = session;

        // Wait for the first picture: that is when the screen stream really works.
        let started = tokio::time::Instant::now();
        let mut result: Option<Ended> = None;
        let mut cancelled = false;
        while result.is_none() {
            if feed.has_picture() {
                break;
            }
            if started.elapsed() > Duration::from_secs(45) {
                result = Some(Ended::Failed(
                    "the iPhone sent no picture within 45 s (is the screen on and unlocked?)"
                        .into(),
                ));
                break;
            }
            tokio::select! {
                e = &mut ended => { result = Some(e.unwrap_or(Ended::Failed("the session thread stopped".into()))); }
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                _ = cancel.changed() => { cancelled = true; break; }
            }
            if *cancel.borrow() {
                cancelled = true;
                break;
            }
        }

        if result.is_none() && !cancelled {
            *handle.native.lock().unwrap_or_else(|e| e.into_inner()) = Some(NativeLink {
                control: control.clone(),
                feed: feed.clone(),
            });
            backoff.reset();
            set(
                &handle,
                &on_change,
                Step::Ready,
                "Streaming over USB",
                false,
            );
            let mut generation = feed.generation();
            loop {
                tokio::select! {
                    e = &mut ended => { result = Some(e.unwrap_or(Ended::Failed("the session thread stopped".into()))); break; }
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {
                        let now = feed.generation();
                        if now != generation {
                            generation = now;
                            handle.turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            on_change();
                        }
                    }
                    _ = cancel.changed() => { if *cancel.borrow() { cancelled = true; break; } }
                }
            }
        }

        *handle.native.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if cancelled {
            let _ = control.send(Command::Stop);
            break;
        }
        let _ = control.send(Command::Stop);
        match result {
            Some(Ended::Failed(msg)) => set(&handle, &on_change, Step::Failed, explain(&msg), true),
            _ => set(
                &handle,
                &on_change,
                Step::Searching,
                "The connection ended. Connecting again",
                false,
            ),
        }
        if nap(backoff.next_delay(), &mut cancel).await {
            break;
        }
    }
    *handle.native.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_come_with_what_to_do() {
        assert!(
            explain("Apple's USB service (usbmuxd) is not reachable: x").contains("Apple Devices")
        );
        assert!(
            explain("cannot open the CoreDevice tunnel (is the iPhone unlocked?)")
                .contains("Unlock")
        );
        assert!(
            explain("the phone offers no screen service (needs iOS 27 or later): x")
                .contains("iOS 27")
        );
        assert_eq!(explain("something else"), "something else");
    }

    /// An iPhone that is not trusted is shown as such and never started.
    #[tokio::test]
    async fn an_untrusted_phone_stops_at_trust() {
        let handle = PhoneHandle::new();
        let (cancel, rx) = watch::channel(false);
        let phone = UsbPhone {
            udid: "NATIVE-UNTRUSTED".into(),
            name: "T".into(),
            product_type: String::new(),
            version: "27.0".into(),
            trusted: false,
        };
        let timing = Timing {
            ready_wait: Duration::from_secs(1),
            ready_poll: Duration::from_millis(20),
            monitor: Duration::from_millis(30),
            person_retry: Duration::from_millis(30),
            backoff_base: Duration::from_millis(20),
            backoff_max: Duration::from_millis(60),
            mount_limit: Duration::from_secs(1),
            probe_timeout: Duration::from_millis(300),
        };
        let task = tokio::spawn(run_native_phone(
            phone,
            handle.clone(),
            rx,
            timing,
            Arc::new(|| {}),
        ));
        for _ in 0..100 {
            if handle.snapshot().step == Step::Trust {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let s = handle.snapshot();
        assert!(
            s.step == Step::Trust && s.blocked && s.message.contains("Trust"),
            "{s:?}"
        );
        cancel.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}
