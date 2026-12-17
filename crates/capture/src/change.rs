//! "Did the picture change?" for sources that report no damage and whose
//! consecutive frames are never bit-identical (capture cards: MJPEG
//! re-encodes every frame, and some cards dither).
//!
//! A frame's [`Signature`] is the mean luma of every `cell`×`cell` block,
//! sampled every `step` pixels. Averaging dozens of samples flattens
//! per-pixel noise (±a few levels) to well under one level, while one new
//! glyph stroke through a cell moves its mean by tens of levels. Two frames
//! differ when any cell mean moved by more than `threshold`.
//!
//! The signature is built straight from the luma bytes of YUYV, UYVY or
//! NV12, before any colour conversion, so unchanged frames cost only the
//! sampling.

/// Change detection settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangeConfig {
    /// Cell size in pixels (square).
    pub cell: u32,
    /// Sample every `step`-th pixel of every `step`-th row inside a cell.
    pub step: u32,
    /// A cell changed when its mean luma moved by **more** than this many
    /// levels (0–255). 0 counts any change at all.
    pub threshold: u8,
    /// The frame changed when at least this many cells changed.
    pub min_cells: u32,
}

impl Default for ChangeConfig {
    /// 16 px cells sampled every 2nd pixel (64 samples a cell), changed when
    /// a cell mean moves by more than 12 levels. Measured through
    /// v4l2loopback with `iwr-hdmi-sim` (`docs/phase2/capture-card.md`):
    /// MJPEG at quality 85±6 with ±2 dither moved cell means by at most 3
    /// levels between frames of a still picture, a harsh encoder (quality
    /// 60±15, ±4 dither) by at most 6; every dialogue or lyric change moved
    /// some cell by 74 or more.
    fn default() -> Self {
        Self {
            cell: 16,
            step: 2,
            threshold: 12,
            min_cells: 1,
        }
    }
}

/// Cell means of one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub width: u32,
    pub height: u32,
    pub cells_x: u32,
    pub cells_y: u32,
    pub means: Vec<u8>,
}

/// How two signatures differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct SignatureDiff {
    /// Largest cell-mean change, in levels.
    pub max_delta: u8,
    /// Cells whose mean moved by more than the threshold.
    pub changed_cells: u32,
    /// Bounding box of those cells in frame pixels: (x, y, w, h).
    pub bbox: Option<(u32, u32, u32, u32)>,
}

