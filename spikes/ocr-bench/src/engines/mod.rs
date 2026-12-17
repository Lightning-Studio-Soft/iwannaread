//! OCR engines under test. Each takes a dialogue-box crop and returns lines.

pub mod manga;
pub mod meiki;
pub mod ppocr;

use anyhow::{Result, anyhow};
use image::RgbImage;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    /// Axis-aligned box [x0, y0, x1, y1] in crop pixels.
    pub bbox: [f32; 4],
    pub conf: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Timing {
    /// Detection stage, when the engine exposes it separately.
    pub det_ms: Option<f64>,
    /// Recognition stage, when exposed separately.
    pub rec_ms: Option<f64>,
}

pub trait Engine {
    fn name(&self) -> &str;
    fn ocr(&mut self, img: &RgbImage) -> Result<(Vec<OcrLine>, Timing)>;
}

/// Threading for one benchmark run.
#[derive(Clone, Copy, Debug)]
pub struct Threads {
    /// ONNX Runtime intra-op threads; None leaves ORT's default (one per physical core).
    pub intra: Option<usize>,
    /// ORT `session.intra_op.allow_spinning` (ORT default: on).
    pub spin: bool,
}

pub fn session(path: &std::path::Path, threads: Threads) -> Result<Session> {
    let mut b = Session::builder()?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| anyhow!("{e}"))?;
    if let Some(n) = threads.intra {
        b = b.with_intra_threads(n).map_err(|e| anyhow!("{e}"))?;
    }
    if !threads.spin {
        b = b
            .with_intra_op_spinning(false)
            .map_err(|e| anyhow!("{e}"))?;
    }
    b.commit_from_file(path)
        .map_err(|e| anyhow!("{}: {e}", path.display()))
}

pub fn ms_since(t: std::time::Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
