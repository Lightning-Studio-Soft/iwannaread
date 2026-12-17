//! Normalised cross-correlation on a grayscale pyramid, from the S5 `locate`
//! spike (`spikes/geometry/src/bin/locate.rs`): an exhaustive search at 1/8
//! scale, refined at 1/2 scale within ±4 px and at full scale within ±2 px.
//! Pixel-exact on COSMIC, KWin, sway, niri and Hyprland in S5, 17–73 ms per
//! search in release builds for a 1280x800 output.

use crate::Frame;

/// Where the template was found, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Match {
    pub x: u32,
    pub y: u32,
    /// NCC at full resolution, -1..1 (1 = identical up to brightness/contrast).
    pub score: f32,
    /// NCC of the coarse search.
    pub coarse_score: f32,
}

struct Gray {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Gray {
    fn from_frame(f: &Frame) -> Gray {
        let (w, h) = (f.width as usize, f.height as usize);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..f.height {
            let row = &f.data[(y * f.stride) as usize..][..w * 4];
            for p in row.as_chunks::<4>().0 {
                let [r, g, b] = f.format.rgb([p[0], p[1], p[2], p[3]]);
                px.push(0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b));
            }
        }
        Gray { w, h, px }
    }

    /// Box-filter downscale by an integer factor.
    fn down(&self, f: usize) -> Gray {
        if f <= 1 {
            return Gray {
                w: self.w,
                h: self.h,
                px: self.px.clone(),
            };
        }
        let (w, h) = (self.w / f, self.h / f);
        let mut px = vec![0f32; w * h];
        let inv = 1.0 / (f * f) as f32;
        for y in 0..h {
            for x in 0..w {
                let mut s = 0.0;
                for dy in 0..f {
                    let row = &self.px[(y * f + dy) * self.w + x * f..][..f];
                    s += row.iter().sum::<f32>();
                }
                px[y * w + x] = s * inv;
            }
        }
        Gray { w, h, px }
    }
}

fn zero_mean(t: &Gray) -> (Vec<f32>, f32) {
    let mean = t.px.iter().map(|&v| f64::from(v)).sum::<f64>() / t.px.len().max(1) as f64;
    let tz: Vec<f32> = t.px.iter().map(|&v| (f64::from(v) - mean) as f32).collect();
    let norm = tz.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>().sqrt();
    (tz, norm as f32)
}

/// NCC of the template placed at (u, v).
fn ncc_at(s: &Gray, t: &Gray, tz: &[f32], tnorm: f32, u: usize, v: usize) -> f32 {
    let (mut sum, mut sum2, mut dot) = (0f64, 0f64, 0f64);
    for y in 0..t.h {
        let srow = &s.px[(v + y) * s.w + u..][..t.w];
        let trow = &tz[y * t.w..][..t.w];
        let (mut a, mut b, mut c) = (0f64, 0f64, 0f64);
        for (&sv, &tv) in srow.iter().zip(trow) {
            let (sv, tv) = (f64::from(sv), f64::from(tv));
            a += sv;
            b += sv * sv;
            c += sv * tv;
        }
        sum += a;
        sum2 += b;
        dot += c;
    }
    let n = (t.w * t.h) as f64;
    let var = sum2 - sum * sum / n;
    if var <= 1e-6 || tnorm <= 1e-6 {
        return -1.0;
    }
    (dot / (var.sqrt() * f64::from(tnorm))) as f32
}

/// Best position for `t` in `s` with u in [u0, u1], v in [v0, v1].
fn search(s: &Gray, t: &Gray, u0: i64, u1: i64, v0: i64, v1: i64) -> (usize, usize, f32) {
    let (tz, tn) = zero_mean(t);
    let umax = (s.w - t.w) as i64;
    let vmax = (s.h - t.h) as i64;
    let mut best = (0, 0, -2.0f32);
    for v in v0.max(0)..=v1.min(vmax) {
        for u in u0.max(0)..=u1.min(umax) {
            let c = ncc_at(s, t, &tz, tn, u as usize, v as usize);
            if c > best.2 {
                best = (u as usize, v as usize, c);
            }
        }
    }
    best
}

/// Find `window` inside `screen`. `None` when the window frame is larger
/// than the screen frame or too small to search.
pub fn locate(screen: &Frame, window: &Frame) -> Option<Match> {
    const COARSE: usize = 8;
    if window.width > screen.width
        || window.height > screen.height
        || (window.width as usize) < COARSE * 2
        || (window.height as usize) < COARSE * 2
    {
        return None;
    }
    let (screen, window) = (Gray::from_frame(screen), Gray::from_frame(window));
    let (s8, t8) = (screen.down(COARSE), window.down(COARSE));
    let (u, v, c8) = search(&s8, &t8, 0, i64::MAX, 0, i64::MAX);
    let mid = (COARSE / 4).max(1);
    let (s2, t2) = (screen.down(mid), window.down(mid));
    let r = (COARSE / mid) as i64;
    let (u2, v2, _) = search(
        &s2,
        &t2,
        u as i64 * r - r,
        u as i64 * r + r,
        v as i64 * r - r,
        v as i64 * r + r,
    );
    let r = mid as i64;
    let (u1, v1, c1) = search(
        &screen,
        &window,
        u2 as i64 * r - r,
        u2 as i64 * r + r,
        v2 as i64 * r - r,
        v2 as i64 * r + r,
    );
    Some(Match {
        x: u1 as u32,
        y: v1 as u32,
        score: c1,
        coarse_score: c8,
    })
}
