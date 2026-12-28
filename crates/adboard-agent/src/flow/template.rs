//! Finds a small picture (an icon, a health bar, a button without text) on the screen.
//!
//! The step keeps the picture as a small PNG together with the size of the screen it was cut from. On another phone it is
//! looked for at the size it should have there, and a little larger and smaller. Comparing is normalized
//! cross-correlation over all three colours: 1 is the same picture, and a dimmed or differently coloured one scores
//! lower. A shrunken screen is searched first and only the best places are compared in full, so the work is bounded
//! whatever the picture and the screen.

use super::matching::Found;
use super::schema::TemplateSpec;
use crate::imaging::resize;
use crate::ocr::{self, Area, RgbImage};
use base64::Engine as _;
use std::time::{Duration, Instant};

/// A PNG of this many bytes at most is kept in a step.
pub const MAX_PNG_BYTES: usize = 48 * 1024;
pub const MIN_SIDE: u32 = 12;
pub const MAX_SIDE: u32 = 400;
/// The first, coarse search shrinks the picture's short side to about this.
const COARSE_SIDE: f64 = 10.0;
/// Pixels compared per place: in the coarse search, and in full.
const COARSE_SAMPLES: usize = 160;
const FULL_SAMPLES: usize = 900;
/// Places looked at in full, per size.
const CANDIDATES: usize = 12;
/// Sizes tried on each side of the expected one.
const SCALE_STEPS: i32 = 2;
/// A search that takes longer ends with an error.
// Longer in tests: they are built unoptimized and run many at once, so one search can pass 8 s there.
const TIME_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 120 } else { 8 });

/// The picture of a step, checked.
pub fn decode(spec: &TemplateSpec) -> Result<RgbImage, String> {
    let png = base64::engine::general_purpose::STANDARD.decode(spec.image.trim()).map_err(|_| "the picture is not valid base64")?;
    if png.len() > MAX_PNG_BYTES {
        return Err(format!("the picture is over {} KB: choose a smaller part of the screen", MAX_PNG_BYTES / 1024));
    }
    let image = ocr::decode_png(&png).map_err(|e| e.replace("screenshot", "picture"))?;
    if image.width.min(image.height) < MIN_SIDE || image.width.max(image.height) > MAX_SIDE {
        return Err(format!("the picture is {}×{}: each side needs {MIN_SIDE} to {MAX_SIDE} pixels", image.width, image.height));
    }
    let samples = Samples::of(&image, FULL_SAMPLES);
    if samples.spread < 4.0 * samples.values.len() as f64 {
        return Err("the picture is one flat colour: there is nothing to recognise".into());
    }
    Ok(image)
}

/// `image` cut to `area`, as a step keeps it: at most [`MAX_SIDE`] long and [`MAX_PNG_BYTES`] large.
pub fn cut(image: &RgbImage, area: Area) -> Result<(String, u32, u32), String> {
    let (part, _) = ocr::crop(image, area)?;
    if part.width.min(part.height) < MIN_SIDE {
        return Err(format!("the area is too small: each side needs at least {MIN_SIDE} pixels"));
    }
    if part.width.max(part.height) > MAX_SIDE {
        return Err(format!("the area is {}×{} pixels: choose a part of at most {MAX_SIDE}×{MAX_SIDE}, such as the icon alone", part.width, part.height));
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, part.width, part.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&part.pixels).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    let spec = TemplateSpec { image: base64::engine::general_purpose::STANDARD.encode(&png), ..TemplateSpec::blank() };
    decode(&spec)?;
    Ok((spec.image, part.width, part.height))
}

/// Evenly spread pixels of a picture, minus their average.
struct Samples {
    /// Offsets in pixels from the picture's corner.
    at: Vec<(u32, u32)>,
    /// Three values per pixel.
    values: Vec<f32>,
    raw: Vec<u8>,
    /// Sum of the squared values.
    spread: f64,
}

