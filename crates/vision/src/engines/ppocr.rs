//! PP-OCR (PaddleOCR) on ONNX Runtime through `oar-ocr`'s detection and
//! recognition adapters.
//!
//! The S2 spike ran `oar-ocr`'s whole `OAROCR` pipeline in one call. Here the
//! two stages are separate so the reader can recognise only the boxes that
//! changed, but each stage does what that pipeline did, step for step:
//!
//! 1. DB detection with the detector's `inference.yml` thresholds
//!    (thresh 0.2, box 0.4, unclip 1.4) and PaddleOCR 3.x resizing (short side
//!    at least 64 px, long side at most 4000 px, so dialogue crops are never
//!    downscaled);
//! 2. boxes sorted top to bottom, then left to right within 10 px;
//! 3. each quadrilateral cropped and rectified, and rotated when it is at
//!    least 1.5× taller than wide (vertical text);
//! 4. crops sorted by aspect ratio and recognised in batches of 4 (the CPU
//!    default for these models), with CTC decoding over the recogniser's
//!    dictionary.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use iwr_core::{Point, Rect};
use oar_ocr::core::config::{OrtExecutionProvider, OrtSessionConfig};
use oar_ocr::core::traits::OrtConfigurable;
use oar_ocr::core::{AdapterBuilder, ImageTaskInput, ModelAdapter};
use oar_ocr::domain::adapters::{
    TextDetectionAdapter, TextDetectionAdapterBuilder, TextRecognitionAdapter,
    TextRecognitionAdapterBuilder,
};
use oar_ocr::domain::tasks::TextDetectionConfig;
use oar_ocr::processors::{BoundingBox, LimitType, Point as OarPoint};
use serde_yaml_ng::Value;

use super::{EngineOptions, ms_since, require_file};
use crate::{ImageView, OcrEngine, OcrError, OcrHints, OcrLine, PixelRect, TextBox};

/// Which recogniser the engine wraps. The detector is the same for both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PpOcrVariant {
    /// PP-OCRv6 tiny detector + PP-OCRv6 *small* recogniser: Japanese,
    /// Chinese, English and Latin scripts. The S2 winner. (The tiny
    /// recogniser's dictionary has no kana; never use it for Japanese.)
    General,
    /// PP-OCRv6 tiny detector + `korean_PP-OCRv5_mobile_rec`. PP-OCRv6's
    /// recognisers have no Hangul.
    Korean,
}

impl PpOcrVariant {
    pub const fn id(self) -> &'static str {
        match self {
            Self::General => "ppocr-v6",
            Self::Korean => "ppocr-v6-korean",
        }
    }

    /// The Hugging Face repo of the recogniser (the detector is always
    /// `PaddlePaddle/PP-OCRv6_tiny_det_onnx`).
    pub const fn recognizer_repo(self) -> &'static str {
        match self {
            Self::General => "PaddlePaddle/PP-OCRv6_small_rec_onnx",
            Self::Korean => "PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx",
        }
    }
}

/// Model files for [`PpOcr`]. All are from the PaddlePaddle Hugging Face
/// repos (Apache-2.0); revisions and hashes are in S2 and `models.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PpOcrPaths {
    /// Detector ONNX, e.g. `PP-OCRv6_tiny_det_onnx/inference.onnx`.
    pub detector: PathBuf,
    /// The detector's `inference.yml`, for its DB thresholds. `None` uses the
    /// PP-OCRv6 values (thresh 0.2, box 0.4, unclip 1.4, 3000 candidates).
    pub detector_config: Option<PathBuf>,
    /// Recogniser ONNX, e.g. `PP-OCRv6_small_rec_onnx/inference.onnx`.
    pub recognizer: PathBuf,
    /// The recogniser's dictionary: its `inference.yml`
    /// (`PostProcess.character_dict`) or a `.txt` file with one entry per line.
    pub dictionary: PathBuf,
}

impl PpOcrPaths {
    /// The PaddleX layout: `inference.onnx` and `inference.yml` side by side
    /// in each model's directory.
    pub fn from_dirs(detector_dir: &Path, recognizer_dir: &Path) -> Self {
        Self {
            detector: detector_dir.join("inference.onnx"),
            detector_config: Some(detector_dir.join("inference.yml")),
            recognizer: recognizer_dir.join("inference.onnx"),
            dictionary: recognizer_dir.join("inference.yml"),
        }
    }

