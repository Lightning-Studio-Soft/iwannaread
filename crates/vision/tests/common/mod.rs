//! Shared by the integration tests and `examples/ocr_bench.rs`: finding the
//! downloaded models, loading labelled crops, and scoring.
//!
//! Models are looked up in `$IWR_MODELS_DIR`, else in the nearest
//! `.cache/models` above this crate (the repo root's, which also covers a git
//! worktree nested inside the repo). Layout: `<owner>__<repo>/<revision>/<file>`
//! (`spikes/ocr-bench/scripts/fetch-models.sh`). Without models, tests print
//! why and pass, unless `IWR_REQUIRE_MODELS=1`, which makes that a failure.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use iwr_vision::engines::{EngineOptions, PpOcr, PpOcrPaths, PpOcrVariant};
use iwr_vision::{OwnedImage, PixelFormat};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn models_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("IWR_MODELS_DIR") {
        return Some(PathBuf::from(d));
    }
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .map(|a| a.join(".cache/models"))
        .find(|p| p.join("PaddlePaddle__PP-OCRv6_tiny_det_onnx").is_dir())
}

/// `None` (after saying why) when the models are absent and not required.
pub fn models_or_skip(what: &str) -> Option<PathBuf> {
    match models_dir() {
        Some(d) => Some(d),
        None => {
            if std::env::var("IWR_REQUIRE_MODELS").as_deref() == Ok("1") {
                panic!("{what}: models not found (IWR_REQUIRE_MODELS=1); set IWR_MODELS_DIR");
            }
            eprintln!("skipping {what}: no .cache/models found (set IWR_MODELS_DIR)");
            None
        }
    }
}

pub fn ppocr(models: &Path, variant: PpOcrVariant, threads: usize) -> PpOcr {
    PpOcr::new(
        variant,
        &PpOcrPaths::from_cache(models, variant).expect("PP-OCR files in the cache"),
        &EngineOptions {
            intra_threads: threads,
            allow_spinning: false,
            gpu: false,
            det_max_side: 4000,
        },
    )
    .expect("load PP-OCR")
}

#[cfg(feature = "meiki")]
pub fn meiki(models: &Path, detector: &str, threads: usize) -> iwr_vision::engines::MeikiOcr {
    iwr_vision::engines::MeikiOcr::new(
        &iwr_vision::engines::MeikiPaths::from_cache(models, detector).expect("meiki files"),
        &EngineOptions {
            intra_threads: threads,
            allow_spinning: false,
            gpu: false,
            det_max_side: 4000,
        },
    )
    .expect("load meikiocr")
}

/// One labelled crop of `ocr-synth-v1` (subset of the label fields).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Label {
    pub id: String,
    pub file: String,
    pub bucket: String,
    pub lang: String,
    pub text: String,
    pub text_with_furigana: String,
}

/// Labels of a set directory. `samples/` stores `<id>.png` flat; the full set
/// stores `<bucket>/<id>.png` (the label's `file`).
pub fn load_labels(dir: &Path) -> Vec<(Label, PathBuf)> {
    let text = std::fs::read_to_string(dir.join("labels.jsonl")).expect("labels.jsonl");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let label: Label = serde_json::from_str(l).expect("label");
            let nested = dir.join(&label.file);
            let flat = dir.join(format!("{}.png", label.id));
            let path = if nested.is_file() { nested } else { flat };
            (label, path)
        })
        .collect()
}

pub fn samples_dir() -> PathBuf {
    repo_root().join("docs/verification/phase0/ocr/samples")
}

pub fn load_png(path: &Path) -> OwnedImage {
    let rgb = image::open(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .to_rgb8();
    OwnedImage {
        width: rgb.width(),
        height: rgb.height(),
        format: PixelFormat::Rgb8,
        data: rgb.into_raw(),
    }
}

/// S2's joining for scoring: no separator for Japanese, one space otherwise.
pub fn join_for_lang<S: AsRef<str>>(lines: &[S], lang: &str) -> String {
    let sep = if lang == "ja" { "" } else { " " };
    lines
        .iter()
        .map(|l| l.as_ref())
        .collect::<Vec<_>>()
        .join(sep)
}

/// S2's proposed CI gates (CER %, `max(1.0, 1.5 × measured)` rounded up to
/// 0.5), per bucket, for the default pipelines. `ja-vertical` is the PP-OCR
/// fallback gate (the manga-ocr route is not in this crate).
pub fn s2_gate(bucket: &str) -> f64 {
    match bucket {
        "ja-clean" => 1.0,
        "ja-outline" => 3.0,
        "ja-ruby" => 6.0,
        "ja-pixel" => 2.5,
        "ja-vertical" => 12.5,
        "ja-typewriter" => 3.5,
        "en-clean" => 1.0,
        "en-outline" => 1.0,
        "ko-clean" => 7.0,
        other => panic!("no S2 gate for {other}"),
    }
}