impl Samples {
    fn of(image: &RgbImage, most: usize) -> Self {
        let pixels = u64::from(image.width) * u64::from(image.height);
        let step = ((pixels as f64 / most as f64).sqrt().ceil() as u32).max(1);
        let places = |length: u32| {
            let count = length.div_ceil(step).max(1);
            (0..count).map(move |i| ((f64::from(i) + 0.5) * f64::from(length) / f64::from(count)) as u32)
        };
        let at: Vec<(u32, u32)> = places(image.height).flat_map(|y| places(image.width).map(move |x| (x, y))).collect();
        let raw: Vec<u8> = at.iter().flat_map(|&(x, y)| pixel(image, x, y)).collect();
        let mean = raw.iter().map(|&v| f64::from(v)).sum::<f64>() / raw.len() as f64;
        let values: Vec<f32> = raw.iter().map(|&v| (f64::from(v) - mean) as f32).collect();
        let spread = values.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
        Self { at, values, raw, spread }
    }

    /// How like the picture `screen` is at (left, top): 0 to 1.
    fn compare(&self, screen: &RgbImage, left: u32, top: u32) -> f64 {
        let (mut sum, mut squares, mut product, mut apart) = (0u64, 0u64, 0f32, 0u64);
        for ((&(x, y), wanted), raw) in self.at.iter().zip(self.values.chunks_exact(3)).zip(self.raw.chunks_exact(3)) {
            let at = ((top + y) as usize * screen.width as usize + (left + x) as usize) * 3;
            for ((&shown, &value), &raw) in screen.pixels[at..at + 3].iter().zip(wanted).zip(raw) {
                let shown = u64::from(shown);
                sum += shown;
                squares += shown * shown;
                product += shown as f32 * value;
                apart += shown.abs_diff(u64::from(raw));
            }
        }
        let n = self.values.len() as f64;
        let spread = squares as f64 - (sum as f64) * (sum as f64) / n;
        if spread <= 0.0 || self.spread <= 0.0 {
            return 0.0;
        }
        let alike = f64::from(product) / (spread * self.spread).sqrt();
        // Correlation alone does not see that the whole picture is darker.
        (alike * (1.0 - apart as f64 / n / 255.0)).clamp(0.0, 1.0)
    }
}

fn pixel(image: &RgbImage, x: u32, y: u32) -> [u8; 3] {
    let at = (y as usize * image.width as usize + x as usize) * 3;
    [image.pixels[at], image.pixels[at + 1], image.pixels[at + 2]]
}

/// How much larger the picture is on this screen than where it was cut from. The short sides are compared, so it also
/// holds when the phone was turned.
fn expected_scale(spec: &TemplateSpec, screen: (u32, u32)) -> f64 {
    let from = spec.screen_width.min(spec.screen_height);
    if from == 0 {
        return 1.0;
    }
    f64::from(screen.0.min(screen.1)) / f64::from(from)
}

/// A picture of (nearly) a whole screen, made to fit a screen of another shape: only the middle that a shorter screen
/// shows too, whether it lays things out from the top, from the middle or from the bottom. Without this the picture is
/// longer than the screen and is never found. A picture that already fits is returned as it is.
pub fn for_shape(spec: &TemplateSpec, screen: (u32, u32)) -> Result<TemplateSpec, String> {
    let (from_width, from_height) = (spec.screen_width, spec.screen_height);
    let landscape = from_width > from_height;
    let (short_from, long_from) = (from_width.min(from_height), from_width.max(from_height));
    let (short, long) = (screen.0.min(screen.1), screen.0.max(screen.1));
    // A turned screen shows something else.
    if short_from == 0 || short == 0 || landscape != (screen.0 > screen.1) {
        return Ok(spec.clone());
    }
    // The other screen's length, at the size the picture was taken.
    let other = f64::from(long) * f64::from(short_from) / f64::from(short);
    // Sizes are rounded: within a percent it is the same shape.
    if other >= f64::from(long_from) * 0.99 {
        return Ok(spec.clone());
    }
    let shared = (2.0 * other - f64::from(long_from)) * 0.9;
    let picture = decode(spec)?;
    let length = f64::from(if landscape { picture.width } else { picture.height });
    if length <= shared || shared < f64::from(MIN_SIDE) {
        return Ok(spec.clone());
    }
    let keep = shared / length;
    let from = (1.0 - keep) / 2.0;
    let area = if landscape { Area { x: from, y: 0.0, width: keep, height: 1.0 } } else { Area { x: 0.0, y: from, width: 1.0, height: keep } };
    let (image, _, _) = cut(&picture, area)?;
    Ok(TemplateSpec { image, ..spec.clone() })
}

