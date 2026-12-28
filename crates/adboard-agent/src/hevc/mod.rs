//! A phone that sends HEVC (an iPhone on iOS 27, or an Android phone asked for H.265): browsers that can decode it get
//! it as it is, the others get H.264 from ffmpeg.

pub mod feed;
pub mod mock_feed;
pub mod passthrough;
pub mod pictures;
pub mod transcode;