    /// The files for `variant` in a model cache laid out as
    /// `<root>/<owner>__<repo>/<revision>/` ([`super::cached_repo_dir`]).
    pub fn from_cache(root: &Path, variant: PpOcrVariant) -> Result<Self, OcrError> {
        let det = super::cached_repo_dir(root, "PaddlePaddle/PP-OCRv6_tiny_det_onnx")?;
        let rec = super::cached_repo_dir(root, variant.recognizer_repo())?;
        Ok(Self::from_dirs(&det, &rec))
    }
}

/// DB post-processing parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DbParams {
    thresh: f32,
    box_thresh: f32,
    unclip_ratio: f32,
    max_candidates: usize,
}

impl Default for DbParams {
    /// PP-OCRv6 tiny/small/medium `inference.yml` values.
    fn default() -> Self {
        Self {
            thresh: 0.2,
            box_thresh: 0.4,
            unclip_ratio: 1.4,
            max_candidates: 3000,
        }
    }
}

/// Recognition batch for CPU, as `oar-ocr`'s pipeline uses for these models.
const REGION_BATCH: usize = 4;
/// Long-side cap before detection (PaddleOCR's `max_side_limit`).
const MAX_SIDE_LEN: u32 = 4000;

/// PP-OCRv6 detection and recognition.
pub struct PpOcr {
    variant: PpOcrVariant,
    det: TextDetectionAdapter,
    rec: TextRecognitionAdapter,
    pool: rayon::ThreadPool,
    /// Detection sees at most this long a side ([`EngineOptions::det_max_side`]).
    det_max_side: u32,
    /// Session creation time for both models, in milliseconds.
    load_ms: f64,
}

impl std::fmt::Debug for PpOcr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PpOcr")
            .field("variant", &self.variant)
            .field("threads", &self.pool.current_num_threads())
            .finish_non_exhaustive()
    }
}

fn yml(path: &Path) -> Result<Value, OcrError> {
    let text = std::fs::read_to_string(path).map_err(|e| OcrError::ModelLoad {
        path: path.display().to_string(),
        message: e.to_string(),
    })?;
    serde_yaml_ng::from_str(&text).map_err(|e| OcrError::ModelLoad {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

/// The CTC character list from a PaddleX `inference.yml`, or from a text file
/// with one entry per line.
pub fn read_dictionary(path: &Path) -> Result<Vec<String>, OcrError> {
    let bad = |message: String| OcrError::ModelLoad {
        path: path.display().to_string(),
        message,
    };
    let is_yml = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("yml") || e.eq_ignore_ascii_case("yaml"));
    if !is_yml {
        let text = std::fs::read_to_string(path).map_err(|e| bad(e.to_string()))?;
        return Ok(text.lines().map(str::to_string).collect());
    }
    let v = yml(path)?;
    let list = v
        .get("PostProcess")
        .and_then(|p| p.get("character_dict"))
        .and_then(|d| d.as_sequence())
        .ok_or_else(|| bad("no PostProcess.character_dict".into()))?;
    // YAML turns entries such as `0` or `true` into numbers and booleans.
    list.iter()
        .map(|e| match e {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            other => Err(bad(format!("unexpected dictionary entry {other:?}"))),
        })
        .collect()
}

fn read_db_params(path: &Path) -> Result<DbParams, OcrError> {
    let v = yml(path)?;
    let pp = v.get("PostProcess").ok_or_else(|| OcrError::ModelLoad {
        path: path.display().to_string(),
        message: "no PostProcess section".into(),
    })?;
    let d = DbParams::default();
    let f = |k: &str, default: f32| {
        pp.get(k)
            .and_then(Value::as_f64)
            .map_or(default, |x| x as f32)
    };
    Ok(DbParams {
        thresh: f("thresh", d.thresh),
        box_thresh: f("box_thresh", d.box_thresh),
        unclip_ratio: f("unclip_ratio", d.unclip_ratio),
        max_candidates: pp
            .get("max_candidates")
            .and_then(Value::as_u64)
            .map_or(d.max_candidates, |x| x as usize),
    })
}

fn engine_err(stage: &str) -> impl Fn(oar_ocr::core::OCRError) -> OcrError + '_ {
    move |e| OcrError::Engine(format!("{stage}: {e}"))
}

fn load_err(path: &Path) -> impl Fn(oar_ocr::core::OCRError) -> OcrError + '_ {
    move |e| OcrError::ModelLoad {
        path: path.display().to_string(),
        message: e.to_string(),
    }
}

