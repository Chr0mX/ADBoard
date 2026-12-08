//! iPhone support (USB first). An iPhone is driven through WebDriverAgent (WDA), a small
//! app on the phone that takes W3C WebDriver HTTP calls. See docs/ios.md.
//!
//! `wda` is the HTTP client; nothing here needs a real phone to test.

// Parts of the WDA client (typing, volume, lock...) are used once input is routed to iPhones.
#![allow(dead_code)]

pub mod fetch;
pub mod input;
pub mod native;
pub mod manager;
pub mod pmd3;
pub mod runner;
pub mod tools;
pub mod video;
pub mod wda;

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

fn serials() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// iPhones the agent knows by serial (UDID). Sessions use this to leave scrcpy out of iPhones.
pub fn register_serial(serial: &str) {
    serials().lock().unwrap_or_else(|e| e.into_inner()).insert(serial.to_string());
}

pub fn unregister_serial(serial: &str) {
    serials().lock().unwrap_or_else(|e| e.into_inner()).remove(serial);
}

pub fn is_ios_serial(serial: &str) -> bool {
    serials().lock().unwrap_or_else(|e| e.into_inner()).contains(serial)
}
