//! PaddleOCR as a second [`TextEngine`]: optional, for text the built-in engine cannot read (Chinese, Japanese and other
//! scripts, game fonts), and with a confidence for every line.
//!
//! PaddlePaddle publishes its models as ONNX files (Apache-2.0). They run on `rten`, the pure-Rust runtime the built-in
//! engine already uses, so there is no further program, DLL or build step: ADBoard only needs the files in a folder
//! (`make fetch-paddle-ocr`). The steps are PaddleOCR's own: one model marks the pixels that belong to text, each marked
//! patch becomes a box, and a second model reads each box as one line of characters.
//!
//! Only upright, horizontal text is read; PaddleOCR's extra models for turned lines are not used.

use super::{EngineLine, PixelRect, RgbImage, TextEngine};
use crate::imaging::resize;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tokio::sync::Semaphore;

pub const DETECTION: &str = "detection.onnx";
pub const RECOGNITION: &str = "recognition.onnx";
/// The model's own settings; the characters it can write are in it.
pub const RECOGNITION_SETTINGS: &str = "recognition.yml";
const DETECTION_SETTINGS: &str = "detection.yml";

/// The picture is shrunk to this many pixels on its long side before text is looked for.
const LONG_SIDE: u32 = 1280;
/// Lines are read at this height.
const LINE_HEIGHT: u32 = 48;
/// The model was trained on lines at least this wide; shorter ones are padded.
const LINE_WIDTH: u32 = 320;
const MAX_LINE_WIDTH: u32 = 3200;
/// Lines read together.
const BATCH: usize = 8;
const MAX_LINES: usize = 400;

/// How a patch of marked pixels becomes a box.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoxRules {
    /// A pixel at or over this belongs to text.
    pixel: f32,
    /// The average a box needs.
    score: f32,
    /// The model marks the inner part of a line: how far to grow it.
    grow: f32,
}

impl Default for BoxRules {
    fn default() -> Self {
        Self { pixel: 0.3, score: 0.6, grow: 1.5 }
    }
}

impl BoxRules {
    /// From the detection model's settings file, where they differ between versions.
    fn read(settings: &str) -> Self {
        let value = |name: &str| {
            settings.lines().find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':')?.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0)
        };
        let usual = Self::default();
        Self {
            pixel: value("thresh").filter(|v| *v < 1.0).unwrap_or(usual.pixel),
            score: value("box_thresh").filter(|v| *v < 1.0).unwrap_or(usual.score),
            grow: value("unclip_ratio").filter(|v| *v < 5.0).unwrap_or(usual.grow),
        }
    }
}

/// One entry of the YAML character list: plain, `'quoted'` or `"quoted"`.
fn yaml_text(raw: &str) -> String {
    if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')).filter(|_| raw.len() > 1) {
        return inner.replace("''", "'");
    }
    if let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).filter(|_| raw.len() > 1) {
        return serde_json::from_str(&format!("\"{inner}\"")).unwrap_or_else(|_| inner.to_string());
    }
    raw.to_string()
}

/// The characters in the order the model numbers them.
fn read_characters(settings: &str) -> Vec<String> {
    let mut lines = settings.lines().skip_while(|l| l.trim_end() != "character_dict:" && l.trim() != "character_dict:");
    let Some(head) = lines.next() else { return Vec::new() };
    let indent = head.len() - head.trim_start().len();
    lines
        .map_while(|line| {
            let depth = line.len() - line.trim_start_matches(' ').len();
            (depth >= indent).then(|| line[depth..].strip_prefix("- ")).flatten()
        })
        .map(yaml_text)
        .collect()
}

pub struct Paddle {
    detection: rten::Model,
    recognition: rten::Model,
    rules: BoxRules,
    /// Index 0 is "nothing", the last one a space.
    characters: Vec<String>,
}

/// The files this engine needs from `dir`, when they are all there.
pub fn model_files(dir: &Path) -> Option<[PathBuf; 3]> {
    let files = [DETECTION, RECOGNITION, RECOGNITION_SETTINGS].map(|name| dir.join(name));
    files.iter().all(|f| f.is_file()).then_some(files)
}