/// Sort detections top to bottom, then left to right when two boxes start
/// within 10 px vertically (PaddleOCR's `sorted_boxes`, as `oar-ocr` does it).
fn sort_boxes(mut boxes: Vec<(BoundingBox, f32)>) -> Vec<(BoundingBox, f32)> {
    boxes.sort_by(|(a, _), (b, _)| {
        a.y_min()
            .total_cmp(&b.y_min())
            .then_with(|| a.x_min().total_cmp(&b.x_min()))
    });
    let n = boxes.len();
    for i in 0..n.saturating_sub(1) {
        for j in (0..=i).rev() {
            let (cy, cx) = (boxes[j].0.y_min(), boxes[j].0.x_min());
            let (ny, nx) = (boxes[j + 1].0.y_min(), boxes[j + 1].0.x_min());
            if (ny - cy).abs() < 10.0 && nx < cx {
                boxes.swap(j, j + 1);
            } else {
                break;
            }
        }
    }
    boxes
}

fn to_text_box(bbox: &BoundingBox, score: f32) -> TextBox {
    let (x0, y0, x1, y1) = (bbox.x_min(), bbox.y_min(), bbox.x_max(), bbox.y_max());
    let rect = Rect::new(x0, y0, x1 - x0, y1 - y0);
    let quad = if bbox.points.len() == 4 {
        [0, 1, 2, 3].map(|i| Point::new(bbox.points[i].x, bbox.points[i].y))
    } else {
        TextBox::from_rect(rect).quad
    };
    TextBox {
        bbox: rect,
        quad,
        score,
    }
}

impl PpOcr {
    /// Load the detector and recogniser. Fails with
    /// [`OcrError::ModelMissing`] if a file does not exist.
    pub fn new(
        variant: PpOcrVariant,
        paths: &PpOcrPaths,
        options: &EngineOptions,
    ) -> Result<Self, OcrError> {
        require_file(&paths.detector)?;
        require_file(&paths.recognizer)?;
        require_file(&paths.dictionary)?;
        let db = match &paths.detector_config {
            Some(p) => {
                require_file(p)?;
                read_db_params(p)?
            }
            None => DbParams::default(),
        };
        let dict = read_dictionary(&paths.dictionary)?;
        if dict.is_empty() {
            return Err(OcrError::ModelLoad {
                path: paths.dictionary.display().to_string(),
                message: "empty dictionary".into(),
            });
        }

        let mut ort = OrtSessionConfig::new().with_intra_threads(options.threads());
        if !options.allow_spinning {
            ort = ort.add_config_entry("session.intra_op.allow_spinning", "0");
        }
        if options.gpu {
            // WebGPU first; ONNX Runtime falls back to the CPU when it was
            // built without WebGPU or finds no adapter, and runs on the CPU
            // whatever node the GPU cannot.
            ort = ort.with_execution_providers(vec![
                OrtExecutionProvider::WebGPU,
                OrtExecutionProvider::CPU,
            ]);
        }
        let det_cfg = TextDetectionConfig {
            score_threshold: db.thresh,
            box_threshold: db.box_thresh,
            unclip_ratio: db.unclip_ratio,
            max_candidates: db.max_candidates,
            // PaddleOCR 3.x pipeline defaults: scale so the short side is at
            // least 64 px (dialogue crops are never downscaled), cap at 4000.
            limit_side_len: Some(64),
            limit_type: Some(LimitType::Min),
            max_side_len: Some(MAX_SIDE_LEN),
        };
        let t0 = Instant::now();
        let det = TextDetectionAdapterBuilder::new()
            .with_ort_config(ort.clone())
            .with_config(det_cfg)
            .build(paths.detector.clone())
            .map_err(load_err(&paths.detector))?;
        let rec = TextRecognitionAdapterBuilder::new()
            .character_dict(dict)
            .with_ort_config(ort)
            .build(paths.recognizer.clone())
            .map_err(load_err(&paths.recognizer))?;
        let load_ms = ms_since(t0);
        Ok(Self {
            variant,
            det,
            rec,
            pool: options.rayon_pool("ppocr")?,
            det_max_side: options.det_max_side.max(32),
            load_ms,
        })
    }

    pub fn variant(&self) -> PpOcrVariant {
        self.variant
    }

