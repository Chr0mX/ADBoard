//! Resizing pictures, for the text engine and the picture matcher, and PNGs that fit a size limit.

use crate::ocr::RgbImage;

/// How much each source pixel counts for one target pixel: the first source index, and the weights from there on.
type Weights = Vec<(usize, Vec<f32>)>;

/// A triangle filter as wide as the step between two target pixels, so shrinking averages instead of skipping pixels.
fn weights(from: usize, to: usize) -> Weights {
    let step = from as f32 / to as f32;
    let reach = step.max(1.0);
    (0..to)
        .map(|i| {
            let center = (i as f32 + 0.5) * step - 0.5;
            let first = (center - reach).ceil().max(0.0) as usize;
            let last = ((center + reach).floor() as usize).min(from - 1);
            let mut all: Vec<f32> = (first..=last).map(|s| (1.0 - (s as f32 - center).abs() / reach).max(0.0)).collect();
            let sum: f32 = all.iter().sum();
            if sum > 0.0 {
                all.iter_mut().for_each(|w| *w /= sum);
                (first, all)
            } else {
                (center.round().clamp(0.0, (from - 1) as f32) as usize, vec![1.0])
            }
        })
        .collect()
}

/// `image` at another size (each side at least one pixel).
pub fn resize(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    let (width, height) = (width.max(1), height.max(1));
    if (width, height) == (image.width, image.height) || image.width == 0 || image.height == 0 {
        return RgbImage { width: image.width, height: image.height, pixels: image.pixels.clone() };
    }
    let (w, h, stride) = (width as usize, height as usize, image.width as usize * 3);
    let across = weights(image.width as usize, w);
    let mut rows = vec![0f32; w * image.height as usize * 3];
    for (row, out) in image.pixels.chunks_exact(stride).zip(rows.chunks_exact_mut(w * 3)) {
        for (pixel, (first, weights)) in out.chunks_exact_mut(3).zip(&across) {
            for (source, weight) in row[first * 3..].chunks_exact(3).zip(weights) {
                for (sum, value) in pixel.iter_mut().zip(source) {
                    *sum += weight * f32::from(*value);
                }
            }
        }
    }
    let mut pixels = Vec::with_capacity(w * h * 3);
    let mut line = vec![0f32; w * 3];
    for (first, weights) in weights(image.height as usize, h) {
        line.fill(0.0);
        for (row, weight) in rows[first * w * 3..].chunks_exact(w * 3).zip(&weights) {
            for (sum, value) in line.iter_mut().zip(row) {
                *sum += weight * value;
            }
        }
        pixels.extend(line.iter().map(|v| v.round().clamp(0.0, 255.0) as u8));
    }
    RgbImage { width, height, pixels }
}

/// The smallest side a screenshot is scaled to while trying to get under the byte cap.
pub const SMALLEST_SIDE: u32 = 160;

/// `image` no longer than `max` on either side, each new pixel the average of those it covers.
fn shrink(image: &RgbImage, max: u32) -> RgbImage {
    let longest = image.width.max(image.height);
    if longest <= max || longest == 0 {
        return RgbImage {
            width: image.width,
            height: image.height,
            pixels: image.pixels.clone(),
        };
    }
    let size = |v: u32| (u64::from(v) * u64::from(max) / u64::from(longest)).max(1) as u32;
    let (width, height) = (size(image.width), size(image.height));
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    let span = |i: u32, new: u32, old: u32| {
        let from = (u64::from(i) * u64::from(old) / u64::from(new)) as usize;
        let to = (u64::from(i + 1) * u64::from(old) / u64::from(new)) as usize;
        from..to.max(from + 1)
    };
    for y in 0..height {
        let rows = span(y, height, image.height);
        for x in 0..width {
            let columns = span(x, width, image.width);
            let mut sum = [0u64; 3];
            for row in rows.clone() {
                for column in columns.clone() {
                    let at = (row * image.width as usize + column) * 3;
                    for (total, value) in sum.iter_mut().zip(&image.pixels[at..at + 3]) {
                        *total += u64::from(*value);
                    }
                }
            }
            let count = (rows.len() * columns.len()) as u64;
            pixels.extend(sum.iter().map(|total| (total / count) as u8));
        }
    }
    RgbImage {
        width,
        height,
        pixels,
    }
}

pub fn encode_png(image: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&image.pixels)
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub original: (u32, u32),
}

/// Scale a screenshot to fit both caps. Runs on the blocking pool.
pub fn fit(png: Vec<u8>, max_px: u32, max_bytes: usize) -> Result<Picture, String> {
    let image = crate::ocr::decode_png(&png)?;
    let original = (image.width, image.height);
    if image.width.max(image.height) <= max_px && png.len() <= max_bytes {
        return Ok(Picture {
            png,
            width: original.0,
            height: original.1,
            original,
        });
    }
    let mut side = max_px.min(image.width.max(image.height));
    loop {
        let small = shrink(&image, side);
        let png = encode_png(&small)?;
        if png.len() <= max_bytes {
            return Ok(Picture {
                width: small.width,
                height: small.height,
                png,
                original,
            });
        }
        if side <= SMALLEST_SIDE {
            return Err("the screenshot cannot be made small enough for the byte limit".into());
        }
        side = (side * 7 / 10).max(SMALLEST_SIDE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32, at: impl Fn(u32, u32) -> [u8; 3]) -> RgbImage {
        RgbImage { width, height, pixels: (0..height).flat_map(|y| (0..width).flat_map(move |x| [x, y])).collect::<Vec<_>>().chunks(2).flat_map(|p| at(p[0], p[1])).collect() }
    }

    #[test]
    fn shrinking_averages_and_keeps_places() {
        // A checkerboard of black and white pixels becomes grey, not stripes.
        let board = image(64, 64, |x, y| if (x + y) % 2 == 0 { [255; 3] } else { [0; 3] });
        let small = resize(&board, 16, 16);
        assert!(small.pixels.iter().all(|v| (100..=155).contains(v)), "{:?}", &small.pixels[..12]);
        // The left half red, the right half blue: still so at any size.
        let halves = image(40, 20, |x, _| if x < 20 { [200, 0, 0] } else { [0, 0, 200] });
        for (w, h) in [(10, 5), (100, 50)] {
            let out = resize(&halves, w, h);
            let at = |x: u32| &out.pixels[((h / 2 * w + x) * 3) as usize..][..3];
            assert_eq!((at(1)[0], at(1)[2], at(w - 2)[0], at(w - 2)[2]), (200, 0, 0, 200), "{w}×{h}");
        }
        assert_eq!(resize(&halves, 40, 20).pixels, halves.pixels);
        assert_eq!(resize(&halves, 0, 7).pixels.len(), 7 * 3);
    }
}
