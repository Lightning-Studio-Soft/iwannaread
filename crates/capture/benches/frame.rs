//! Microbenchmarks of the capture copy and transform paths, on 1080p frames:
//! cropping the dialogue region out of a frame (what the change gate and OCR
//! get), the packed RGB copy, and the capture-card colour conversions
//! (YUYV and NV12 to BGRA, MJPEG decode is left to the card tests).
//!
//! `cargo bench -p iwr-capture --bench frame` (docs/phase2/quality.md "Benchmarks").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use iwr_capture::yuv::{YuvMatrix, YuvRange, YuvToRgb, nv12_to_bgra, yuyv_to_bgra};
use iwr_capture::{Frame, PixelFormat, SourceKind};
use iwr_core::Rect;

const W: u32 = 1920;
const H: u32 = 1080;

/// Deterministic noise, so no conversion gets a flat-colour shortcut.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn frame() -> Frame {
    Frame {
        width: W,
        height: H,
        stride: W * 4,
        format: PixelFormat::Bgrx8,
        data: noise((W * H * 4) as usize).into(),
        damage: vec![],
        damage_exact: true,
        timestamp: Duration::ZERO,
        sequence: 0,
        source: SourceKind::Window,
        geometry: None,
    }
}

fn benches(c: &mut Criterion) {
    let f = frame();
    // run's default dialogue region: the bottom 38 % of the window.
    let region = Rect::new(0.0, H as f32 * 0.62, W as f32, H as f32 * 0.38);
    let mut g = c.benchmark_group("capture");
    g.throughput(Throughput::Bytes(u64::from(W * H * 4)));
    g.bench_function("crop_dialogue_1080p", |b| {
        b.iter(|| black_box(f.crop(black_box(region))))
    });
    g.bench_function("to_rgb8_1080p", |b| b.iter(|| black_box(f.to_rgb8())));
    let conv = YuvToRgb::new(YuvMatrix::Bt709, YuvRange::Limited);
    let yuyv = noise((W * H * 2) as usize);
    let nv12 = noise((W * H * 3 / 2) as usize);
    let mut dst = vec![0u8; (W * H * 4) as usize];
    g.bench_function("yuyv_to_bgra_1080p", |b| {
        b.iter(|| yuyv_to_bgra(black_box(&yuyv), W, H, W * 2, &conv, &mut dst).unwrap())
    });
    g.bench_function("nv12_to_bgra_1080p", |b| {
        b.iter(|| nv12_to_bgra(black_box(&nv12), W, H, W, &conv, &mut dst).unwrap())
    });
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
