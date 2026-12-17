//! Stage 2 of the change gate: compare a tiny grayscale thumbnail of the region
//! of interest with an earlier one. Games redraw every frame, so OS damage
//! alone cannot say whether the *text* changed.
//!
//! This is the CPU implementation. The design report moves the downscale to
//! the GPU later; this one stays as the reference for tests. A 1600×260
//! dialogue box costs one pass over its pixels.

use crate::ImageView;

/// Thumbnails are this many pixels wide; height keeps the aspect ratio.
pub const THUMB_WIDTH: u32 = 64;

/// A grayscale thumbnail, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Box-filter `image` down to `THUMB_WIDTH` pixels wide, in grayscale.
/// Returns `None` for an empty or malformed image.
pub fn thumbnail(image: ImageView<'_>) -> Option<Thumbnail> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let tw = THUMB_WIDTH.min(image.width);
    let th = ((image.height as u64 * tw as u64) / image.width as u64).max(1) as u32;
    downscale(image, tw, th)
}

/// Box-filter `image` to exactly `tw`×`th` grayscale pixels (each output pixel
/// averages the source pixels it covers). `None` for an empty or malformed
/// image or target.
pub fn downscale(image: ImageView<'_>, tw: u32, th: u32) -> Option<Thumbnail> {
    image.validate().ok()?;
    if tw == 0 || th == 0 {
        return None;
    }
    let tw = tw.min(image.width);
    let th = th.min(image.height);
    let bpp = image.format.bytes_per_pixel();
    // Column sums per output row, accumulated over the rows it covers.
    let mut sums = vec![0u64; tw as usize];
    let mut pixels = Vec::with_capacity((tw * th) as usize);
    let x_edges: Vec<(usize, usize)> = (0..tw)
        .map(|tx| {
            let x0 = (tx as u64 * image.width as u64 / tw as u64) as usize;
            let x1 = (((tx as u64 + 1) * image.width as u64 / tw as u64) as usize).max(x0 + 1);
            (x0, x1)
        })
        .collect();
    for ty in 0..th {
        let y0 = (ty as u64 * image.height as u64 / th as u64) as u32;
        let y1 = (((ty as u64 + 1) * image.height as u64 / th as u64) as u32).max(y0 + 1);
        sums.iter_mut().for_each(|s| *s = 0);
        for y in y0..y1 {
            let row = image.row(y);
            for (s, &(x0, x1)) in sums.iter_mut().zip(&x_edges) {
                for px in row[x0 * bpp..x1 * bpp].chunks_exact(bpp) {
                    *s += image.format.luma(px) as u64;
                }
            }
        }
        let rows = (y1 - y0) as u64;
        for (s, &(x0, x1)) in sums.iter().zip(&x_edges) {
            let n = rows * (x1 - x0) as u64;
            pixels.push((s / n.max(1)) as u8);
        }
    }
    Some(Thumbnail {
        width: tw,
        height: th,
        pixels,
    })
}

/// Mean absolute difference between two thumbnails, 0–255. Thumbnails of
/// different shape are maximally different.
pub fn mean_abs_diff(a: &Thumbnail, b: &Thumbnail) -> f32 {
    if a.width != b.width || a.height != b.height {
        return 255.0;
    }
    let total: u64 = a
        .pixels
        .iter()
        .zip(&b.pixels)
        .map(|(x, y)| x.abs_diff(*y) as u64)
        .sum();
    total as f32 / a.pixels.len().max(1) as f32
}

