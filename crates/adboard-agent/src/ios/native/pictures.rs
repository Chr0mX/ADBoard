//! From the phone's NAL units to whole HEVC pictures a browser can decode.
//!
//! WebCodecs takes one access unit per chunk, in Annex B when no `description` is given, and wants the parameter sets
//! inside every keyframe (W3C, "HEVC (H.265) WebCodecs Registration"). The feed carries whole NAL units, but a picture
//! may be spread over several of them, so they are put together here.

use super::feed::{is_irap, nal_type, nal_units, rbsp, Bits};

const VPS: u8 = 32;
const SPS: u8 = 33;
const PPS: u8 = 34;
const AUD: u8 = 35;
const PREFIX_SEI: u8 = 39;
/// Reserved and unspecified types that also begin a new access unit (H.265, 7.4.2.4.4).
const PREFIX_RESERVED: [std::ops::RangeInclusive<u8>; 2] = [41..=44, 48..=55];

/// One whole picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub data: Vec<u8>,
    /// Decodable on its own: an IRAP picture with its parameter sets.
    pub key: bool,
}

/// What a picture's parameter sets say about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    /// For WebCodecs, such as `hev1.1.6.L120.B0`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub struct Assembler {
    pending: Vec<u8>,
    has_slice: bool,
    key: bool,
    has_sets: bool,
    sets: [Vec<u8>; 3],
    format: Option<Format>,
    /// Pictures before the first keyframe cannot be decoded by anybody.
    started: bool,
}

fn append(out: &mut Vec<u8>, nal: &[u8]) {
    out.extend_from_slice(&[0, 0, 0, 1]);
    out.extend_from_slice(nal);
}

impl Assembler {
    /// Take in whole NAL units and return the pictures they completed.
    pub fn push(&mut self, data: &[u8]) -> Vec<Picture> {
        let mut done = Vec::new();
        for nal in nal_units(data) {
            let Some(kind) = nal_type(nal) else { continue };
            let slice = kind < 32;
            // The first slice of a picture, or anything that may only stand before one.
            let begins = if slice {
                nal.get(2).is_some_and(|b| b & 0x80 != 0)
            } else {
                matches!(kind, VPS | SPS | PPS | AUD | PREFIX_SEI) || PREFIX_RESERVED.iter().any(|r| r.contains(&kind))
            };
            if begins && self.has_slice {
                done.extend(self.finish());
            }
            match kind {
                // Only a marker; some decoders refuse one that names other slice types than the picture has.
                AUD => continue,
                VPS => self.sets[0] = nal.to_vec(),
                SPS => {
                    self.sets[1] = nal.to_vec();
                    self.format = format_of(nal);
                }
                PPS => self.sets[2] = nal.to_vec(),
                _ => {}
            }
            self.has_sets |= kind == SPS;
            if slice {
                self.has_slice = true;
                self.key |= is_irap(kind);
            }
            append(&mut self.pending, nal);
        }
        done
    }

    /// The picture being put together is complete (the phone said so, or nothing more came).
    pub fn finish(&mut self) -> Option<Picture> {
        if !self.has_slice {
            // Parameter sets alone wait for their picture.
            return None;
        }
        let mut data = std::mem::take(&mut self.pending);
        let (key, has_sets) = (self.key, self.has_sets);
        (self.has_slice, self.key, self.has_sets) = (false, false, false);
        if key && !has_sets {
            if self.sets.iter().any(Vec::is_empty) {
                return None;
            }
            let mut whole = Vec::with_capacity(data.len() + 256);
            for set in &self.sets {
                append(&mut whole, set);
            }
            whole.append(&mut data);
            data = whole;
        }
        self.started |= key;
        self.started.then_some(Picture { data, key })
    }

    /// Slices are waiting for the rest of their picture.
    pub fn waiting(&self) -> bool {
        self.has_slice
    }

    pub fn format(&self) -> Option<&Format> {
        self.format.as_ref()
    }
}

