//! Microbenchmarks of the pipeline's layout of a read (`overlay.layout`'s
//! input side, which runs on every OCR read): the speaker split, the UI-label
//! split and line grouping, on a dialogue box of five lines plus quick-menu
//! labels, and on a 40-box screen (area mode on a menu).
//!
//! `cargo bench -p iwr-pipeline --bench layout` (docs/phase2/quality.md "Benchmarks").

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use iwr_core::Rect;
use iwr_pipeline::layout::{group_lines, same_line_groups, split_labels, split_speaker};
use iwr_vision::OcrLine;

fn line(text: &str, x: f32, y: f32, w: f32) -> OcrLine {
    OcrLine {
        text: text.to_owned(),
        confidence: 0.95,
        bbox: Rect::new(x, y, w, 34.0),
        vertical: false,
    }
}

fn dialogue() -> Vec<OcrLine> {
    let mut v = vec![line("葵", 90.0, 700.0, 40.0)];
    for (i, t) in [
        "「ねえハル、またパンだけ？",
        "たまにはちゃんとしたお弁当も食べなよ。",
        "わたしが作ってあげようか？」",
        "……べ、別に深い意味はないからね！",
        "（風が強い屋上だった。）",
    ]
    .iter()
    .enumerate()
    {
        v.push(line(t, 120.0, 760.0 + 44.0 * i as f32, 900.0));
    }
    for (i, t) in ["Auto", "Skip", "Log", "Save", "Load", "Menu"]
        .iter()
        .enumerate()
    {
        v.push(line(t, 1300.0 + 90.0 * i as f32, 1010.0, 70.0));
    }
    v
}

fn screen() -> Vec<Rect> {
    (0..40)
        .map(|i| {
            Rect::new(
                100.0 + 420.0 * (i % 4) as f32,
                80.0 + 48.0 * (i / 4) as f32,
                380.0,
                34.0,
            )
        })
        .collect()
}

fn benches(c: &mut Criterion) {
    let d = dialogue();
    let rects = screen();
    let mut g = c.benchmark_group("layout");
    g.bench_function("split_speaker_dialogue", |b| {
        b.iter(|| black_box(split_speaker(black_box(&d))))
    });
    g.bench_function("split_labels_dialogue", |b| {
        b.iter(|| black_box(split_labels(black_box(&d))))
    });
    g.bench_function("group_lines_40_boxes", |b| {
        b.iter(|| black_box(group_lines(black_box(&rects))))
    });
    g.bench_function("same_line_groups_40_boxes", |b| {
        b.iter(|| black_box(same_line_groups(black_box(&rects))))
    });
    g.finish();
}

criterion_group!(group, benches);
criterion_main!(group);
