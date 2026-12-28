//! Native iPhone backend (the "iOS2" backend): talks Apple's own protocols directly from Rust, with no
//! Python, no WebDriverAgent and no app on the phone.
//!
//! ```text
//! usbmuxd -> lockdown pairing record -> CoreDeviceProxy tunnel (software TCP/UDP stack) -> RSD
//!   -> com.apple.coredevice.displayservice  (HEVC over RTP)  -> HevcFeed -> whole pictures -> ADBoard video hub
//!                                                                  \-> ffmpeg -> H.264 (only while a viewer needs it)
//!   -> hid.universalhidservice / IndigoHid  (touch, keys, buttons, held open by the media stream)
//! ```
//!
//! The protocol code comes from the MIT-licensed `idevice` crate (jkcoxson/idevice). The session set-up
//! follows its `screencapture` and `hid` tools (see `session.rs` for the attribution). The GPL-3.0 iPhone Link
//! project was studied as a reference for how these services fit together; none of its code is used
//! (docs/ios2.md, "Licensing").
//!
//! Needs iOS 27 or later: Apple only offers the DisplayService to remote clients from that version.

pub mod capture;
pub mod controls;
pub mod ddi;
pub mod discover;
pub mod feed;
pub mod input;
pub mod keys;
pub mod mock_feed;
pub mod passthrough;
pub mod pictures;
pub mod runner;
pub mod session;
pub mod transcode;
