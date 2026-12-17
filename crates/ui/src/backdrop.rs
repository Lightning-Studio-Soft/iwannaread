//! Blurred backdrops made from a captured picture of what lies under the
//! overlay (the game window). Used behind the subtitle bar and the translated
//! blocks when the compositor cannot blur, and wherever the original text must
//! be hidden for sure: a strong blur turns it into an unreadable smear, so two
//! texts are never seen on top of each other.
//!
//! Plain RGBA8 math, no GPU: the crop is downscaled 4x by box averaging, then
//! box-blurred three times (close to a Gaussian), and the renderer scales the
//! small result back up with linear filtering.

use std::sync::Arc;

/// An RGBA8 picture, row-major, no padding.
#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<Vec<u8>>,
}

/// A pixel rectangle inside a [`Picture`]: (x, y, width, height).
pub type PxRect = (i64, i64, i64, i64);

/// How much smaller the blurred crop is than the source.
pub const DOWNSCALE: u32 = 4;
/// Box-blur radius at the reduced scale, and how many passes.
pub const RADIUS: u32 = 2;
pub const PASSES: u32 = 3;

/// The part of `rect` inside the picture, or `None` when they do not overlap.
fn clip(pic: &Picture, rect: PxRect) -> Option<(u32, u32, u32, u32)> {
    let (x0, y0) = (rect.0.max(0), rect.1.max(0));
    let x1 = (rect.0 + rect.2).min(i64::from(pic.width));
    let y1 = (rect.1 + rect.3).min(i64::from(pic.height));
    (x1 > x0 && y1 > y0).then(|| (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Crop `rect` and shrink it by `scale` with box averaging. Returns
/// (width, height, RGBA8).
pub fn crop_scaled(pic: &Picture, rect: PxRect, scale: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (x0, y0, w, h) = clip(pic, rect)?;
    let scale = scale.max(1);
    let (ow, oh) = (w.div_ceil(scale), h.div_ceil(scale));
    let stride = pic.width as usize * 4;
    let mut out = vec![0u8; ow as usize * oh as usize * 4];
    for oy in 0..oh {
        for ox in 0..ow {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for dy in 0..scale {
                let y = oy * scale + dy;
                if y >= h {
                    break;
                }
                for dx in 0..scale {
                    let x = ox * scale + dx;
                    if x >= w {
                        break;
                    }
                    let i = (y0 + y) as usize * stride + (x0 + x) as usize * 4;
                    for (a, p) in acc.iter_mut().zip(&pic.pixels[i..i + 4]) {
                        *a += u32::from(*p);
                    }
                    n += 1;
                }
            }
            let o = (oy as usize * ow as usize + ox as usize) * 4;
            for (dst, a) in out[o..o + 4].iter_mut().zip(acc) {
                *dst = (a / n.max(1)) as u8;
            }
        }
    }
    Some((ow, oh, out))
}

/// One horizontal and one vertical box-blur pass of `radius`, clamping at
/// the edges, in place.
fn box_blur(px: &mut [u8], w: usize, h: usize, radius: usize) {
    let mut tmp = vec![0u8; px.len()];
    let window = (2 * radius + 1) as u32;
    // Horizontal: px -> tmp.
    for y in 0..h {
        for c in 0..4 {
            let at = |x: isize| px[(y * w + x.clamp(0, w as isize - 1) as usize) * 4 + c] as u32;
            let mut sum: u32 = (-(radius as isize)..=radius as isize).map(at).sum();
            for x in 0..w {
                tmp[(y * w + x) * 4 + c] = (sum / window) as u8;
                sum += at(x as isize + radius as isize + 1);
                sum -= at(x as isize - radius as isize);
            }
        }
    }
    // Vertical: tmp -> px.
    for x in 0..w {
        for c in 0..4 {
            let at = |y: isize| tmp[(y.clamp(0, h as isize - 1) as usize * w + x) * 4 + c] as u32;
            let mut sum: u32 = (-(radius as isize)..=radius as isize).map(at).sum();
            for y in 0..h {
                px[(y * w + x) * 4 + c] = (sum / window) as u8;
                sum += at(y as isize + radius as isize + 1);
                sum -= at(y as isize - radius as isize);
            }
        }
    }
}

/// The blurred backdrop for `rect`: (width, height, RGBA8) at 1/[`DOWNSCALE`]
/// size, to be drawn stretched over `rect`. `None` when `rect` misses the
/// picture.
pub fn blurred(pic: &Picture, rect: PxRect) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h, mut px) = crop_scaled(pic, rect, DOWNSCALE)?;
    for _ in 0..PASSES {
        box_blur(&mut px, w as usize, h as usize, RADIUS as usize);
    }
    Some((w, h, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&f(x, y));
            }
        }
        Picture {
            width: w,
            height: h,
            pixels: Arc::new(px),
        }
    }

    fn luma_stddev(px: &[u8]) -> f64 {
        let l: Vec<f64> = px.chunks(4).map(|p| f64::from(p[0])).collect();
        let mean = l.iter().sum::<f64>() / l.len() as f64;
        (l.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / l.len() as f64).sqrt()
    }

    #[test]
    fn flat_colour_stays_flat() {
        let pic = picture(64, 32, |_, _| [40, 80, 120, 255]);
        let (w, h, px) = blurred(&pic, (0, 0, 64, 32)).unwrap();
        assert_eq!((w, h), (16, 8));
        assert!(px.chunks(4).all(|p| p == [40, 80, 120, 255]));
    }

    #[test]
    fn text_like_detail_is_smeared() {
        // 2 px strokes every 6 px, like glyph stems: high contrast detail.
        let pic = picture(240, 60, |x, _| {
            if x % 6 < 2 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let sharp = luma_stddev(&pic.pixels);
        let (_, _, px) = blurred(&pic, (0, 0, 240, 60)).unwrap();
        let soft = luma_stddev(&px);
        assert!(soft < sharp * 0.05, "stddev {sharp:.1} -> {soft:.1}");
    }

    #[test]
    fn crops_are_clipped_to_the_picture() {
        let pic = picture(100, 50, |x, _| [x as u8, 0, 0, 255]);
        assert!(blurred(&pic, (200, 0, 10, 10)).is_none());
        let (w, h, _) = crop_scaled(&pic, (-20, -20, 60, 40), 4).unwrap();
        assert_eq!((w, h), (10, 5)); // 40x20 inside, shrunk 4x
        let (_, _, px) = crop_scaled(&pic, (8, 0, 4, 4), 4).unwrap();
        assert_eq!(px[0], 9); // mean of x = 8..=11, rounded down
    }
}
