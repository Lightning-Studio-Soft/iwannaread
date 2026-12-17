//! Local OCR engines on ONNX Runtime.
//!
//! | Engine | Models | Licence of the weights |
//! |---|---|---|
//! | [`PpOcr`] [`PpOcrVariant::General`] | PP-OCRv6 tiny detector + small recogniser (Japanese, Chinese, English, Latin) | Apache-2.0 |
//! | [`PpOcr`] [`PpOcrVariant::Korean`] | PP-OCRv6 tiny detector + `korean_PP-OCRv5_mobile_rec` | Apache-2.0 |
//! | `MeikiOcr` (feature `meiki`) | meiki.text.detect.v0.1 + meiki.text.rec.v0 (horizontal and vertical) | **LGPL-3.0** |
//!
//! Constructors take explicit model file paths; finding and downloading the
//! files is the model downloader's job. Thread settings follow S2: at most 4
//! intra-op threads and `session.intra_op.allow_spinning = 0`. ORT's defaults
//! (one spinning thread per core) were 2–6× slower and burned up to 7.6
//! CPU-seconds per crop.

#[cfg(feature = "meiki")]
mod meiki;
mod ppocr;

#[cfg(feature = "meiki")]
pub use meiki::{MeikiOcr, MeikiPaths};
pub use ppocr::{PpOcr, PpOcrPaths, PpOcrVariant, read_dictionary};

use crate::OcrError;

/// Threading for one engine. The defaults are the S2 `4-nospin` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineOptions {
    /// ONNX Runtime intra-op threads per session, and the size of the engine's
    /// private rayon pool for pre- and post-processing. Default:
    /// `min(4, available CPUs)`.
    pub intra_threads: usize,
    /// `session.intra_op.allow_spinning`. Default `false`: idle ORT workers
    /// sleep instead of spinning on cores the game needs.
    pub allow_spinning: bool,
    /// Run the models on the GPU through ONNX Runtime's WebGPU provider
    /// (Vulkan underneath: NVIDIA, AMD and Intel alike), falling back to the
    /// CPU when the loaded ONNX Runtime has no WebGPU or no GPU answers.
    /// Set it only where Vulkan sees a GPU: ONNX Runtime 1.27.0 falls back
    /// when Dawn finds no adapter, but then crashes when the process exits
    /// (a null call in `ReleaseEnv`).
    pub gpu: bool,
    /// The longest side text detection sees: a bigger picture is scaled down
    /// for detection only, and recognition still reads full-size crops. A
    /// capture card's 1920x1080 frame at 960 costs a quarter of the work.
    /// Default: no limit (PaddleOCR's cap of 4000).
    pub det_max_side: u32,
}

impl Default for EngineOptions {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self {
            intra_threads: cpus.clamp(1, 4),
            allow_spinning: false,
            gpu: false,
            det_max_side: 4000,
        }
    }
}

/// Whether the loaded ONNX Runtime has the WebGPU provider that
/// [`EngineOptions::gpu`] asks for. nixpkgs' build has none; the Flatpak
/// ships Microsoft's WebGPU build.
pub fn gpu_provider_available() -> bool {
    use ort::ep::ExecutionProvider;
    ort::ep::WebGPU::default().is_available().unwrap_or(false)
}

impl EngineOptions {
    pub(crate) fn threads(&self) -> usize {
        self.intra_threads.max(1)
    }

    /// A private rayon pool, so the engine's image work stays on
    /// `intra_threads` threads instead of the global pool (one per CPU).
    pub(crate) fn rayon_pool(&self, name: &'static str) -> Result<rayon::ThreadPool, OcrError> {
        rayon::ThreadPoolBuilder::new()
            .num_threads(self.threads())
            .thread_name(move |i| format!("{name}-{i}"))
            .build()
            .map_err(|e| OcrError::Engine(format!("rayon pool: {e}")))
    }
}

/// The newest revision directory of a Hugging Face repo in a model cache laid
/// out as `<root>/<owner>__<repo>/<revision>/` (AGENTS.md, and S2's
/// `fetch-models.sh`). Revisions are commit hashes, so "newest" is just the
/// last in sorted order; a cache normally holds one.
pub fn cached_repo_dir(root: &std::path::Path, repo: &str) -> Result<std::path::PathBuf, OcrError> {
    let base = root.join(repo.replace('/', "__"));
    let mut dirs: Vec<std::path::PathBuf> = std::fs::read_dir(&base)
        .map_err(|_| OcrError::ModelMissing(base.display().to_string()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.pop()
        .ok_or_else(|| OcrError::ModelMissing(base.display().to_string()))
}

pub(crate) fn require_file(path: &std::path::Path) -> Result<(), OcrError> {
    if path.is_file() {
        Ok(())
    } else {
        Err(OcrError::ModelMissing(path.display().to_string()))
    }
}

pub(crate) fn ms_since(t: std::time::Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_s2() {
        let o = EngineOptions::default();
        assert!((1..=4).contains(&o.intra_threads));
        assert!(!o.allow_spinning);
        assert_eq!(
            EngineOptions {
                intra_threads: 0,
                allow_spinning: false,
                gpu: false,
                det_max_side: 4000,
            }
            .threads(),
            1
        );
    }

    #[test]
    fn missing_model_is_a_typed_error() {
        let err = require_file(std::path::Path::new("/nonexistent/model.onnx")).unwrap_err();
        assert!(matches!(err, OcrError::ModelMissing(_)));
    }
}