/// The codec string and the size to show, from an SPS NAL unit.
pub fn format_of(sps: &[u8]) -> Option<Format> {
    if nal_type(sps)? != SPS {
        return None;
    }
    let body = rbsp(sps.get(2..)?);
    let mut r = Bits::new(&body);
    r.bits(4)?;
    let sub_layers = r.bits(3)? as usize;
    r.bits(1)?;
    let (space, tier, profile) = (r.bits(2)?, r.bits(1)?, r.bits(5)?);
    let compatibility = r.bits(32)?;
    let mut constraints = [0u8; 6];
    for byte in &mut constraints {
        *byte = r.bits(8)? as u8;
    }
    let level = r.bits(8)?;
    let present: Vec<(bool, bool)> = (0..sub_layers).map(|_| Some((r.bits(1)? == 1, r.bits(1)? == 1))).collect::<Option<_>>()?;
    if sub_layers > 0 {
        r.skip(2 * (8 - sub_layers))?;
    }
    for (profile_there, level_there) in present {
        r.skip(if profile_there { 88 } else { 0 } + if level_there { 8 } else { 0 })?;
    }
    r.ue()?;
    let chroma = r.ue()?;
    if chroma == 3 {
        r.bits(1)?;
    }
    let (coded_width, coded_height) = (r.ue()?, r.ue()?);
    // The coded size is a multiple of the block size; the window says how much of it is the picture.
    let (mut width, mut height) = (coded_width, coded_height);
    if r.bits(1)? == 1 {
        let (unit_x, unit_y) = (if matches!(chroma, 1 | 2) { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 });
        let (left, right, top, bottom) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
        width = width.checked_sub(left.checked_add(right)?.checked_mul(unit_x)?)?;
        height = height.checked_sub(top.checked_add(bottom)?.checked_mul(unit_y)?)?;
    }
    if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return None;
    }
    // ISO/IEC 14496-15, annex E.3: the flags in reverse bit order, and the constraint bytes without the zeros at the end.
    let mut codec = String::from("hev1.");
    if space > 0 {
        codec.push(char::from(b'A' + space as u8 - 1));
    }
    codec.push_str(&format!("{profile}.{:X}.{}{level}", compatibility.reverse_bits(), if tier == 1 { 'H' } else { 'L' }));
    let used = constraints.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
    for byte in &constraints[..used] {
        codec.push_str(&format!(".{byte:X}"));
    }
    Some(Format { codec, width, height })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn nal(kind: u8, payload: &[u8]) -> Vec<u8> {
        [&[0, 0, 0, 1, kind << 1, 1], payload].concat()
    }
    const FIRST: u8 = 0x80;

    /// A clip as x265 writes it (`None` when this ffmpeg has no x265).
    pub fn clip(size: &str, frames: u32, params: &str) -> Option<Vec<u8>> {
        let ffmpeg = crate::video::ffmpeg_binary()?;
        let params = format!("{params}:repeat-headers=1:bframes=0:log-level=none");
        let out = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", &format!("testsrc=size={size}:rate=30"), "-frames:v", &frames.to_string()])
            .args(["-pix_fmt", "yuv420p", "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", &params, "-f", "hevc", "pipe:1"])
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }

    #[test]
    fn slices_of_one_picture_stay_together_and_the_next_picture_ends_it() {
        let mut a = Assembler::default();
        assert!(a.push(&[nal(VPS, &[1]), nal(SPS, &[2]), nal(PPS, &[3])].concat()).is_empty());
        assert!(!a.waiting(), "parameter sets are no picture");
        assert!(a.push(&[nal(19, &[FIRST, 4]), nal(19, &[0, 5])].concat()).is_empty(), "nothing says it is complete yet");
        let done = a.push(&[nal(AUD, &[0x50]), nal(1, &[FIRST, 6])].concat());
        assert_eq!(done.len(), 1);
        assert!(done[0].key);
        let kinds: Vec<u8> = nal_units(&done[0].data).iter().filter_map(|n| nal_type(n)).collect();
        assert_eq!(kinds, [VPS, SPS, PPS, 19, 19]);
        // The phone said the picture is complete: no waiting for the next one.
        let last = a.finish().unwrap();
        assert_eq!((last.key, nal_units(&last.data).len()), (false, 1), "and the delimiter is left out");
        assert!(a.finish().is_none());
    }

    #[test]
    fn pictures_before_the_first_keyframe_are_dropped_and_a_bare_keyframe_gets_its_parameter_sets() {
        let mut a = Assembler::default();
        a.push(&nal(1, &[FIRST]));
        assert!(a.finish().is_none(), "nobody could decode it");
        a.push(&nal(19, &[FIRST]));
        assert!(a.finish().is_none(), "a keyframe without parameter sets is no start either");
        a.push(&[nal(VPS, &[1]), nal(SPS, &[2]), nal(PPS, &[3]), nal(19, &[FIRST])].concat());
        assert!(a.finish().unwrap().key);
        a.push(&nal(21, &[FIRST]));
        let again = a.finish().unwrap();
        let kinds: Vec<u8> = nal_units(&again.data).iter().filter_map(|n| nal_type(n)).collect();
        assert_eq!((again.key, kinds), (true, vec![VPS, SPS, PPS, 21]));
    }

    #[test]
    fn a_real_clip_gives_one_picture_per_frame_however_it_is_cut_up() {
        for params in ["keyint=30", "keyint=15:slices=4"] {
            let Some(clip) = clip("202x438", 60, params) else { return };
            let mut a = Assembler::default();
            let mut pictures = Vec::new();
            // NAL unit by NAL unit, as the phone's depacketiser hands them over.
            for unit in nal_units(&clip) {
                let mut one = Vec::new();
                append(&mut one, unit);
                pictures.extend(a.push(&one));
            }
            pictures.extend(a.finish());
            assert_eq!(pictures.len(), 60, "{params}");
            let keys = pictures.iter().filter(|p| p.key).count();
            assert!((2..=8).contains(&keys), "{params}: {keys}");
            assert!(pictures[0].key);
            let format = a.format().unwrap();
            assert_eq!((format.width, format.height), (202, 438), "the size without the padding");
            assert!(format.codec.starts_with("hev1.1.6.L"), "{}", format.codec);
        }
    }

    /// The codec string of a well-known stream: Main profile, level 4, progressive, frame-only, non-packed.
    #[test]
    fn the_codec_string_follows_the_standard() {
        let ptl = [0x01, 0x01, 0x60, 0, 0, 0, 0xB0, 0, 0, 0, 0, 0, 120];
        // sps id 0, 4:2:0, 1920x1088, window 0/0/0/4, then a stop bit.
        let mut bits = String::from("1010");
        for v in [1920u32, 1088] {
            let code = format!("{:b}", v + 1);
            bits.push_str(&"0".repeat(code.len() - 1));
            bits.push_str(&code);
        }
        bits.push_str("111100101");
        bits.push('1');
        while bits.len() % 8 != 0 {
            bits.push('0');
        }
        let rest: Vec<u8> = bits.as_bytes().chunks(8).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap()).collect();
        let mut body = [ptl.as_slice(), &rest].concat();
        // Emulation prevention, as an encoder writes it.
        let mut escaped = Vec::new();
        let mut zeros = 0;
        for b in body.drain(..) {
            if zeros >= 2 && b <= 3 {
                escaped.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            escaped.push(b);
        }
        let sps = [&[SPS << 1, 1], escaped.as_slice()].concat();
        assert_eq!(format_of(&sps), Some(Format { codec: "hev1.1.6.L120.B0".into(), width: 1920, height: 1080 }));
        for cut in 0..sps.len() - 1 {
            let _ = format_of(&sps[..cut]);
        }
    }
}
