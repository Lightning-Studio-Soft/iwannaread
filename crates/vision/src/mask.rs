//! Pixel masking: paint the overlay out of a captured frame.
//!
//! Needed only where the capture can see the overlay: X11 root capture,
//! Hyprland or niri monitor streams, GNOME region mode (design report, "When
//! exclusion fails, mask with the last clean pixels"). Window capture of the
//! game never contains the overlay and needs none of this.
//!
//! The pipeline does not call it yet: only tests do (`tests/invariants.rs`).
//!
//! [`OverlayMask`] keeps a *clean plate*: the last pixels seen at every
//! position while the overlay was not covering it. Each frame, pixels under
//! the overlay rectangles are replaced from the plate, and pixels outside
//! them refresh the plate. Positions that were covered from the very first
//! frame have no clean pixels yet; they are filled with the mean colour of
//! the ring just outside the rectangle, a flat patch the detector does not
//! read as text, and reported in [`MaskReport::unknown_pixels`].
//!
//! Text that changes *under* the overlay stays hidden until the overlay
//! moves; the design report's remedies (damage in the rectangle, a changing
//! ring, a one-frame hide on "re-read") belong to the pipeline.

use iwr_core::Rect;

use crate::pixels::{ImageError, ImageViewMut, OwnedImage, PixelFormat, PixelRect};

/// What [`OverlayMask::apply`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MaskReport {
    /// Overlay rectangles that intersected the frame.
    pub rects: usize,
    /// Pixels replaced from the clean plate.
    pub restored_pixels: u64,
    /// Pixels never seen uncovered, filled with the ring colour instead.
    pub unknown_pixels: u64,
}

/// The clean plate and the regions it does not know yet.
#[derive(Debug, Clone, Default)]
pub struct OverlayMask {
    plate: Option<OwnedImage>,
    /// Parts of the plate never seen uncovered, in frame pixels.
    unknown: Vec<PixelRect>,
}

/// More unknown pieces than this collapse into their bounding box.
const MAX_UNKNOWN: usize = 64;

impl OverlayMask {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget the plate (after a resize, a new capture target, ...).
    pub fn reset(&mut self) {
        self.plate = None;
        self.unknown.clear();
    }

    /// Does the plate cover pixels of a `width`×`height` frame in `format`?
    pub fn has_plate_for(&self, width: u32, height: u32, format: PixelFormat) -> bool {
        self.plate
            .as_ref()
            .is_some_and(|p| p.width == width && p.height == height && p.format == format)
    }

    /// Mask `frame` in place: every pixel under `overlay` (rectangles in
    /// frame pixels; convert from logical coordinates with the output scale
    /// first) gets the last clean pixel seen there. Then the frame's
    /// uncovered pixels become the new plate.
    pub fn apply(
        &mut self,
        frame: &mut ImageViewMut<'_>,
        overlay: &[Rect],
    ) -> Result<MaskReport, ImageError> {
        frame.validate()?;
        let (w, h, format) = (frame.width, frame.height, frame.format);
        if !self.has_plate_for(w, h, format) {
            self.reset();
        }
        let rects: Vec<PixelRect> = overlay
            .iter()
            .filter_map(|r| PixelRect::from_rect(r, w, h))
            .collect();
        let mut report = MaskReport {
            rects: rects.len(),
            ..MaskReport::default()
        };
        let bpp = format.bytes_per_pixel();
        let stride = frame.stride as usize;

        // Pixels with no clean history: covered now and never seen uncovered.
        let unknown_now: Vec<PixelRect> = match &self.plate {
            None => rects.clone(),
            Some(_) => self
                .unknown
                .iter()
                .flat_map(|u| rects.iter().filter_map(move |r| u.intersect(r)))
                .collect(),
        };
        // Ring colours are sampled before anything is painted.
        let fills: Vec<Vec<u8>> = unknown_now
            .iter()
            .map(|u| ring_mean(frame, u, &rects))
            .collect();

        if let Some(plate) = &self.plate {
            let pstride = plate.stride() as usize;
            for r in &rects {
                let (x0, x1) = (r.x as usize * bpp, r.right() as usize * bpp);
                for y in r.y as usize..r.bottom() as usize {
                    frame.data[y * stride + x0..y * stride + x1]
                        .copy_from_slice(&plate.data[y * pstride + x0..y * pstride + x1]);
                }
            }
            report.restored_pixels = count_union(&rects);
        }
        for (u, fill) in unknown_now.iter().zip(&fills) {
            for y in u.y as usize..u.bottom() as usize {
                let row = &mut frame.data[y * stride..];
                for x in u.x as usize..u.right() as usize {
                    row[x * bpp..(x + 1) * bpp].copy_from_slice(fill);
                }
            }
        }
        // Unknown pieces may overlap; count each pixel once.
        let unknown_pixels = count_union(&unknown_now);
        report.unknown_pixels = unknown_pixels;
        report.restored_pixels = report.restored_pixels.saturating_sub(unknown_pixels);

        // The masked frame is clean everywhere except the unknown pieces,
        // which stay unknown. Reuse the plate's buffer: this runs per frame.
        match &mut self.plate {
            Some(plate) => {
                let row = w as usize * bpp;
                for y in 0..h as usize {
                    plate.data[y * row..(y + 1) * row]
                        .copy_from_slice(&frame.data[y * stride..y * stride + row]);
                }
            }
            None => self.plate = Some(OwnedImage::from_view(frame.as_view())?),
        }
        self.unknown = unknown_now;
        if self.unknown.len() > MAX_UNKNOWN {
            self.unknown = vec![bounding_box(&self.unknown)];
        }
        Ok(report)
    }
}

