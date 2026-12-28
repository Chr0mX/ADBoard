//! The phone's HEVC stream as it comes off the wire, shared between whoever wants to decode it.
//!
//! The native session depacketises RTP into Annex-B bytes and `publish`es them here. A consumer (the ffmpeg
//! transcoder) `subscribe`s and first receives a snapshot, the latest parameter sets plus the picture group
//! since the last keyframe, so it can start decoding at once even when the screen is still and the phone sends
//! nothing new. When the picture's size changes (the phone turned) `generation` counts up: a consumer
//! started for the old size must be restarted.

use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// HEVC NAL unit type of a 3 or 4 byte start-code-prefixed unit.
const VPS: u8 = 32;
const SPS: u8 = 33;
const PPS: u8 = 34;

/// Split Annex-B bytes into NAL units (without start codes).
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (n, &s) in starts.iter().enumerate() {
        let mut e = starts.get(n + 1).map_or(data.len(), |next| next - 3);
        // A 4-byte start code leaves a zero at the end of the previous unit.
        while e > s && data[e - 1] == 0 && n + 1 < starts.len() {
            e -= 1;
        }
        out.push(&data[s..e]);
    }
    out
}

pub fn nal_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| (b >> 1) & 0x3F)
}

/// Keyframes (IRAP): BLA, IDR, CRA.
pub fn is_irap(t: u8) -> bool {
    (16..=21).contains(&t)
}

/// Reads single bits and Exp-Golomb numbers; `None` past the end.
pub(super) struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub(super) fn skip(&mut self, n: usize) -> Option<()> {
        self.pos += n;
        (self.pos <= self.data.len() * 8).then_some(())
    }
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let v = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(u32::from(v))
    }
    pub(super) fn bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }
    pub(super) fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
}