impl Signature {
    /// From a luma plane where pixel `x` of row `y` is at
    /// `y * stride + x * pitch + offset` (YUYV: pitch 2, offset 0; UYVY:
    /// pitch 2, offset 1; NV12's Y plane: pitch 1, offset 0).
    pub fn from_luma(
        data: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        pitch: u32,
        offset: u32,
        config: &ChangeConfig,
    ) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        let (stride, pitch, offset) = (stride as usize, pitch as usize, offset as usize);
        if w == 0 || h == 0 || data.len() < stride * (h - 1) + (w - 1) * pitch + offset + 1 {
            return None;
        }
        Some(Self::build(width, height, config, |x, y| {
            data[y * stride + x * pitch + offset]
        }))
    }

    /// From 4-byte pixels (BGRA or RGBA: the luma weights are symmetric
    /// enough in R and B for change detection), using BT.709 luma weights.
    pub fn from_bgra(
        data: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        config: &ChangeConfig,
    ) -> Option<Self> {
        let (w, h, stride) = (width as usize, height as usize, stride as usize);
        if w == 0 || h == 0 || data.len() < stride * (h - 1) + w * 4 {
            return None;
        }
        Some(Self::build(width, height, config, |x, y| {
            let p = &data[y * stride + x * 4..];
            ((u32::from(p[0]) * 18 + u32::from(p[1]) * 183 + u32::from(p[2]) * 55) >> 8) as u8
        }))
    }

    fn build(
        width: u32,
        height: u32,
        config: &ChangeConfig,
        at: impl Fn(usize, usize) -> u8,
    ) -> Self {
        let cell = config.cell.max(1);
        let step = config.step.clamp(1, cell) as usize;
        let cells_x = width.div_ceil(cell);
        let cells_y = height.div_ceil(cell);
        let mut means = Vec::with_capacity((cells_x * cells_y) as usize);
        let (w, h, c) = (width as usize, height as usize, cell as usize);
        for cy in 0..cells_y as usize {
            let (y0, y1) = (cy * c, ((cy + 1) * c).min(h));
            for cx in 0..cells_x as usize {
                let (x0, x1) = (cx * c, ((cx + 1) * c).min(w));
                let (mut sum, mut n) = (0u32, 0u32);
                for y in (y0..y1).step_by(step) {
                    for x in (x0..x1).step_by(step) {
                        sum += u32::from(at(x, y));
                        n += 1;
                    }
                }
                means.push(((sum + n / 2) / n.max(1)) as u8);
            }
        }
        Self {
            width,
            height,
            cells_x,
            cells_y,
            means,
        }
    }

    /// How `self` differs from `other` (`None` when the sizes differ: treat
    /// as changed).
    pub fn diff(&self, other: &Self, config: &ChangeConfig) -> Option<SignatureDiff> {
        if (self.width, self.height, self.cells_x, self.cells_y)
            != (other.width, other.height, other.cells_x, other.cells_y)
        {
            return None;
        }
        let mut d = SignatureDiff::default();
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, (a, b)) in self.means.iter().zip(&other.means).enumerate() {
            let delta = a.abs_diff(*b);
            d.max_delta = d.max_delta.max(delta);
            if delta > config.threshold {
                d.changed_cells += 1;
                let (cx, cy) = (i as u32 % self.cells_x, i as u32 / self.cells_x);
                x0 = x0.min(cx);
                y0 = y0.min(cy);
                x1 = x1.max(cx);
                y1 = y1.max(cy);
            }
        }
        if d.changed_cells > 0 {
            let c = config.cell.max(1);
            let (x, y) = (x0 * c, y0 * c);
            let w = ((x1 + 1) * c).min(self.width) - x;
            let h = ((y1 + 1) * c).min(self.height) - y;
            d.bbox = Some((x, y, w, h));
        }
        Some(d)
    }

    /// True when `self` differs from `other` per `config`.
    pub fn changed_from(&self, other: &Self, config: &ChangeConfig) -> bool {
        self.diff(other, config)
            .is_none_or(|d| d.changed_cells >= config.min_cells.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey 64×48 YUYV frame with deterministic ±`noise` on every luma
    /// byte, and an optional white 6×12 "glyph" at (20, 20).
    fn yuyv(noise: u8, glyph: bool, seed: u32) -> Vec<u8> {
        let (w, h) = (64usize, 48usize);
        let mut v = vec![0u8; w * h * 2];
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        for y in 0..h {
            for x in 0..w {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                let n = if noise == 0 {
                    0
                } else {
                    (s % (2 * u32::from(noise) + 1)) as i32 - i32::from(noise)
                };
                let base = if glyph && (20..26).contains(&x) && (20..32).contains(&y) {
                    235
                } else {
                    60
                };
                v[(y * w + x) * 2] = (base + n).clamp(0, 255) as u8;
                v[(y * w + x) * 2 + 1] = 128;
            }
        }
        v
    }

    #[test]
    fn noise_is_not_a_change_but_a_glyph_is() {
        let c = ChangeConfig::default();
        let sig = |noise, glyph, seed| {
            Signature::from_luma(&yuyv(noise, glyph, seed), 64, 48, 128, 2, 0, &c).unwrap()
        };
        let a = sig(3, false, 1);
        let b = sig(3, false, 2);
        let d = b.diff(&a, &c).unwrap();
        assert!(d.max_delta <= 2, "{d:?}");
        assert!(!b.changed_from(&a, &c));
        let g = sig(3, true, 3);
        let d = g.diff(&a, &c).unwrap();
        assert!(g.changed_from(&a, &c), "{d:?}");
        // The glyph spans cells (1,1) and (1,1)-(1,1): x 20..26, y 20..32 → cell x 1, y 1.
        assert_eq!(d.bbox, Some((16, 16, 16, 16)), "{d:?}");
        assert!(d.max_delta > 20, "{d:?}");
    }

    #[test]
    fn zero_threshold_counts_any_change() {
        let c = ChangeConfig {
            threshold: 0,
            ..ChangeConfig::default()
        };
        let a = Signature::from_luma(&yuyv(0, false, 1), 64, 48, 128, 2, 0, &c).unwrap();
        let mut f = yuyv(0, false, 1);
        // Move one sampled pixel by 64 levels: the cell mean moves by 1.
        f[0] = 124;
        let b = Signature::from_luma(&f, 64, 48, 128, 2, 0, &c).unwrap();
        assert!(b.changed_from(&a, &c));
        assert!(!a.changed_from(&a, &c));
    }

    #[test]
    fn sizes_and_short_buffers() {
        let c = ChangeConfig::default();
        let a = Signature::from_luma(&yuyv(0, false, 1), 64, 48, 128, 2, 0, &c).unwrap();
        assert_eq!((a.cells_x, a.cells_y), (4, 3));
        let b = Signature::from_luma(&yuyv(0, false, 1), 62, 48, 128, 2, 0, &c).unwrap();
        assert_eq!(b.diff(&a, &c), None);
        assert!(b.changed_from(&a, &c));
        assert!(Signature::from_luma(&[0; 10], 64, 48, 128, 2, 0, &c).is_none());
        assert!(Signature::from_bgra(&[0; 10], 4, 4, 16, &c).is_none());
        let px = Signature::from_bgra(&[255; 64], 4, 4, 16, &c).unwrap();
        assert_eq!(px.means, vec![255]);
    }
}
