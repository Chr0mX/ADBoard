//! Coordinate math: everything is 0–1 of the screen until just before
//! dispatch, when the gesture path turns it into integer pixels clamped to
//! `0..=size-1` with `to_pixel`.

use super::schema::{Point, Roi};
use crate::ocr::Area;

/// 0–1 → 0, or a pixel in `0..=size-1`. Not-a-number is 0.
pub fn to_pixel(v: f64, size: u32) -> u32 {
    let last = size.saturating_sub(1);
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    ((v * f64::from(last)).round() as u32).min(last)
}

#[cfg(test)]
pub fn to_pixels(point: Point, width: u32, height: u32) -> (u32, u32) {
    (to_pixel(point.x, width), to_pixel(point.y, height))
}

pub fn clamp_point(point: Point) -> Point {
    let unit = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    Point { x: unit(point.x), y: unit(point.y) }
}

/// The center of a match moved by `offset`, kept on the screen.
pub fn anchored(area: Area, offset: Point) -> Point {
    let (x, y) = area.center();
    clamp_point(Point { x: x + offset.x, y: y + offset.y })
}

impl From<Roi> for Area {
    fn from(r: Roi) -> Self {
        Area { x: r.x, y: r.y, width: r.width, height: r.height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_round_and_clamp_on_several_screens() {
        for (w, h) in [(1080u32, 2400u32), (720, 1600), (1080, 1920)] {
            assert_eq!(to_pixels(Point { x: 0.0, y: 0.0 }, w, h), (0, 0));
            assert_eq!(to_pixels(Point { x: 1.0, y: 1.0 }, w, h), (w - 1, h - 1));
            assert_eq!(to_pixels(Point { x: -3.0, y: 7.0 }, w, h), (0, h - 1));
            assert_eq!(to_pixels(Point { x: 0.5, y: 0.5 }, w, h), (((w - 1) as f64 / 2.0).round() as u32, ((h - 1) as f64 / 2.0).round() as u32));
        }
        assert_eq!(to_pixels(Point { x: f64::NAN, y: f64::INFINITY }, 1080, 2400), (0, 0));
        assert_eq!(to_pixel(0.5, 0), 0, "a screen of unknown size never underflows");
    }

    #[test]
    fn an_offset_tap_stays_on_the_screen() {
        let area = Area { x: 0.9, y: 0.0, width: 0.1, height: 0.02 };
        let p = anchored(area, Point { x: 0.3, y: -0.5 });
        assert_eq!((p.x, p.y), (1.0, 0.0));
        let q = anchored(area, Point { x: -0.05, y: 0.04 });
        assert!((q.x - 0.9).abs() < 1e-9 && (q.y - 0.05).abs() < 1e-9);
    }
}