    /// How long creating both ONNX Runtime sessions took.
    pub fn load_ms(&self) -> f64 {
        self.load_ms
    }

    fn detect_rgb(&self, rgb: &Arc<image::RgbImage>) -> Result<Vec<TextBox>, OcrError> {
        let _span = tracing::info_span!(iwr_core::spans::OCR_DETECT).entered();
        // A big picture is scaled down for detection only; the boxes are
        // scaled back to the picture's pixels.
        let (w, h) = rgb.dimensions();
        let (seen, sx, sy) = if w.max(h) > self.det_max_side {
            let s = self.det_max_side as f32 / w.max(h) as f32;
            let (dw, dh) = (
                ((w as f32 * s).round() as u32).max(1),
                ((h as f32 * s).round() as u32).max(1),
            );
            let small = image::imageops::resize(
                rgb.as_ref(),
                dw,
                dh,
                image::imageops::FilterType::Triangle,
            );
            (Arc::new(small), w as f32 / dw as f32, h as f32 / dh as f32)
        } else {
            (Arc::clone(rgb), 1.0, 1.0)
        };
        let input = ImageTaskInput::from_arc_images(vec![seen]);
        let out = self
            .det
            .execute(input, None)
            .map_err(engine_err("detection"))?;
        let dets: Vec<(BoundingBox, f32)> = out
            .detections
            .into_iter()
            .next()
            .unwrap_or_default()
            .into_iter()
            .map(|mut d| {
                if sx != 1.0 || sy != 1.0 {
                    for p in &mut d.bbox.points {
                        p.x = (p.x * sx).clamp(0.0, w as f32);
                        p.y = (p.y * sy).clamp(0.0, h as f32);
                    }
                }
                (d.bbox, d.score)
            })
            .collect();
        Ok(sort_boxes(dets)
            .iter()
            .map(|(b, s)| to_text_box(b, *s))
            .collect())
    }

    fn recognize_rgb(
        &self,
        rgb: &image::RgbImage,
        boxes: &[TextBox],
    ) -> Result<Vec<OcrLine>, OcrError> {
        let _span =
            tracing::info_span!(iwr_core::spans::OCR_RECOGNIZE, boxes = boxes.len()).entered();
        let mut lines: Vec<OcrLine> = boxes
            .iter()
            .map(|b| OcrLine {
                text: String::new(),
                confidence: 0.0,
                bbox: b.bbox,
                vertical: b.is_vertical(),
            })
            .collect();
        // Crop and rectify each box; a box that cannot be cropped stays empty.
        let mut crops: Vec<(usize, Arc<image::RgbImage>, f32)> = Vec::with_capacity(boxes.len());
        for (i, b) in boxes.iter().enumerate() {
            let points: Vec<OarPoint> = if is_axis_aligned(b) {
                // Axis-aligned (caller-supplied rectangles, most DB boxes):
                // snap to whole pixels so the crop is an exact copy rather
                // than a resampled warp.
                match PixelRect::from_rect(&b.bbox, rgb.width(), rgb.height()) {
                    Some(r) => {
                        BoundingBox::from_coords(
                            r.x as f32,
                            r.y as f32,
                            r.right() as f32,
                            r.bottom() as f32,
                        )
                        .points
                    }
                    None => continue,
                }
            } else {
                b.quad.iter().map(|p| OarPoint::new(p.x, p.y)).collect()
            };
            let Ok(crop) = oar_ocr::utils::get_rotate_crop_image(rgb, &points) else {
                continue;
            };
            let ratio = crop.width() as f32 / crop.height().max(1) as f32;
            crops.push((i, Arc::new(crop), ratio));
        }
        // Width-homogeneous batches keep padding (and its effect on CTC) small.
        crops.sort_by(|a, b| a.2.total_cmp(&b.2));
        for chunk in crops.chunks(REGION_BATCH) {
            let input = ImageTaskInput::from_arc_images(
                chunk.iter().map(|(_, c, _)| Arc::clone(c)).collect(),
            );
            let out = self
                .rec
                .execute(input, None)
                .map_err(engine_err("recognition"))?;
            for (k, (i, _, _)) in chunk.iter().enumerate() {
                if let Some(text) = out.texts.get(k) {
                    lines[*i].text = text.trim().to_string();
                    lines[*i].confidence = out.scores.get(k).copied().unwrap_or(0.0);
                }
            }
        }
        Ok(lines)
    }
}