impl Paddle {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let [detection, recognition, settings] = model_files(dir).ok_or_else(|| format!("{DETECTION}, {RECOGNITION} and {RECOGNITION_SETTINGS} are not all in {}", dir.display()))?;
        let load = |path: &Path| rten::Model::load_file(path).map_err(|e| format!("cannot load {}: {e}", path.display()));
        let characters = read_characters(&std::fs::read_to_string(&settings).map_err(|e| format!("cannot read {}: {e}", settings.display()))?);
        if characters.is_empty() {
            return Err(format!("there is no character list in {}", settings.display()));
        }
        let characters = std::iter::once(String::new()).chain(characters).chain(std::iter::once(" ".into())).collect();
        let rules = std::fs::read_to_string(dir.join(DETECTION_SETTINGS)).map(|s| BoxRules::read(&s)).unwrap_or_default();
        Ok(Self { detection: load(&detection)?, recognition: load(&recognition)?, rules, characters })
    }

    /// Where the lines are, in pixels of `image`.
    fn find_lines(&self, image: &RgbImage) -> Result<Vec<PixelRect>, String> {
        let scale = (LONG_SIDE as f32 / image.width.max(image.height) as f32).min(1.0);
        // The model halves its input five times.
        let side = |n: u32| (((n as f32 * scale / 32.0).round() as u32) * 32).max(32);
        let (width, height) = (side(image.width), side(image.height));
        let input = to_input(&[resize(image, width, height)], width, height, [0.485, 0.456, 0.406], [0.229, 0.224, 0.225]);
        let marked = run(&self.detection, input)?;
        let marked: NdTensor<f32, 4> = marked.try_into().map_err(|_| "the detection model gave something else than a map")?;
        if marked.shape() != [1, 1, height as usize, width as usize] {
            return Err("the detection model gave a map of another size".into());
        }
        let map: Vec<f32> = marked.iter().copied().collect();
        let (sx, sy) = (image.width as f32 / width as f32, image.height as f32 / height as f32);
        let mut boxes: Vec<PixelRect> = patches(&map, width as usize, height as usize, &self.rules)
            .into_iter()
            .map(|[left, top, right, bottom]| PixelRect {
                left: (left * sx).floor().max(0.0) as i32,
                top: (top * sy).floor().max(0.0) as i32,
                right: ((right * sx).ceil() as i32).min(image.width as i32),
                bottom: ((bottom * sy).ceil() as i32).min(image.height as i32),
            })
            .filter(|r| r.right - r.left >= 4 && r.bottom - r.top >= 4)
            .collect();
        in_reading_order(&mut boxes);
        boxes.truncate(MAX_LINES);
        Ok(boxes)
    }

    fn read_lines(&self, image: &RgbImage, boxes: &[PixelRect]) -> Result<Vec<Option<EngineLine>>, String> {
        let width_of = |r: &PixelRect| ((r.right - r.left) as f32 * LINE_HEIGHT as f32 / (r.bottom - r.top) as f32).ceil().clamp(LINE_HEIGHT as f32 / 2.0, MAX_LINE_WIDTH as f32) as u32;
        // Lines of about the same width together: the shorter ones are padded to the longest.
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by_key(|&i| width_of(&boxes[i]));
        let mut out: Vec<Option<EngineLine>> = boxes.iter().map(|_| None).collect();
        for group in order.chunks(BATCH) {
            let widest = group.iter().map(|&i| width_of(&boxes[i])).max().unwrap_or(0).max(LINE_WIDTH).next_multiple_of(32);
            let pictures: Vec<RgbImage> = group.iter().map(|&i| resize(&cut(image, &boxes[i]), width_of(&boxes[i]), LINE_HEIGHT)).collect();
            let read = run(&self.recognition, to_input(&pictures, widest, LINE_HEIGHT, [0.5; 3], [0.5; 3]))?;
            let read: NdTensor<f32, 3> = read.try_into().map_err(|_| "the recognition model gave something else than characters")?;
            let [lines, places, classes] = read.shape();
            if lines != group.len() || classes != self.characters.len() || places == 0 {
                return Err(format!("the recognition model knows {classes} characters and its list has {}: the files do not belong together", self.characters.len()));
            }
            let read: Vec<f32> = read.iter().copied().collect();
            for (&index, one) in group.iter().zip(read.chunks_exact(places * classes)) {
                out[index] = self.spell(one, &boxes[index], widest as f32 / places as f32 / width_of(&boxes[index]) as f32);
            }
        }
        Ok(out)
    }

    /// The most likely character at each place, without repeats and gaps. `share`: how much of the line one place covers.
    fn spell(&self, places: &[f32], area: &PixelRect, share: f32) -> Option<EngineLine> {
        let mut found: Vec<(usize, usize, f32)> = Vec::new();
        let mut last = 0;
        for (at, scores) in places.chunks_exact(self.characters.len()).enumerate() {
            let (best, score) = scores.iter().enumerate().fold((0, f32::MIN), |top, (i, &s)| if s > top.1 { (i, s) } else { top });
            if best != 0 && best != last {
                found.push((at, best, score));
            }
            last = best;
        }
        if found.is_empty() {
            return None;
        }
        let confidence = (found.iter().map(|(_, _, s)| s).sum::<f32>() / found.len() as f32).clamp(0.0, 1.0);
        let width = (area.right - area.left) as f32;
        let x = |place: f32| area.left + (place * share * width).round().clamp(0.0, width) as i32;
        let mut text = String::new();
        let mut chars = Vec::new();
        for (i, &(at, which, _)) in found.iter().enumerate() {
            // A character ends half way to the next one; the model says where each one is, not how wide it is.
            let from = if i == 0 { 0.0 } else { (found[i - 1].0 + at) as f32 / 2.0 + 0.5 };
            let to = found.get(i + 1).map_or(f32::MAX, |next| (at + next.0) as f32 / 2.0 + 0.5);
            let rect = PixelRect { left: x(from), top: area.top, right: if to == f32::MAX { area.right } else { x(to) }, bottom: area.bottom };
            for c in self.characters[which].chars() {
                text.push(c);
                chars.push(rect);
            }
        }
        Some(EngineLine { text, rect: *area, chars, confidence: Some(confidence) })
    }
}