/// Mean colour of the 2 px ring just outside `r`, skipping pixels under any
/// overlay rectangle. Mid grey when the whole ring is covered or off-frame.
fn ring_mean(frame: &ImageViewMut<'_>, r: &PixelRect, overlay: &[PixelRect]) -> Vec<u8> {
    let bpp = frame.format.bytes_per_pixel();
    let (fw, fh) = (frame.width as i64, frame.height as i64);
    let mut sums = vec![0u64; bpp];
    let mut n = 0u64;
    let covered = |x: u32, y: u32| {
        overlay
            .iter()
            .any(|o| x >= o.x && x < o.right() && y >= o.y && y < o.bottom())
    };
    let (x0, y0, x1, y1) = (
        r.x as i64 - 2,
        r.y as i64 - 2,
        r.right() as i64 + 2,
        r.bottom() as i64 + 2,
    );
    for y in y0.max(0)..y1.min(fh) {
        for x in x0.max(0)..x1.min(fw) {
            let inside =
                x >= r.x as i64 && x < r.right() as i64 && y >= r.y as i64 && y < r.bottom() as i64;
            if inside || covered(x as u32, y as u32) {
                continue;
            }
            let i = y as usize * frame.stride as usize + x as usize * bpp;
            for (s, v) in sums.iter_mut().zip(&frame.data[i..i + bpp]) {
                *s += *v as u64;
            }
            n += 1;
        }
    }
    if n == 0 {
        let mut grey = vec![128u8; bpp];
        if bpp == 4 {
            grey[3] = 255;
        }
        return grey;
    }
    sums.iter().map(|s| (s / n) as u8).collect()
}