/// The payload without its emulation-prevention bytes (00 00 03).
pub(super) fn rbsp(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len());
    let mut zeros = 0;
    for &b in payload {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// The coded picture size from an HEVC SPS NAL unit (with its 2-byte header, without the start code). The
/// size before cropping is enough to tell portrait from landscape.
pub fn sps_dimensions(nal: &[u8]) -> Option<(u32, u32)> {
    if nal_type(nal)? != SPS || nal.len() < 4 {
        return None;
    }
    let rbsp = rbsp(&nal[2..]);
    let mut r = Bits::new(&rbsp);
    r.bits(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.bits(3)? as usize;
    r.bit()?; // temporal_id_nesting
              // profile_tier_level(1, max_sub_layers_minus1): the general part is 96 bits.
    r.bits(32)?;
    r.bits(32)?;
    r.bits(32)?;
    let mut profile_present = Vec::new();
    let mut level_present = Vec::new();
    for _ in 0..max_sub_layers_minus1 {
        profile_present.push(r.bit()? == 1);
        level_present.push(r.bit()? == 1);
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            r.bits(2)?;
        }
    }
    for i in 0..max_sub_layers_minus1 {
        if profile_present[i] {
            r.bits(32)?;
            r.bits(32)?;
            r.bits(24)?;
        }
        if level_present[i] {
            r.bits(8)?;
        }
    }
    r.ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.ue()?;
    if chroma_format_idc == 3 {
        r.bit()?;
    }
    let width = r.ue()?;
    let height = r.ue()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// The last parameter sets and the pictures since the last keyframe.
#[derive(Default)]
pub struct GopCache {
    vps: Vec<u8>,
    sps: Vec<u8>,
    pps: Vec<u8>,
    gop: Vec<u8>,
    has_irap: bool,
    /// The last slice added belongs to a keyframe: another one may be the rest of the same picture.
    in_irap: bool,
    /// Bumped when the SPS changes after the first one.
    generation: u64,
}

/// Longer than this without a keyframe and the group is dropped (the next keyframe starts a new one).
const MAX_GOP_BYTES: usize = 24 * 1024 * 1024;

fn with_start_code(nal: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(nal.len() + 4);
    v.extend_from_slice(&[0, 0, 0, 1]);
    v.extend_from_slice(nal);
    v
}

impl GopCache {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The coded picture size of the current SPS, once one has arrived.
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        if self.sps.len() < 5 {
            return None;
        }
        sps_dimensions(&self.sps[4..])
    }

    /// Take in newly received Annex-B bytes.
    pub fn push(&mut self, data: &[u8]) {
        for nal in nal_units(data) {
            let Some(t) = nal_type(nal) else { continue };
            match t {
                VPS => self.vps = with_start_code(nal),
                SPS => {
                    let new = with_start_code(nal);
                    if !self.sps.is_empty() && self.sps != new {
                        self.generation += 1;
                        // A different picture size: the old group is useless.
                        self.gop.clear();
                        self.has_irap = false;
                    }
                    self.sps = new;
                }
                PPS => self.pps = with_start_code(nal),
                t if is_irap(t) => {
                    // A keyframe can be several slices: only the first of them starts a new group.
                    if !self.in_irap || nal.get(2).is_some_and(|b| b & 0x80 != 0) {
                        self.gop.clear();
                    }
                    self.gop.extend_from_slice(&with_start_code(nal));
                    self.has_irap = true;
                    self.in_irap = true;
                }
                t if t < 32 && self.has_irap => {
                    self.in_irap = false;
                    self.gop.extend_from_slice(&with_start_code(nal));
                    if self.gop.len() > MAX_GOP_BYTES {
                        self.gop.clear();
                        self.has_irap = false;
                    }
                }
                _ => {}
            }
        }
    }

    /// What a new consumer needs to start decoding now; empty until a keyframe and all parameter sets arrived.
    pub fn snapshot(&self) -> Vec<u8> {
        if !self.has_irap || self.vps.is_empty() || self.sps.is_empty() || self.pps.is_empty() {
            return Vec::new();
        }
        let mut out =
            Vec::with_capacity(self.vps.len() + self.sps.len() + self.pps.len() + self.gop.len());
        out.extend_from_slice(&self.vps);
        out.extend_from_slice(&self.sps);
        out.extend_from_slice(&self.pps);
        out.extend_from_slice(&self.gop);
        out
    }
}

pub struct HevcFeed {
    /// `None` once the phone's session has ended: every consumer then sees the end of the stream.
    tx: Mutex<Option<broadcast::Sender<Arc<Vec<u8>>>>>,
    cache: Mutex<GopCache>,
}

impl HevcFeed {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(512);
        Arc::new(Self {
            tx: Mutex::new(Some(tx)),
            cache: Mutex::new(GopCache::default()),
        })
    }

    /// Nothing more will come. A consumer keeps the feed itself alive, so without this it would wait for ever, and its
    /// ffmpeg with it.
    pub fn close(&self) {
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Add received bytes. Returns true when the picture size changed (see `GopCache::generation`).
    pub fn publish(&self, data: &[u8]) -> bool {
        if data.is_empty() {
            return false;
        }
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let before = cache.generation();
        cache.push(data);
        let changed = cache.generation() != before;
        // Sent while the cache lock is held, so a subscriber never sees a gap or a repeat.
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(Arc::new(data.to_vec()));
        }
        changed
    }

    /// The picture whose slices were published is complete. Consumers see an empty chunk, so they need not wait for
    /// the next picture, which on a still screen may not come for a long time.
    pub fn picture_done(&self) {
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(Arc::new(Vec::new()));
        }
    }

    pub fn generation(&self) -> u64 {
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation()
    }

    /// A snapshot to start from, and everything published after it. After `close` the stream is already at its end.
    pub fn subscribe(&self) -> (Vec<u8>, broadcast::Receiver<Arc<Vec<u8>>>) {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        let rx = tx.as_ref().map_or_else(|| broadcast::channel(1).1, |tx| tx.subscribe());
        (cache.snapshot(), rx)
    }

    /// The coded picture size, from the latest SPS.
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dimensions()
    }

    pub fn has_picture(&self) -> bool {
        !self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot()
            .is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nal(t: u8, payload: &[u8]) -> Vec<u8> {
        let mut v = vec![0, 0, 0, 1, t << 1, 1];
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let mut data = nal(VPS, &[1, 2]);
        data.extend_from_slice(&[0, 0, 1, SPS << 1, 1, 9]);
        data.extend_from_slice(&nal(19, &[7, 7, 7]));
        let units = nal_units(&data);
        assert_eq!(units.len(), 3);
        assert_eq!(nal_type(units[0]), Some(VPS));
        assert_eq!(units[0], &[VPS << 1, 1, 1, 2]);
        assert_eq!(nal_type(units[1]), Some(SPS));
        assert_eq!(nal_type(units[2]), Some(19));
    }

    #[test]
    fn a_snapshot_waits_for_parameter_sets_and_a_keyframe_then_follows_the_group() {
        let mut c = GopCache::default();
        c.push(&nal(1, &[1]));
        assert!(c.snapshot().is_empty(), "a delta picture alone is no start");
        c.push(&nal(VPS, &[1]));
        c.push(&nal(SPS, &[2]));
        c.push(&nal(PPS, &[3]));
        assert!(c.snapshot().is_empty(), "no keyframe yet");
        c.push(&nal(19, &[4]));
        c.push(&nal(1, &[5]));
        c.push(&nal(1, &[6]));
        let s = c.snapshot();
        let types: Vec<u8> = nal_units(&s).iter().filter_map(|n| nal_type(n)).collect();
        assert_eq!(types, vec![VPS, SPS, PPS, 19, 1, 1]);
        // A new keyframe starts a new group.
        c.push(&nal(19, &[8]));
        let types: Vec<u8> = nal_units(&c.snapshot())
            .iter()
            .filter_map(|n| nal_type(n))
            .collect();
        assert_eq!(types, vec![VPS, SPS, PPS, 19]);
    }

    #[test]
    fn a_keyframe_of_several_slices_is_kept_whole() {
        const FIRST: u8 = 0x80;
        let mut c = GopCache::default();
        c.push(&[nal(VPS, &[1]), nal(SPS, &[2]), nal(PPS, &[3]), nal(19, &[FIRST, 1]), nal(19, &[0, 2]), nal(19, &[0, 3])].concat());
        let slices = |c: &GopCache| nal_units(&c.snapshot()).iter().filter(|n| nal_type(n) == Some(19)).count();
        assert_eq!(slices(&c), 3);
        // Two keyframes in a row are still two pictures.
        c.push(&nal(19, &[FIRST, 4]));
        assert_eq!(slices(&c), 1);
    }

    /// A real x265 SPS: the coded size is a multiple of the codec's block size, so 202x438 is coded as 208x440.
    #[test]
    fn the_picture_size_is_read_from_a_real_sps() {
        let Some(ff) = crate::video::ffmpeg_binary() else {
            return;
        };
        for (size, expect_portrait) in [("202x438", true), ("438x202", false)] {
            let out = std::process::Command::new(&ff)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc=size={size}:rate=30"),
                    "-frames:v",
                    "3",
                    "-c:v",
                    "libx265",
                    "-x265-params",
                    "repeat-headers=1:log-level=none",
                    "-f",
                    "hevc",
                    "pipe:1",
                ])
                .output();
            let Ok(out) = out else { return };
            if out.stdout.is_empty() {
                return;
            }
            let mut c = GopCache::default();
            c.push(&out.stdout);
            let (w, h) = c.dimensions().expect("an SPS was seen");
            assert_eq!(w > h, !expect_portrait, "{size}: coded {w}x{h}");
            assert!(w >= 202 && h >= 202 && w <= 448 && h <= 448);
        }
        let mut c = GopCache::default();
        assert_eq!(c.dimensions(), None);
        c.push(&nal(SPS, &[1, 2]));
        assert_eq!(
            c.dimensions(),
            None,
            "a truncated SPS gives nothing, not a wrong size"
        );
    }

    #[test]
    fn a_new_picture_size_bumps_the_generation_and_drops_the_old_group() {
        let mut c = GopCache::default();
        c.push(
            &[
                nal(VPS, &[1]),
                nal(SPS, &[2]),
                nal(PPS, &[3]),
                nal(19, &[4]),
            ]
            .concat(),
        );
        assert_eq!(c.generation(), 0);
        c.push(&nal(SPS, &[2]));
        assert_eq!(c.generation(), 0, "the same SPS repeated is not a change");
        c.push(&nal(SPS, &[9, 9]));
        assert_eq!(c.generation(), 1);
        assert!(
            c.snapshot().is_empty(),
            "wait for a keyframe of the new size"
        );
        c.push(&nal(19, &[5]));
        assert!(!c.snapshot().is_empty());
    }

    #[tokio::test]
    async fn a_closed_feed_ends_for_those_already_reading_and_for_later_ones() {
        use tokio::sync::broadcast::error::RecvError;
        let feed = HevcFeed::new();
        let (_, mut reading) = feed.subscribe();
        feed.publish(&nal(1, &[7]));
        feed.close();
        assert!(reading.recv().await.is_ok(), "what was sent before the end still arrives");
        assert_eq!(reading.recv().await.unwrap_err(), RecvError::Closed);
        assert_eq!(feed.subscribe().1.recv().await.unwrap_err(), RecvError::Closed);
        feed.publish(&nal(1, &[8]));
    }

    #[tokio::test]
    async fn subscribers_get_the_snapshot_then_only_newer_data() {
        let feed = HevcFeed::new();
        let start = [
            nal(VPS, &[1]),
            nal(SPS, &[2]),
            nal(PPS, &[3]),
            nal(19, &[4]),
        ]
        .concat();
        assert!(!feed.publish(&start));
        assert!(feed.has_picture());
        let (snapshot, mut rx) = feed.subscribe();
        assert_eq!(snapshot.len(), start.len());
        let delta = nal(1, &[7]);
        feed.publish(&delta);
        assert_eq!(
            *rx.recv().await.unwrap(),
            delta,
            "nothing from before the subscription is repeated"
        );
        assert!(
            feed.publish(&nal(SPS, &[8, 8])),
            "publish reports a size change"
        );
    }
}