fn run(model: &rten::Model, input: Tensor<f32>) -> Result<Tensor<f32>, String> {
    let out = model.run_one(input.view().into(), None).map_err(|e| e.to_string())?;
    out.try_into().map_err(|_| "the model did not give numbers".to_string())
}

/// Pictures of one height side by side in a batch, blue first as PaddleOCR trains them, padded on the right with zeros.
fn to_input(pictures: &[RgbImage], width: u32, height: u32, mean: [f32; 3], spread: [f32; 3]) -> Tensor<f32> {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0f32; pictures.len() * 3 * w * h];
    for (picture, out) in pictures.iter().zip(data.chunks_exact_mut(3 * w * h)) {
        for (channel, plane) in out.chunks_exact_mut(w * h).enumerate() {
            for (row, line) in picture.pixels.chunks_exact(picture.width as usize * 3).zip(plane.chunks_exact_mut(w)) {
                for (pixel, value) in row.chunks_exact(3).zip(line) {
                    *value = (f32::from(pixel[2 - channel]) / 255.0 - mean[channel]) / spread[channel];
                }
            }
        }
    }
    Tensor::from_data(&[pictures.len(), 3, h, w], data)
}

fn cut(image: &RgbImage, r: &PixelRect) -> RgbImage {
    let stride = image.width as usize * 3;
    let (left, right) = (r.left as usize * 3, r.right as usize * 3);
    let pixels = (r.top as usize..r.bottom as usize).flat_map(|y| &image.pixels[y * stride + left..y * stride + right]).copied().collect();
    RgbImage { width: (r.right - r.left) as u32, height: (r.bottom - r.top) as u32, pixels }
}