/// Largest per-pixel difference, 0–255 (255 for different shapes).
pub fn max_abs_diff(a: &Thumbnail, b: &Thumbnail) -> u8 {
    if a.width != b.width || a.height != b.height {
        return 255;
    }
    a.pixels
        .iter()
        .zip(&b.pixels)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

/// Which thumbnail pixels differ by more than `threshold`. Thumbnails of
/// different shape differ everywhere (the result has `a`'s size).
pub fn changed_mask(a: &Thumbnail, b: &Thumbnail, threshold: u8) -> Vec<bool> {
    if a.width != b.width || a.height != b.height {
        return vec![true; a.pixels.len()];
    }
    a.pixels
        .iter()
        .zip(&b.pixels)
        .map(|(x, y)| x.abs_diff(*y) > threshold)
        .collect()
}

/// Number of thumbnail pixels that differ by more than `threshold`.
///
/// This, not the mean, is what the gate thresholds on: one new character in a
/// 1600 px wide dialogue box moves a single thumbnail pixel by 50+ levels but
/// the mean of 600 pixels by less than 0.1.
pub fn changed_pixels(a: &Thumbnail, b: &Thumbnail, threshold: u8) -> usize {
    changed_mask(a, b, threshold).iter().filter(|c| **c).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;

    fn gray(width: u32, height: u32, f: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect()
    }

    fn view(data: &[u8], width: u32, height: u32) -> ImageView<'_> {
        ImageView::packed(width, height, PixelFormat::Gray8, data).unwrap()
    }

    #[test]
    fn identical_frames_have_zero_difference() {
        let img = gray(640, 160, |x, y| ((x * 7 + y * 3) % 251) as u8);
        let a = thumbnail(view(&img, 640, 160)).unwrap();
        let b = thumbnail(view(&img, 640, 160)).unwrap();
        assert_eq!(a.width, 64);
        assert_eq!(a.height, 16);
        assert_eq!(mean_abs_diff(&a, &b), 0.0);
        assert_eq!(changed_pixels(&a, &b, 0), 0);
    }

    #[test]
    fn new_text_block_is_detected() {
        let blank = gray(640, 160, |_, _| 30);
        // A bright "line of text" across the middle.
        let text = gray(640, 160, |x, y| {
            if (60..100).contains(&y) && x < 500 {
                230
            } else {
                30
            }
        });
        let a = thumbnail(view(&blank, 640, 160)).unwrap();
        let b = thumbnail(view(&text, 640, 160)).unwrap();
        assert!(mean_abs_diff(&a, &b) > 20.0);
    }

    #[test]
    fn one_small_glyph_moves_a_pixel_but_not_the_mean() {
        let blank = gray(1600, 260, |_, _| 30);
        // A 24x24 "glyph" (half ink) somewhere in the box.
        let glyph = gray(1600, 260, |x, y| {
            if (100..124).contains(&y) && (812..836).contains(&x) && (x + y) % 2 == 0 {
                240
            } else {
                30
            }
        });
        let a = thumbnail(view(&blank, 1600, 260)).unwrap();
        let b = thumbnail(view(&glyph, 1600, 260)).unwrap();
        assert!(mean_abs_diff(&a, &b) < 1.0);
        assert!(changed_pixels(&a, &b, 16) >= 1);
        assert!(max_abs_diff(&a, &b) > 16);
    }

    #[test]
    fn rgba_and_bgra_thumbnails_agree() {
        let rgba: Vec<u8> = (0..32 * 8)
            .flat_map(|i| [(i % 200) as u8, 40, 90, 255])
            .collect();
        let bgra: Vec<u8> = rgba
            .chunks(4)
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        let a = thumbnail(ImageView::packed(32, 8, PixelFormat::Rgba8, &rgba).unwrap()).unwrap();
        let b = thumbnail(ImageView::packed(32, 8, PixelFormat::Bgra8, &bgra).unwrap()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn empty_or_malformed_image_has_no_thumbnail() {
        let empty = ImageView {
            width: 0,
            height: 0,
            stride: 0,
            format: PixelFormat::Gray8,
            data: &[],
        };
        assert!(thumbnail(empty).is_none());
        let short = ImageView {
            width: 10,
            height: 10,
            stride: 10,
            format: PixelFormat::Gray8,
            data: &[0u8; 50],
        };
        assert!(thumbnail(short).is_none());
    }

    #[test]
    fn different_shapes_are_maximally_different() {
        let a = Thumbnail {
            width: 2,
            height: 1,
            pixels: vec![0, 0],
        };
        let b = Thumbnail {
            width: 1,
            height: 2,
            pixels: vec![0, 0],
        };
        assert_eq!(mean_abs_diff(&a, &b), 255.0);
        assert_eq!(changed_pixels(&a, &b, 200), 2);
    }
}
