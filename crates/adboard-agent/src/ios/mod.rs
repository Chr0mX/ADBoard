//! iPhone support (USB first). An iPhone is driven through WebDriverAgent (WDA), a small
//! app on the phone that takes W3C WebDriver HTTP calls. See docs/ios.md.
//!
//! `wda` is the HTTP client; nothing here needs a real phone to test.

pub mod fetch;
pub mod tools;
pub mod wda;