fn is_axis_aligned(b: &TextBox) -> bool {
    TextBox::from_rect(b.bbox).quad == b.quad
}

fn to_rgb(image: ImageView<'_>) -> Result<image::RgbImage, OcrError> {
    let _span = tracing::info_span!(iwr_core::spans::PREPROCESS).entered();
    Ok(image.to_rgb_image()?)
}

impl OcrEngine for PpOcr {
    fn id(&self) -> &'static str {
        self.variant.id()
    }

    fn detect(&self, image: ImageView<'_>, _hints: &OcrHints) -> Result<Vec<TextBox>, OcrError> {
        let rgb = Arc::new(to_rgb(image)?);
        self.pool.install(|| self.detect_rgb(&rgb))
    }

    fn recognize_boxes(
        &self,
        image: ImageView<'_>,
        boxes: &[TextBox],
        _hints: &OcrHints,
    ) -> Result<Vec<OcrLine>, OcrError> {
        if boxes.is_empty() {
            return Ok(Vec::new());
        }
        let rgb = to_rgb(image)?;
        self.pool.install(|| self.recognize_rgb(&rgb, boxes))
    }

    fn recognize(&self, image: ImageView<'_>, _hints: &OcrHints) -> Result<Vec<OcrLine>, OcrError> {
        let rgb = Arc::new(to_rgb(image)?);
        self.pool.install(|| {
            let boxes = self.detect_rgb(&rgb)?;
            let lines = self.recognize_rgb(&rgb, &boxes)?;
            Ok(crate::fusion::reading_order(
                lines.into_iter().filter(|l| !l.text.is_empty()).collect(),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(x0: f32, y0: f32, x1: f32, y1: f32) -> (BoundingBox, f32) {
        (BoundingBox::from_coords(x0, y0, x1, y1), 0.9)
    }

    #[test]
    fn boxes_sort_by_rows_then_left_to_right() {
        let sorted = sort_boxes(vec![
            bb(300.0, 104.0, 400.0, 130.0),
            bb(10.0, 100.0, 200.0, 130.0),
            bb(10.0, 10.0, 200.0, 40.0),
        ]);
        let xs: Vec<(f32, f32)> = sorted.iter().map(|(b, _)| (b.x_min(), b.y_min())).collect();
        assert_eq!(xs, vec![(10.0, 10.0), (10.0, 100.0), (300.0, 104.0)]);
    }

    #[test]
    fn text_box_keeps_quad_and_bounds() {
        let b = BoundingBox::new(vec![
            OarPoint::new(10.0, 12.0),
            OarPoint::new(110.0, 10.0),
            OarPoint::new(112.0, 40.0),
            OarPoint::new(12.0, 42.0),
        ]);
        let t = to_text_box(&b, 0.8);
        assert_eq!(t.bbox, Rect::new(10.0, 10.0, 102.0, 32.0));
        assert_eq!(t.quad[1], Point::new(110.0, 10.0));
        assert!(!is_axis_aligned(&t));
        assert!(is_axis_aligned(&TextBox::from_rect(t.bbox)));
    }

    #[test]
    fn dictionary_from_text_file() {
        let dir = std::env::temp_dir().join(format!("iwr-vision-dict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("dict.txt");
        std::fs::write(&p, "あ\nい\n0\n").unwrap();
        assert_eq!(read_dictionary(&p).unwrap(), vec!["あ", "い", "0"]);
        let y = dir.join("inference.yml");
        std::fs::write(
            &y,
            "PostProcess:\n  character_dict:\n  - あ\n  - 0\n  - true\n",
        )
        .unwrap();
        assert_eq!(read_dictionary(&y).unwrap(), vec!["あ", "0", "true"]);
        std::fs::write(&y, "PostProcess:\n  thresh: 0.3\n  box_thresh: 0.5\n").unwrap();
        let db = read_db_params(&y).unwrap();
        assert_eq!((db.thresh, db.box_thresh, db.unclip_ratio), (0.3, 0.5, 1.4));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_files_fail_cleanly() {
        let paths =
            PpOcrPaths::from_dirs(Path::new("/nonexistent/det"), Path::new("/nonexistent/rec"));
        let err = PpOcr::new(PpOcrVariant::General, &paths, &EngineOptions::default()).unwrap_err();
        assert!(matches!(err, OcrError::ModelMissing(_)));
    }
}
