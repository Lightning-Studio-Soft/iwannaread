//! Microbenchmarks of the vision hot paths that run on every frame or read:
//! preprocess (a BGRA region to the packed RGB the OCR models take, the
//! `preprocess` span), the 64 px thumbnail and its diff (change-gate stage
//! 2), and the fuzzy dedup (stage 5) on Japanese and English lines.
//!
//! `cargo bench -p iwr-vision --bench hot` (docs/phase2/quality.md "Benchmarks").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use iwr_vision::dedup::{Dedup, DedupConfig, similarity};
use iwr_vision::thumbnail::{changed_pixels, thumbnail};
use iwr_vision::{ImageView, PixelFormat};

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn benches(c: &mut Criterion) {
    // run's default dialogue region of a 1080p frame: 1920 x 410.
    let (w, h) = (1920u32, 410u32);
    let a = noise((w * h * 4) as usize, 7);
    let b2 = noise((w * h * 4) as usize, 11);
    fn view(d: &[u8]) -> ImageView<'_> {
        ImageView::new(1920, 410, 1920 * 4, PixelFormat::Bgra8, d).unwrap()
    }
    let mut g = c.benchmark_group("vision");
    g.throughput(Throughput::Bytes(u64::from(w * h * 4)));
    g.bench_function("preprocess_to_rgb_dialogue", |b| {
        b.iter(|| black_box(view(&a).to_rgb_owned().unwrap()))
    });
    g.bench_function("thumbnail_dialogue", |b| {
        b.iter(|| black_box(thumbnail(view(&a))))
    });
    g.throughput(Throughput::Elements(1));
    let (ta, tb) = (thumbnail(view(&a)).unwrap(), thumbnail(view(&b2)).unwrap());
    g.bench_function("thumbnail_changed_pixels", |b| {
        b.iter(|| black_box(changed_pixels(black_box(&ta), black_box(&tb), 16)))
    });
    let ja = (
        "「ねえハル、またパンだけ？たまにはちゃんとしたお弁当も食べなよ。」",
        "「ねえハル、またパンだけ？たまにはちゃんとしたお弁当も食べなよ」",
    );
    let en = (
        "I told you a dozen times, I was working the night shift at the front desk!",
        "I told you a dozen times, I was working the night shift at the front desk.",
    );
    g.bench_function("dedup_similarity_ja", |b| {
        b.iter(|| black_box(similarity(black_box(ja.0), black_box(ja.1))))
    });
    g.bench_function("dedup_similarity_en", |b| {
        b.iter(|| black_box(similarity(black_box(en.0), black_box(en.1))))
    });
    // A full memory (the default 20 recent lines), then a near-repeat.
    let mut d = Dedup::new(DedupConfig::default());
    for i in 0..20u64 {
        d.remember(Duration::from_secs(i), &format!("{}{i}", ja.0));
    }
    g.bench_function("dedup_check_full_memory_ja", |b| {
        b.iter(|| black_box(d.check(Duration::from_secs(21), black_box(ja.1))))
    });
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
