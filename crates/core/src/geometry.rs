//! Geometry in logical (scale-independent) units unless a name says otherwise.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// An axis-aligned rectangle. `x`/`y` is the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    /// Move the rectangle (keeping its size) so it lies inside `bounds`. If it
    /// is larger than `bounds` it is pinned to the top-left corner.
    pub fn clamp_within(&self, bounds: &Rect) -> Self {
        let max_x = (bounds.right() - self.width).max(bounds.x);
        let max_y = (bounds.bottom() - self.height).max(bounds.y);
        Self::new(
            clamp_f32(self.x, bounds.x, max_x),
            clamp_f32(self.y, bounds.y, max_y),
            self.width,
            self.height,
        )
    }

    /// Scale to physical pixels and round outwards, so the result always covers
    /// the logical rectangle.
    pub fn to_physical(&self, scale: f32) -> (i32, i32, i32, i32) {
        let x0 = (self.x * scale).floor() as i32;
        let y0 = (self.y * scale).floor() as i32;
        let x1 = (self.right() * scale).ceil() as i32;
        let y1 = (self.bottom() * scale).ceil() as i32;
        (x0, y0, x1 - x0, y1 - y0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_rect_inside_bounds() {
        let screen = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let off_right = Rect::new(1200.0, 700.0, 300.0, 200.0);
        assert_eq!(
            off_right.clamp_within(&screen),
            Rect::new(980.0, 600.0, 300.0, 200.0)
        );
        let off_left = Rect::new(-50.0, -10.0, 300.0, 200.0);
        assert_eq!(
            off_left.clamp_within(&screen),
            Rect::new(0.0, 0.0, 300.0, 200.0)
        );
    }

    #[test]
    fn clamp_pins_oversized_rect_to_origin() {
        let small = Rect::new(10.0, 10.0, 100.0, 100.0);
        let big = Rect::new(50.0, 50.0, 400.0, 400.0);
        assert_eq!(
            big.clamp_within(&small),
            Rect::new(10.0, 10.0, 400.0, 400.0)
        );
    }

    #[test]
    fn physical_rect_covers_logical_rect_at_fractional_scale() {
        let r = Rect::new(10.3, 20.6, 100.2, 50.1);
        let (x, y, w, h) = r.to_physical(1.5);
        assert!(x as f32 <= r.x * 1.5 && y as f32 <= r.y * 1.5);
        assert!((x + w) as f32 >= r.right() * 1.5);
        assert!((y + h) as f32 >= r.bottom() * 1.5);
    }

    #[test]
    fn contains_is_half_open() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.contains(Point::new(0.0, 0.0)));
        assert!(!r.contains(Point::new(10.0, 5.0)));
    }
}

/// `v` limited to `lo..=hi`, without ever panicking. `f32::clamp` panics when
/// a bound is NaN or `lo > hi`; geometry from compositors and the control
/// socket must never bring the overlay down, so NaN or inverted bounds give
/// some value instead (`hi` wins). Found by the `placement` fuzz target.
pub fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi)
}

#[cfg(test)]
mod clamp_tests {
    use super::*;

    #[test]
    fn clamp_never_panics() {
        assert_eq!(clamp_f32(5.0, 0.0, 10.0), 5.0);
        assert_eq!(clamp_f32(-1.0, 0.0, 10.0), 0.0);
        assert_eq!(clamp_f32(11.0, 0.0, 10.0), 10.0);
        assert_eq!(clamp_f32(5.0, 10.0, 0.0), 0.0); // inverted: hi wins
        assert_eq!(clamp_f32(5.0, f32::NAN, 10.0), 5.0);
        assert!(!clamp_f32(5.0, 0.0, f32::NAN).is_nan());
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let nan = Rect::new(f32::NAN, 0.0, 100.0, 100.0);
        let _ = r.clamp_within(&nan);
    }
}