/// Places this much alike are the same picture shown twice (or a pattern that goes on): the one nearest to where the
/// step looks is meant, not the one a rounding error prefers.
const TIE: f64 = 0.002;

/// The best place in `roi`, when it is like the picture enough. Of several equal ones the nearest to the middle of the
/// area, or on the whole screen the topmost. Blocking.
pub fn find(screen: &RgbImage, roi: Area, spec: &TemplateSpec) -> Result<Option<Found>, String> {
    let picture = decode(spec)?;
    let (part, offset) = ocr::crop(screen, roi)?;
    let expected = expected_scale(spec, (screen.width, screen.height));
    let started = Instant::now();
    let steps = if spec.scale_tolerance > 0.0 { SCALE_STEPS } else { 0 };
    // The expected size first: an equal score later does not replace it.
    let mut sizes: Vec<i32> = (-steps..=steps).collect();
    sizes.sort_by_key(|s| s.abs());

    let whole = roi.width >= 0.99 && roi.height >= 0.99;
    let (mid_x, mid_y) = if whole { (0.0, 0.0) } else { (f64::from(part.width) / 2.0, f64::from(part.height) / 2.0) };
    let far = f64::from(part.width).hypot(f64::from(part.height)).max(1.0);
    // A likeness, less a little for being far from there. `x`, `y`: the middle of the place.
    let rank = |score: f64, x: f64, y: f64| score - TIE * (x - mid_x).hypot(y - mid_y) / far;

    // Rank, likeness, place.
    let mut best: Option<(f64, f64, [u32; 4])> = None;
    // The shrunken screens, by how much they are shrunk: most sizes share one.
    let mut shrunk: Vec<(u32, RgbImage)> = Vec::new();
    for size in sizes {
        let scale = expected * (1.0 + spec.scale_tolerance * f64::from(size) / f64::from(SCALE_STEPS));
        let side = |n: u32| (f64::from(n) * scale).round().max(4.0) as u32;
        let (width, height) = (side(picture.width), side(picture.height));
        if width > part.width || height > part.height {
            continue;
        }
        let by = ((f64::from(width.min(height)) / COARSE_SIDE).floor() as u32).clamp(1, 16);
        if !shrunk.iter().any(|(b, _)| *b == by) {
            shrunk.push((by, resize(&part, (part.width / by).max(1), (part.height / by).max(1))));
        }
        let coarse = &shrunk.iter().find(|(b, _)| *b == by).expect("just made").1;
        let small = Samples::of(&resize(&picture, (width / by).max(2), (height / by).max(2)), COARSE_SAMPLES);
        let full = Samples::of(&resize(&picture, width, height), FULL_SAMPLES);

        let mut places: Vec<(f64, u32, u32)> = Vec::new();
        let (last_x, last_y) = (coarse.width.saturating_sub((width / by).max(2)), coarse.height.saturating_sub((height / by).max(2)));
        for y in 0..=last_y {
            if started.elapsed() > TIME_LIMIT {
                return Err(format!("looking for the picture took over {} s: look in a smaller area", TIME_LIMIT.as_secs()));
            }
            for x in 0..=last_x {
                let score = rank(small.compare(coarse, x, y), f64::from(x * by + width / 2), f64::from(y * by + height / 2));
                // One place per spot: neighbours of a better one add nothing.
                match places.iter().position(|(_, px, py)| px.abs_diff(x) <= 2 && py.abs_diff(y) <= 2) {
                    Some(i) if places[i].0 >= score => continue,
                    Some(i) => places[i] = (score, x, y),
                    None if places.len() < CANDIDATES => places.push((score, x, y)),
                    None => {
                        let worst = (0..places.len()).min_by(|&a, &b| places[a].0.total_cmp(&places[b].0)).expect("there are places");
                        if places[worst].0 < score {
                            places[worst] = (score, x, y);
                        }
                    }
                }
            }
        }
        places.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, x, y) in places {
            let range = |n: u32, last: u32| (n * by).saturating_sub(by)..=(n * by + by).min(last);
            for top in range(y, part.height - height) {
                for left in range(x, part.width - width) {
                    let score = full.compare(&part, left, top);
                    let ranked = rank(score, f64::from(left + width / 2), f64::from(top + height / 2));
                    if best.as_ref().is_none_or(|(r, _, _)| ranked > *r + 1e-9) {
                        best = Some((ranked, score, [left, top, width, height]));
                    }
                }
            }
        }
        // As good as the same picture: other sizes cannot be better.
        if best.as_ref().is_some_and(|(_, s, _)| *s > 0.98) {
            break;
        }
    }
    let (sw, sh) = (f64::from(screen.width), f64::from(screen.height));
    Ok(best.filter(|(_, score, _)| *score + 1e-9 >= spec.min_similarity).map(|(_, similarity, [x, y, w, h])| Found {
        text: "the picture".into(),
        value: String::new(),
        similarity,
        confidence: None,
        area: Area { x: f64::from(x + offset.0) / sw, y: f64::from(y + offset.1) / sh, width: f64::from(w) / sw, height: f64::from(h) / sh },
        line: 0,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen with a noisy background, a heart icon and lookalikes: the same heart in blue, and a dimmed one.
    fn screen(width: u32, height: u32, hearts: &[(f64, f64, f64, [u8; 3])]) -> RgbImage {
        let unit = f64::from(width.min(height));
        let mut pixels = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (f64::from(x) / unit, f64::from(y) / unit);
                let mut color = [(40.0 + 30.0 * (u * 23.0).sin() * (v * 17.0).cos()) as u8, (52.0 + 20.0 * (v * 31.0).sin()) as u8, 70];
                for &(cx, cy, r, tint) in hearts {
                    let (hx, hy) = ((u - cx) / r, -(v - cy) / r);
                    let a = hx * hx + hy * hy - 1.0;
                    if a * a * a - hx * hx * hy * hy * hy <= 0.0 {
                        color = tint;
                    }
                }
                pixels.extend(color);
            }
        }
        RgbImage { width, height, pixels }
    }

    const RED: [u8; 3] = [230, 40, 60];
    const BLUE: [u8; 3] = [40, 60, 230];
    const DIM: [u8; 3] = [90, 20, 30];

    fn heart_from(image: &RgbImage, cx: f64, cy: f64, r: f64) -> TemplateSpec {
        let unit = f64::from(image.width.min(image.height));
        let area = Area { x: (cx - 1.3 * r) * unit / f64::from(image.width), y: (cy - 1.3 * r) * unit / f64::from(image.height), width: 2.6 * r * unit / f64::from(image.width), height: 2.6 * r * unit / f64::from(image.height) };
        let (png, _, _) = cut(image, area).unwrap();
        TemplateSpec { image: png, screen_width: image.width, screen_height: image.height, ..TemplateSpec::blank() }
    }

    fn center(found: &Found, image: &RgbImage) -> (f64, f64) {
        let unit = f64::from(image.width.min(image.height));
        let (x, y) = found.area.center();
        (x * f64::from(image.width) / unit, y * f64::from(image.height) / unit)
    }

    #[test]
    fn a_picture_is_found_where_it_is_and_lookalikes_are_not() {
        let image = screen(540, 1170, &[(0.3, 0.5, 0.05, BLUE), (0.7, 0.5, 0.05, DIM), (0.62, 1.6, 0.05, RED)]);
        let spec = heart_from(&image, 0.62, 1.6, 0.05);
        let found = find(&image, Area::FULL, &spec).unwrap().expect("the red heart");
        let (x, y) = center(&found, &image);
        assert!((x - 0.62).abs() < 0.01 && (y - 1.6).abs() < 0.01 && found.similarity > 0.97, "{found:?}");
        // Only the lookalikes: not found.
        let without = screen(540, 1170, &[(0.3, 0.5, 0.05, BLUE), (0.7, 0.5, 0.05, DIM)]);
        assert_eq!(find(&without, Area::FULL, &spec).unwrap(), None);
        // Outside the area it is not looked for.
        assert_eq!(find(&image, Area { x: 0.0, y: 0.0, width: 1.0, height: 0.5 }, &spec).unwrap(), None);
    }

    #[test]
    fn another_resolution_and_a_little_other_size_still_match() {
        let small = screen(360, 780, &[(0.5, 1.0, 0.06, RED)]);
        let spec = heart_from(&small, 0.5, 1.0, 0.06);
        // A larger phone; and one that shows the icon 8 % larger than expected.
        for (width, height, r) in [(720, 1600, 0.06), (540, 1200, 0.065)] {
            let image = screen(width, height, &[(0.25, 1.4, r, RED)]);
            let found = find(&image, Area::FULL, &spec).unwrap().unwrap_or_else(|| panic!("{width}×{height}"));
            let (x, y) = center(&found, &image);
            assert!((x - 0.25).abs() < 0.02 && (y - 1.4).abs() < 0.02, "{width}×{height}: {found:?}");
        }
        // Turned: the short sides decide the size.
        let turned = screen(1600, 720, &[(1.5, 0.4, 0.06, RED)]);
        assert!(find(&turned, Area::FULL, &spec).unwrap().is_some());
        // Twice the size is another thing.
        let mut strict = spec.clone();
        strict.scale_tolerance = 0.0;
        assert_eq!(find(&screen(360, 780, &[(0.5, 1.0, 0.12, RED)]), Area::FULL, &strict).unwrap(), None);
    }

    #[test]
    fn of_equal_pictures_the_nearest_to_the_area_is_meant() {
        // The same icon, 40 pixels large, on three rows of a list.
        let mut pixels = vec![30u8; 400 * 800 * 3];
        for top in [100, 380, 660] {
            for (y, x) in (0..40usize).flat_map(|y| (0..40usize).map(move |x| (y, x))) {
                let at = ((top + y) * 400 + 180 + x) * 3;
                pixels[at..at + 3].copy_from_slice(&if x > y { RED } else { BLUE });
            }
        }
        let image = RgbImage { width: 400, height: 800, pixels };
        let icon = cut(&image, Area { x: 0.425, y: 0.4625, width: 0.15, height: 0.075 }).unwrap().0;
        let spec = TemplateSpec { image: icon, screen_width: 400, screen_height: 800, ..TemplateSpec::blank() };
        // Flat colours look the same a pixel further on.
        let expect = |y: f64, height: f64, row: f64| {
            let middle = find(&image, Area { x: 0.0, y, width: 1.0, height }, &spec).unwrap().unwrap().area.center().1 * 800.0;
            assert!((middle - row).abs() <= 2.0, "from {y}: {middle}, not {row}");
        };
        expect(0.1, 0.8, 400.0);
        expect(0.4, 0.6, 680.0);
        expect(0.0, 1.0, 120.0);
    }

    #[test]
    fn pictures_that_cannot_work_are_refused() {
        let image = screen(540, 1170, &[(0.5, 1.0, 0.05, RED)]);
        let flat = RgbImage { width: 540, height: 1170, pixels: vec![90; 540 * 1170 * 3] };
        let area = |w: f64, h: f64| Area { x: 0.1, y: 0.1, width: w, height: h };
        assert!(cut(&flat, area(0.1, 0.05)).unwrap_err().contains("one flat colour"));
        assert!(cut(&image, area(0.02, 0.1)).unwrap_err().contains("too small"));
        assert!(cut(&image, area(0.9, 0.05)).unwrap_err().contains("at most 400"));
        let spec = |image: &str| TemplateSpec { image: image.into(), ..TemplateSpec::blank() };
        assert!(decode(&spec("%%%")).err().unwrap().contains("base64"));
        assert!(decode(&spec("aGVsbG8=")).err().unwrap().contains("picture is not a PNG"));
        assert!(decode(&spec(&"AAAA".repeat(MAX_PNG_BYTES))).err().unwrap().contains("48 KB"));
        // Larger than the area it is looked for in: not there.
        assert_eq!(find(&image, area(0.03, 0.02), &heart_from(&image, 0.5, 1.0, 0.05)).unwrap(), None);
    }

    /// The whole screen of a large phone, optimized or not, stays far under the limit.
    #[test]
    fn the_search_is_bounded() {
        let image = screen(1080, 2400, &[(0.8, 2.0, 0.03, RED)]);
        let spec = heart_from(&image, 0.8, 2.0, 0.03);
        let started = Instant::now();
        assert!(find(&image, Area::FULL, &spec).unwrap().is_some());
        eprintln!("full screen search: {:?}", started.elapsed());
        assert!(started.elapsed() < TIME_LIMIT);
    }

    /// Coloured blocks, so that a shrunk picture still has something to recognise.
    fn blocks(width: u32, height: u32) -> RgbImage {
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x / 40, y / 40)))
            .flat_map(|(i, j)| {
                let h = (i + 1).wrapping_mul(0x9E37_79B1) ^ (j + 1).wrapping_mul(0x85EB_CA6B);
                let h = h.wrapping_mul(0xC2B2_AE35);
                [(h >> 24) as u8, (h >> 16) as u8, (h >> 8) as u8]
            })
            .collect();
        RgbImage { width, height, pixels }
    }

    fn rows(image: &RgbImage, from: u32, height: u32) -> RgbImage {
        let stride = image.width as usize * 3;
        RgbImage { width: image.width, height, pixels: image.pixels[from as usize * stride..(from + height) as usize * stride].to_vec() }
    }

    fn turned(image: &RgbImage) -> RgbImage {
        let (w, h) = (image.width, image.height);
        let pixels = (0..w).flat_map(|x| (0..h).flat_map(move |y| pixel(image, x, y))).collect();
        RgbImage { width: h, height: w, pixels }
    }

    /// The whole-screen picture of a leader, as the page sends it: the middle 90 %, shrunk.
    fn whole(leader: &RgbImage) -> TemplateSpec {
        let small = resize(leader, leader.width / 2, leader.height / 2);
        let (image, _, _) = cut(&small, Area { x: 0.05, y: 0.05, width: 0.9, height: 0.9 }).unwrap();
        TemplateSpec { image, screen_width: small.width, screen_height: small.height, min_similarity: 0.8, ..TemplateSpec::blank() }
    }

    #[test]
    fn a_whole_screen_picture_is_found_on_a_shorter_screen_however_it_is_laid_out() {
        // 20:9, and a 16:9 screen showing the same things from its top, its middle or its bottom.
        let leader = blocks(360, 800);
        let spec = whole(&leader);
        for from in [0, 80, 160] {
            let shorter = rows(&leader, from, 640);
            assert!(find(&shorter, Area::FULL, &spec).unwrap().is_none(), "the whole picture has no room there");
            let fitted = for_shape(&spec, (shorter.width, shorter.height)).unwrap();
            assert!(find(&shorter, Area::FULL, &fitted).unwrap().is_some(), "from {from}");
            // The same turned on its side.
            let (leader, shorter) = (turned(&leader), turned(&shorter));
            let fitted = for_shape(&whole(&leader), (shorter.width, shorter.height)).unwrap();
            assert!(find(&shorter, Area::FULL, &fitted).unwrap().is_some(), "turned, from {from}");
        }
        // Another screen altogether is still not taken for it.
        let other = rows(&blocks(360, 1600), 800, 640);
        let fitted = for_shape(&spec, (360, 640)).unwrap();
        assert!(find(&other, Area::FULL, &fitted).unwrap().is_none());
    }

    #[test]
    fn a_picture_that_fits_is_left_alone() {
        let spec = whole(&blocks(360, 800));
        for same in [(360, 800), (1080, 2400), (1081, 2400), (360, 900), (800, 360)] {
            assert_eq!(for_shape(&spec, same).unwrap(), spec, "{same:?}");
        }
        assert_ne!(for_shape(&spec, (1080, 1920)).unwrap().image, spec.image);
    }
}
