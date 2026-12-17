//! Geometry source "image search": find a window-capture frame inside an
//! output-capture frame with normalised cross-correlation (NCC) on a
//! grayscale pyramid: exhaustive search at 1/8 scale, then refinement at 1/2
//! and full scale around the best match.
//!
//!   locate --screen output.png --window window.png [--coarse 8] [--repeat 20]
//!
//! Prints the window's top-left in output pixels, the NCC score and timings
//! (median over --repeat runs; image decoding is not timed).
use s5_geometry::Args;
use std::time::Instant;

struct Gray {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Gray {
    fn from_png(path: &str) -> Gray {
        let img = image::open(path).expect("open png").to_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let px = img
            .pixels()
            .map(|p| 0.299 * p.0[0] as f32 + 0.587 * p.0[1] as f32 + 0.114 * p.0[2] as f32)
            .collect();
        Gray { w, h, px }
    }
    /// Box-filter downscale by an integer factor.
    fn down(&self, f: usize) -> Gray {
        if f == 1 {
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

/// NCC of template `t` placed at (u, v) in `s`.
fn ncc_at(s: &Gray, t: &Gray, tz: &[f32], tnorm: f32, u: usize, v: usize) -> f32 {
    let (mut sum, mut sum2, mut dot) = (0f64, 0f64, 0f64);
    for y in 0..t.h {
        let srow = &s.px[(v + y) * s.w + u..][..t.w];
        let trow = &tz[y * t.w..][..t.w];
        let (mut a, mut b, mut c) = (0f64, 0f64, 0f64);
        for (&sv, &tv) in srow.iter().zip(trow) {
            let (sv, tv) = (sv as f64, tv as f64);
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
    (dot / (var.sqrt() * tnorm as f64)) as f32
}

fn zero_mean(t: &Gray) -> (Vec<f32>, f32) {
    let mean = t.px.iter().map(|&v| v as f64).sum::<f64>() / t.px.len() as f64;
    let tz: Vec<f32> = t.px.iter().map(|&v| (v as f64 - mean) as f32).collect();
    let norm = tz.iter().map(|&v| v as f64 * v as f64).sum::<f64>().sqrt();
    (tz, norm as f32)
}

/// Best NCC position in `s` for `t`, searching u in [u0, u1], v in [v0, v1].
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

fn main() {
    let args = Args::from_env();
    let screen = Gray::from_png(&args.get("--screen").expect("--screen"));
    let window = Gray::from_png(&args.get("--window").expect("--window"));
    let coarse: usize = args.get("--coarse").map_or(8, |v| v.parse().unwrap());
    let repeat: usize = args.get("--repeat").map_or(10, |v| v.parse().unwrap());
    assert!(
        window.w <= screen.w && window.h <= screen.h,
        "window frame larger than the output frame"
    );

    let mut runs = vec![];
    let mut result = (0, 0, 0f32, 0f32);
    for _ in 0..repeat {
        let t0 = Instant::now();
        let (s8, t8) = (screen.down(coarse), window.down(coarse));
        let (u, v, c8) = search(&s8, &t8, 0, i64::MAX, 0, i64::MAX);
        let t1 = Instant::now();
        let mid = (coarse / 4).max(1);
        let (s2, t2) = (screen.down(mid), window.down(mid));
        let r = (coarse / mid) as i64;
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
        let t2e = Instant::now();
        runs.push((
            (t1 - t0).as_secs_f64() * 1000.0,
            (t2e - t1).as_secs_f64() * 1000.0,
            (t2e - t0).as_secs_f64() * 1000.0,
        ));
        result = (u1, v1, c1, c8);
    }
    let med = |f: fn(&(f64, f64, f64)) -> f64| {
        let mut v: Vec<f64> = runs.iter().map(f).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    println!(
        "{{\"source\":\"image-search\",\"x\":{},\"y\":{},\"w\":{},\"h\":{},\"ncc\":{:.4},\"ncc_coarse\":{:.4},\"screen\":[{},{}],\"coarse_factor\":{coarse},\"ms_coarse\":{:.2},\"ms_refine\":{:.2},\"ms_total\":{:.2},\"repeats\":{repeat},\"threads\":1}}",
        result.0,
        result.1,
        window.w,
        window.h,
        result.2,
        result.3,
        screen.w,
        screen.h,
        med(|r| r.0),
        med(|r| r.1),
        med(|r| r.2)
    );
}
