//! Whole-frame OCR speed, CPU against GPU: `TextReader::read` on full frames,
//! as a capture card's are read, with the PP-OCRv6 engine the pipeline uses.
//! Prints a summary and writes one JSON line per frame (medians and the
//! lines read), so a CPU run and a GPU run can be compared line for line.
//!
//! ```text
//! frame_bench DIR --out FILE.jsonl [--gpu] [--det-max-side N] [--threads 4] [--passes 5] [--warmup 3] [--limit 20]
//! ```
//!
//! `DIR` holds PNG or JPEG frames (name order). `--gpu` asks for ONNX
//! Runtime's WebGPU provider; which ONNX Runtime is loaded decides whether it
//! exists (`LD_LIBRARY_PATH`): without it the run silently stays on the CPU.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrPaths, PpOcrVariant};
use iwr_vision::reader::TextReader;
use iwr_vision::{OcrHints, OwnedImage};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(args.first().expect("frame_bench DIR --out FILE.jsonl"));
    let out = PathBuf::from(arg(&args, "--out").expect("--out FILE.jsonl"));
    let gpu = args.iter().any(|a| a == "--gpu");
    let num = |name: &str, default: usize| {
        arg(&args, name).map_or(default, |v| v.parse().expect("a number"))
    };
    let det_max_side = num("--det-max-side", 4000) as u32;
    let (threads, passes, warmup, limit) = (
        num("--threads", 4),
        num("--passes", 5).max(1),
        num("--warmup", 3),
        num("--limit", 20),
    );

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("frames dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
        })
        .collect();
    paths.sort();
    paths.truncate(limit);
    let frames: Vec<OwnedImage> = paths.iter().map(|p| common::load_png(p)).collect();

    let models = common::models_dir().expect("models (set IWR_MODELS_DIR)");
    let t0 = Instant::now();
    let engine = PpOcr::new(
        PpOcrVariant::General,
        &PpOcrPaths::from_cache(&models, PpOcrVariant::General).expect("PP-OCR files"),
        &EngineOptions {
            intra_threads: threads,
            allow_spinning: false,
            gpu,
            det_max_side,
        },
    )
    .expect("load PP-OCR");
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let reader = TextReader::new(Arc::new(engine));
    let hints = OcrHints::default();
    let t1 = Instant::now();
    for i in 0..warmup {
        let _ = reader.read(frames[i % frames.len()].view(), &hints, None);
    }
    let warmup_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let mut f = std::io::BufWriter::new(std::fs::File::create(&out).expect("out"));
    let (mut all_det, mut all_rec, mut all_total) = (Vec::new(), Vec::new(), Vec::new());
    for (path, frame) in paths.iter().zip(&frames) {
        let (mut det, mut rec, mut total) = (Vec::new(), Vec::new(), Vec::new());
        let mut lines = Vec::new();
        for _ in 0..passes {
            let t = Instant::now();
            let read = reader.read(frame.view(), &hints, None).expect("read");
            total.push(t.elapsed().as_secs_f64() * 1000.0);
            det.push(read.stats.detect_ms);
            rec.push(read.stats.recognize_ms);
            lines = read
                .lines
                .iter()
                .map(|l| l.text.clone())
                .collect::<Vec<_>>();
        }
        let (d, r, t) = (median(&mut det), median(&mut rec), median(&mut total));
        all_det.push(d);
        all_rec.push(r);
        all_total.push(t);
        let line = serde_json::json!({
            "frame": path.file_name().map(|n| n.to_string_lossy().into_owned()),
            "detect_ms": d, "recognize_ms": r, "total_ms": t, "lines": lines,
        });
        writeln!(f, "{line}").expect("write");
    }
    let summary = serde_json::json!({
        "gpu": gpu, "det_max_side": det_max_side, "threads": threads, "frames": frames.len(), "passes": passes,
        "load_ms": load_ms, "warmup_ms": warmup_ms,
        "detect_ms_median": median(&mut all_det), "recognize_ms_median": median(&mut all_rec),
        "total_ms_median": median(&mut all_total),
        "loadavg": std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
    });
    writeln!(f, "{summary}").expect("write");
    println!("{summary}");
}
