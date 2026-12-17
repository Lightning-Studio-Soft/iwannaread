//! PaddleOCR PP-OCR detection + recognition through the `oar-ocr` crate,
//! which implements DB post-processing and CTC decoding in Rust.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use image::RgbImage;
use oar_ocr::core::config::OrtSessionConfig;
use oar_ocr::domain::tasks::TextDetectionConfig;
use oar_ocr::oarocr::{OAROCR, OAROCRBuilder};
use oar_ocr::processors::LimitType;
use serde_yaml_ng::Value;

use super::{Engine, OcrLine, Threads, Timing};

pub struct PpOcr {
    name: String,
    ocr: OAROCR,
}

/// The CTC character list from a PaddleX `inference.yml`.
pub fn dict_from_yml(path: &Path) -> Result<Vec<String>> {
    let v: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(path)?)?;
    let list = v
        .get("PostProcess")
        .and_then(|p| p.get("character_dict"))
        .and_then(|d| d.as_sequence())
        .ok_or_else(|| anyhow!("{}: no PostProcess.character_dict", path.display()))?;
    list.iter()
        .map(|e| match e {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            other => Err(anyhow!("unexpected dict entry {other:?}")),
        })
        .collect()
}

/// DB post-processing thresholds from the detector's `inference.yml`.
pub fn det_params(path: &Path) -> Result<(f32, f32, f32)> {
    let v: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(path)?)?;
    let pp = v
        .get("PostProcess")
        .ok_or_else(|| anyhow!("no PostProcess"))?;
    let f = |k: &str| {
        pp.get(k)
            .and_then(|x| x.as_f64())
            .map(|x| x as f32)
            .ok_or_else(|| anyhow!("no {k}"))
    };
    Ok((f("thresh")?, f("box_thresh")?, f("unclip_ratio")?))
}

impl PpOcr {
    pub fn new(name: &str, det_dir: &Path, rec_dir: &Path, threads: Threads) -> Result<Self> {
        let dict = dict_from_yml(&rec_dir.join("inference.yml"))?;
        let (thresh, box_thresh, unclip) = det_params(&det_dir.join("inference.yml"))?;
        let det_cfg = TextDetectionConfig {
            score_threshold: thresh,
            box_threshold: box_thresh,
            unclip_ratio: unclip,
            max_candidates: 3000,
            // PaddleOCR 3.x pipeline defaults: scale so the short side is at
            // least 64 px (dialogue crops are never downscaled), cap at 4000.
            limit_side_len: Some(64),
            limit_type: Some(LimitType::Min),
            max_side_len: Some(4000),
        };
        let mut b = OAROCRBuilder::new(
            det_dir.join("inference.onnx"),
            rec_dir.join("inference.onnx"),
            PathBuf::new(),
        )
        .character_dict_content(dict.join("\n"))
        .text_detection_config(det_cfg);
        let mut cfg = OrtSessionConfig::new();
        if let Some(n) = threads.intra {
            cfg = cfg.with_intra_threads(n);
        }
        if !threads.spin {
            cfg = cfg.add_config_entry("session.intra_op.allow_spinning", "0");
        }
        if threads.intra.is_some() || !threads.spin {
            b = b.ort_session(cfg);
        }
        let ocr = b.build().with_context(|| format!("building {name}"))?;
        Ok(PpOcr {
            name: name.into(),
            ocr,
        })
    }
}

impl Engine for PpOcr {
    fn name(&self) -> &str {
        &self.name
    }

    fn ocr(&mut self, img: &RgbImage) -> Result<(Vec<OcrLine>, Timing)> {
        let res = self
            .ocr
            .predict(vec![img.clone()])
            .map_err(|e| anyhow!("{e}"))?;
        let mut out = Vec::new();
        for r in res.into_iter().flat_map(|r| r.text_regions) {
            let Some(text) = r.text else { continue };
            let pts = &r.bounding_box.points;
            if pts.is_empty() {
                continue;
            }
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in pts {
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
            out.push(OcrLine {
                text: text.to_string(),
                bbox: [x0, y0, x1, y1],
                conf: r.confidence.unwrap_or(0.0),
            });
        }
        Ok((out, Timing::default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dictionaries must match the recogniser output width (dict + blank + space).
    #[test]
    fn dict_sizes_match_models() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/models");
        let cases = [
            ("PaddlePaddle__PP-OCRv6_tiny_rec_onnx", 6906usize),
            ("PaddlePaddle__PP-OCRv6_small_rec_onnx", 18710),
            ("PaddlePaddle__korean_PP-OCRv5_mobile_rec_onnx", 11947),
        ];
        for (repo, classes) in cases {
            let Ok(mut it) = std::fs::read_dir(root.join(repo)) else {
                eprintln!("models not fetched; skipping");
                return;
            };
            let dir = it.next().unwrap().unwrap().path();
            let dict = dict_from_yml(&dir.join("inference.yml")).unwrap();
            assert_eq!(dict.len() + 2, classes, "{repo}");
        }
    }
}