fn bounding_box(rects: &[PixelRect]) -> PixelRect {
    let x0 = rects.iter().map(|r| r.x).min().unwrap_or(0);
    let y0 = rects.iter().map(|r| r.y).min().unwrap_or(0);
    let x1 = rects.iter().map(PixelRect::right).max().unwrap_or(0);
    let y1 = rects.iter().map(PixelRect::bottom).max().unwrap_or(0);
    PixelRect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Pixels covered by the union of `rects` (sweep over rows; rect counts are
/// tiny).
fn count_union(rects: &[PixelRect]) -> u64 {
    if rects.is_empty() {
        return 0;
    }
    let bb = bounding_box(rects);
    let mut total = 0u64;
    for y in bb.y..bb.bottom() {
        let mut spans: Vec<(u32, u32)> = rects
            .iter()
            .filter(|r| y >= r.y && y < r.bottom())
            .map(|r| (r.x, r.right()))
            .collect();
        spans.sort_unstable();
        let mut end = 0u32;
        for (a, b) in spans {
            let a = a.max(end);
            if b > a {
                total += (b - a) as u64;
                end = b;
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40x20 gray frame: background value `bg`, a "game text" bar at y 8..12.
    fn game(bg: u8) -> OwnedImage {
        let mut img = OwnedImage::filled(40, 20, PixelFormat::Gray8, &[bg]);
        for y in 8..12 {
            for x in 5..35 {
                img.data[y * 40 + x] = 200;
            }
        }
        img
    }

    fn paint(img: &mut OwnedImage, r: &Rect, v: u8) {
        let p = PixelRect::from_rect(r, img.width, img.height).unwrap();
        for y in p.y..p.bottom() {
            for x in p.x..p.right() {
                img.data[(y * img.width + x) as usize] = v;
            }
        }
    }

    #[test]
    fn overlay_is_replaced_by_the_last_clean_pixels() {
        let mut mask = OverlayMask::new();
        let overlay = Rect::new(10.0, 6.0, 12.0, 8.0);
        // Frame 1: no overlay yet; it becomes the plate.
        let mut f1 = game(30);
        let r1 = mask.apply(&mut f1.view_mut(), &[]).unwrap();
        assert_eq!(r1, MaskReport::default());
        // Frame 2: the overlay (value 255) covers part of the text.
        let mut f2 = game(30);
        paint(&mut f2, &overlay, 255);
        let r2 = mask.apply(&mut f2.view_mut(), &[overlay]).unwrap();
        assert_eq!(f2, game(30), "masked frame equals the clean frame");
        assert_eq!(r2.restored_pixels, 12 * 8);
        assert_eq!(r2.unknown_pixels, 0);
        // Frame 3: background outside the overlay changed; plate keeps up.
        let mut f3 = game(40);
        paint(&mut f3, &overlay, 255);
        mask.apply(&mut f3.view_mut(), &[overlay]).unwrap();
        // Under the overlay: last clean pixels (from frame 2's plate, bg 30).
        assert_eq!(f3.data[7 * 40 + 11], 30);
        assert_eq!(f3.data[9 * 40 + 11], 200);
        // Outside: this frame's pixels.
        assert_eq!(f3.data[0], 40);
    }

    #[test]
    fn never_seen_pixels_get_the_ring_colour() {
        let mut mask = OverlayMask::new();
        let overlay = Rect::new(10.0, 2.0, 6.0, 4.0);
        let mut f = game(30);
        paint(&mut f, &overlay, 255);
        let r = mask.apply(&mut f.view_mut(), &[overlay]).unwrap();
        assert_eq!(r.unknown_pixels, 24);
        assert_eq!(r.restored_pixels, 0);
        // Ring around y 2..6, x 10..16 is plain background.
        assert_eq!(f.data[3 * 40 + 12], 30);
        // Move the overlay away: the uncovered pixels are no longer unknown.
        let mut g = game(30);
        let elsewhere = Rect::new(30.0, 14.0, 4.0, 4.0);
        let r2 = mask.apply(&mut g.view_mut(), &[elsewhere]).unwrap();
        assert_eq!(r2.unknown_pixels, 0);
        assert_eq!(r2.restored_pixels, 16);
    }

    #[test]
    fn size_change_resets_the_plate() {
        let mut mask = OverlayMask::new();
        let mut f = game(30);
        mask.apply(&mut f.view_mut(), &[]).unwrap();
        assert!(mask.has_plate_for(40, 20, PixelFormat::Gray8));
        let mut big = OwnedImage::filled(50, 20, PixelFormat::Gray8, &[30]);
        let r = mask
            .apply(&mut big.view_mut(), &[Rect::new(0.0, 0.0, 5.0, 5.0)])
            .unwrap();
        assert_eq!(r.unknown_pixels, 25);
        assert!(mask.has_plate_for(50, 20, PixelFormat::Gray8));
    }

    #[test]
    fn rgba_fill_and_union_counting() {
        let mut img = OwnedImage::filled(10, 10, PixelFormat::Rgba8, &[10, 20, 30, 255]);
        let mut mask = OverlayMask::new();
        let rects = [Rect::new(2.0, 2.0, 4.0, 4.0), Rect::new(4.0, 4.0, 4.0, 4.0)];
        let r = mask.apply(&mut img.view_mut(), &rects).unwrap();
        assert_eq!(r.unknown_pixels, 16 + 16 - 4);
        assert_eq!(
            &img.data[(3 * 10 + 3) * 4..(3 * 10 + 3) * 4 + 4],
            &[10, 20, 30, 255]
        );
        assert_eq!(count_union(&[]), 0);
    }
}