/// Each patch of connected text pixels as a box (left, top, right, bottom) grown to the whole line.
fn patches(map: &[f32], width: usize, height: usize, rules: &BoxRules) -> Vec<[f32; 4]> {
    let mut seen = vec![false; map.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] < rules.pixel {
            continue;
        }
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        let (mut sum, mut count) = (0f32, 0usize);
        seen[start] = true;
        stack.push(start);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % width, at / width);
            (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
            sum += map[at];
            count += 1;
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let next = ny * width + nx;
                    if !seen[next] && map[next] >= rules.pixel {
                        seen[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        let (w, h) = ((right - left) as f32, (bottom - top) as f32);
        if count < 9 || w < 3.0 || h < 3.0 || sum / (count as f32) < rules.score {
            continue;
        }
        let by = w * h * rules.grow / (2.0 * (w + h));
        out.push([left as f32 - by, top as f32 - by, (right as f32 + by).min(width as f32), (bottom as f32 + by).min(height as f32)]);
    }
    out
}

/// Top to bottom, and left to right among boxes in one row.
fn in_reading_order(boxes: &mut Vec<PixelRect>) {
    boxes.sort_by_key(|r| (r.top + r.bottom, r.left));
    let mut rows: Vec<Vec<PixelRect>> = Vec::new();
    for r in boxes.drain(..) {
        let same_row = rows.last().and_then(|row| row.first()).is_some_and(|first| {
            let middle = (r.top + r.bottom) / 2;
            middle > first.top && middle < first.bottom && (r.bottom - r.top) < 2 * (first.bottom - first.top)
        });
        match rows.last_mut().filter(|_| same_row) {
            Some(row) => row.push(r),
            None => rows.push(vec![r]),
        }
    }
    for mut row in rows {
        row.sort_by_key(|r| r.left);
        boxes.extend(row);
    }
}

impl TextEngine for Paddle {
    fn name(&self) -> &str {
        "paddle"
    }

    fn recognize(&self, image: &RgbImage) -> Result<Vec<EngineLine>, String> {
        let boxes = self.find_lines(image)?;
        Ok(self.read_lines(image, &boxes)?.into_iter().flatten().filter(|line| !line.text.trim().is_empty()).collect())
    }

    /// Two reads do not disturb each other, and one does not fill every core for all of its time.
    fn gate(&self) -> &'static Semaphore {
        static GATE: OnceLock<Semaphore> = OnceLock::new();
        GATE.get_or_init(|| Semaphore::new(std::thread::available_parallelism().map_or(1, |n| n.get() / 4).clamp(1, 4)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_character_list_is_read_as_yaml_writes_it() {
        let settings = "PostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - '!'\n  - '\"'\n  - ''''\n  - \\\n  - 一\n  - \u{3000}\n  - '0'\n  - \"\\u00e9\"\nOther: 1\n  - x\n";
        assert_eq!(read_characters(settings), ["!", "\"", "'", "\\", "一", "\u{3000}", "0", "é"]);
        assert!(read_characters("Global:\n  model_name: x\n").is_empty());
    }

    #[test]
    fn box_rules_come_from_the_model_or_are_the_usual_ones() {
        let read = BoxRules::read("PostProcess:\n  box_thresh: 0.45\n  max_candidates: 3000\n  name: DBPostProcess\n  thresh: 0.2\n  unclip_ratio: 1.4\n");
        assert_eq!(read, BoxRules { pixel: 0.2, score: 0.45, grow: 1.4 });
        assert_eq!(BoxRules::read("thresh: nan\nbox_thresh: 7"), BoxRules::default());
    }

    #[test]
    fn patches_become_grown_boxes_and_noise_is_left_out() {
        let (w, h) = (100, 40);
        let mut map = vec![0f32; w * h];
        let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, v: f32| (y0..y1).for_each(|y| map[y * w + x0..y * w + x1].fill(v));
        fill(10, 10, 60, 20, 0.9);
        fill(70, 10, 90, 20, 0.4); // marked, but not sure enough
        fill(5, 30, 7, 32, 0.9); // a speck
        let found = patches(&map, w, h, &BoxRules::default());
        assert_eq!(found.len(), 1);
        // 50 × 10 grown by 500 · 1.5 / 120 on every side.
        assert_eq!(found[0], [3.75, 3.75, 66.25, 26.25]);
    }

    #[test]
    fn boxes_are_read_row_by_row() {
        let r = |left, top, right, bottom| PixelRect { left, top, right, bottom };
        let mut boxes = vec![r(500, 98, 700, 142), r(10, 200, 90, 240), r(10, 100, 200, 140)];
        in_reading_order(&mut boxes);
        assert_eq!(boxes.iter().map(|b| (b.left, b.top)).collect::<Vec<_>>(), [(10, 100), (500, 98), (10, 200)]);
    }

    /// The real models, where they are installed (`make fetch-paddle-ocr`).
    #[test]
    fn reads_scripts_the_built_in_engine_does_not_know() {
        let Some(dir) = super::super::EngineId::Paddle.models_dir().filter(|d| model_files(d).is_some()) else {
            eprintln!("skipped: PaddleOCR models not installed");
            return;
        };
        let engine = Paddle::load(&dir).unwrap();
        let image = super::super::decode_png(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/ocr-scripts.png")).unwrap()).unwrap();
        let lines = engine.recognize(&image).unwrap();
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        // PaddleOCR often leaves out the gap between words in big letters; fuzzy matching forgives it.
        let texts: Vec<String> = texts.iter().map(|t| t.replace("PLAY NOW", "PLAYNOW")).collect();
        assert_eq!(texts, ["登录游戏", "キャンセル", "Größe: 12,5 GB", "PLAYNOW", "确认"]);
        assert!(lines.iter().all(|l| l.confidence.is_some_and(|c| c > 0.8 && c <= 1.0)));
        // "登录游戏" was drawn at x 60–316, y 60–124; its last character is tapped on its own.
        let first = &lines[0];
        assert!((first.rect.left - 60).abs() < 24 && (first.rect.right - 316).abs() < 24 && (first.rect.top - 60).abs() < 24, "{:?}", first.rect);
        let last = first.chars.last().unwrap();
        assert!(((last.left + last.right) / 2 - 284).abs() < 24, "{last:?}");
    }
}
