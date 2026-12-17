//! meikiocr: a D-FINE line detector plus recognisers that detect characters,
//! tuned on Japanese game text.
//!
//! A Rust port of `meikiocr/ocr.py` at rtr46/meikiocr commit `52aa607`
//! (v0.3.5, Apache-2.0 code), the same port S2 measured. It keeps BGR input,
//! top-left letterboxing, the 960×32 horizontal and 32×480 vertical
//! recognisers with 64 px-overlap splitting of tall columns, 1-D NMS at 0.3
//! overlap and the swapped-pair fix.
//!
//! **Licence:** the model weights (`rtr46/meiki.text.detect.v0`,
//! `rtr46/meiki.txt.recognition.v0`) are **LGPL-3.0**. They may be
//! redistributed, but bundling them carries LGPL obligations (ship the
//! licence text, let users replace the model), so this engine sits behind
//! the `meiki` cargo feature and nothing downloads its weights by default.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use iwr_core::Rect;
use ndarray::Array;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;

use super::{EngineOptions, ms_since, require_file};
use crate::{ImageView, OcrEngine, OcrError, OcrHints, OcrLine, PixelRect, TextBox};

const REC_W: usize = 960;
const REC_H: usize = 32;
const VREC_W: usize = 32;
const VREC_H: usize = 480;
const VREC_MAX_CONTENT_H: f32 = 420.0;
const VREC_OVERLAP: f32 = 64.0;
const OVERLAP_THRESHOLD: f32 = 0.3;
const DET_THRESHOLD: f32 = 0.5;
const REC_THRESHOLD: f32 = 0.1;
const MAX_BATCH: usize = 8;

/// Character pairs the recogniser emits in reverse order.
const SWAPPED_PAIRS: &[(&str, &str)] = &[
    ("儡傀", "傀儡"),
    ("談冗", "冗談"),
    ("汰淘", "淘汰"),
    ("沱滂", "滂沱"),
    ("攣痙", "痙攣"),
    ("酊酩", "酩酊"),
    ("麭麺", "麺麭"),
    ("哭慟", "慟哭"),
];

/// Model files for [`MeikiOcr`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeikiPaths {
    /// `meiki.text.detect.v0.1.960x544.onnx` (S2's choice) or the faster
    /// `…320x192.onnx`. The input size is read from the model.
    pub detector: PathBuf,
    /// `meiki.text.rec.v0.960x32.onnx`.
    pub recognizer: PathBuf,
    /// `meiki.text.rec.v0.vertical.32x480.onnx`.
    pub vertical_recognizer: PathBuf,
}

impl MeikiPaths {
    /// The files in a model cache laid out as `<root>/<owner>__<repo>/<revision>/`
    /// ([`super::cached_repo_dir`]). `detector_size` is `"960x544"` (S2's
    /// choice) or `"320x192"`.
    pub fn from_cache(root: &std::path::Path, detector_size: &str) -> Result<Self, OcrError> {
        let det = super::cached_repo_dir(root, "rtr46/meiki.text.detect.v0")?;
        let rec = super::cached_repo_dir(root, "rtr46/meiki.txt.recognition.v0")?;
        Ok(Self {
            detector: det.join(format!("meiki.text.detect.v0.1.{detector_size}.onnx")),
            recognizer: rec.join("meiki.text.rec.v0.960x32.onnx"),
            vertical_recognizer: rec.join("meiki.text.rec.v0.vertical.32x480.onnx"),
        })
    }
}

/// meikiocr detection and recognition. Japanese only; its recogniser has no
/// space class, so English loses its spaces.
pub struct MeikiOcr {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    vrec: Mutex<Session>,
    det_w: usize,
    det_h: usize,
    load_ms: f64,
}

impl std::fmt::Debug for MeikiOcr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeikiOcr")
            .field("detector_input", &(self.det_w, self.det_h))
            .finish_non_exhaustive()
    }
}

struct Cand {
    ch: char,
    conf: f32,
    interval: (f32, f32),
}

struct SegMeta {
    line: usize,
    /// Global crop box of the segment.
    gx0: f32,
    gy0: f32,
    gx1: f32,
    gy1: f32,
    eff_w: f32,
    eff_h: f32,
}

fn ort_err(stage: &'static str) -> impl Fn(ort::Error) -> OcrError {
    move |e| OcrError::Engine(format!("{stage}: {e}"))
}

fn session(path: &std::path::Path, options: &EngineOptions) -> Result<Session, OcrError> {
    require_file(path)?;
    let load = |e: ort::Error| OcrError::ModelLoad {
        path: path.display().to_string(),
        message: e.to_string(),
    };
    let mut b = Session::builder()
        .map_err(load)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| load(e.into()))?
        .with_intra_threads(options.threads())
        .map_err(|e| load(e.into()))?;
    if !options.allow_spinning {
        b = b
            .with_intra_op_spinning(false)
            .map_err(|e| load(e.into()))?;
    }
    b.commit_from_file(path).map_err(load)
}

fn lock(m: &Mutex<Session>) -> std::sync::MutexGuard<'_, Session> {
    // A panic while holding the lock leaves the session usable.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Bilinear resize with OpenCV's `INTER_LINEAR` sampling (half-pixel centres,
/// no anti-aliasing), so preprocessing matches the Python reference.
fn resize_bilinear(src: &image::RgbImage, w: u32, h: u32) -> image::RgbImage {
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let (fx, fy) = (sw / w as f32, sh / h as f32);
    let mut out = image::RgbImage::new(w, h);
    let raw = src.as_raw();
    let stride = src.width() as usize * 3;
    let maxx = src.width() as i64 - 1;
    let maxy = src.height() as i64 - 1;
    for y in 0..h {
        let syf = ((y as f32 + 0.5) * fy - 0.5).max(0.0);
        let y0 = (syf.floor() as i64).min(maxy);
        let y1 = (y0 + 1).min(maxy);
        let wy = syf - y0 as f32;
        for x in 0..w {
            let sxf = ((x as f32 + 0.5) * fx - 0.5).max(0.0);
            let x0 = (sxf.floor() as i64).min(maxx);
            let x1 = (x0 + 1).min(maxx);
            let wx = sxf - x0 as f32;
            let p =
                |xx: i64, yy: i64, c: usize| raw[yy as usize * stride + xx as usize * 3 + c] as f32;
            let mut px = [0u8; 3];
            for (c, v) in px.iter_mut().enumerate() {
                let top = p(x0, y0, c) * (1.0 - wx) + p(x1, y0, c) * wx;
                let bot = p(x0, y1, c) * (1.0 - wx) + p(x1, y1, c) * wx;
                *v = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(x, y, image::Rgb(px));
        }
    }
    out
}

fn crop(img: &image::RgbImage, x0: u32, y0: u32, x1: u32, y1: u32) -> Option<image::RgbImage> {
    let x1 = x1.min(img.width());
    let y1 = y1.min(img.height());
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image())
}

/// Write an image into a CHW float buffer of size (3, th, tw) at the
/// top-left, as BGR scaled to `[0, 1]` (meikiocr feeds OpenCV BGR images).
fn write_bgr_chw(dst: &mut [f32], th: usize, tw: usize, img: &image::RgbImage) {
    let plane = th * tw;
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as usize, y as usize);
        if x >= tw || y >= th {
            continue;
        }
        let i = y * tw + x;
        dst[i] = p.0[2] as f32 / 255.0;
        dst[plane + i] = p.0[1] as f32 / 255.0;
        dst[2 * plane + i] = p.0[0] as f32 / 255.0;
    }
}

/// Greedy 1-D non-maximum suppression, then sort along the line.
fn nms_text(mut cands: Vec<Cand>) -> (String, f32) {
    cands.sort_by(|a, b| b.conf.total_cmp(&a.conf));
    let mut acc: Vec<Cand> = Vec::new();
    for c in cands {
        let (c1, c2) = c.interval;
        let lc = c2 - c1 + 1e-6;
        let overlap = acc.iter().any(|a| {
            let (a1, a2) = a.interval;
            if c1 >= a2 || a1 >= c2 {
                return false;
            }
            let inter = (c2.min(a2) - c1.max(a1)).max(0.0);
            inter / lc.min(a2 - a1 + 1e-6) > OVERLAP_THRESHOLD
        });
        if !overlap {
            acc.push(c);
        }
    }
    acc.sort_by(|a, b| a.interval.0.total_cmp(&b.interval.0));
    let conf = if acc.is_empty() {
        0.0
    } else {
        acc.iter().map(|c| c.conf).sum::<f32>() / acc.len() as f32
    };
    let mut text: String = acc.iter().map(|c| c.ch).collect();
    for (wrong, right) in SWAPPED_PAIRS {
        if text.contains(wrong) {
            text = text.replacen(wrong, right, 1);
        }
    }
    (text, conf)
}

impl MeikiOcr {
    pub fn new(paths: &MeikiPaths, options: &EngineOptions) -> Result<Self, OcrError> {
        let t0 = Instant::now();
        let det = session(&paths.detector, options)?;
        let rec = session(&paths.recognizer, options)?;
        let vrec = session(&paths.vertical_recognizer, options)?;
        // images: [1, 3, H, W]
        let shape = det
            .inputs()
            .iter()
            .find(|i| i.name() == "images")
            .and_then(|i| i.dtype().tensor_shape())
            .map(|s| s.iter().copied().collect::<Vec<i64>>())
            .unwrap_or_default();
        let (det_h, det_w) = match shape.as_slice() {
            [_, 3, h, w] if *h > 0 && *w > 0 => (*h as usize, *w as usize),
            other => {
                return Err(OcrError::ModelLoad {
                    path: paths.detector.display().to_string(),
                    message: format!("expected a fixed [1, 3, H, W] `images` input, got {other:?}"),
                });
            }
        };
        Ok(Self {
            det: Mutex::new(det),
            rec: Mutex::new(rec),
            vrec: Mutex::new(vrec),
            det_w,
            det_h,
            load_ms: ms_since(t0),
        })
    }

    /// Detector input size, `(width, height)`.
    pub fn detector_input(&self) -> (usize, usize) {
        (self.det_w, self.det_h)
    }

    pub fn load_ms(&self) -> f64 {
        self.load_ms
    }

    fn detect_rgb(&self, img: &image::RgbImage) -> Result<Vec<[u32; 4]>, OcrError> {
        let _span = tracing::info_span!(iwr_core::spans::OCR_DETECT).entered();
        let (w0, h0) = (img.width() as f32, img.height() as f32);
        let scale = (self.det_w as f32 / w0).min(self.det_h as f32 / h0);
        let (rw, rh) = (((w0 * scale) as u32).max(1), ((h0 * scale) as u32).max(1));
        let resized = resize_bilinear(img, rw, rh);
        let mut buf = vec![0f32; 3 * self.det_h * self.det_w];
        write_bgr_chw(&mut buf, self.det_h, self.det_w, &resized);
        let shape_err = |e: ndarray::ShapeError| OcrError::Engine(format!("detection input: {e}"));
        let images = Tensor::from_array(
            Array::from_shape_vec((1, 3, self.det_h, self.det_w), buf).map_err(shape_err)?,
        )
        .map_err(ort_err("detection input"))?;
        // numpy truncates the float target size when casting to int64.
        let size = Tensor::from_array(
            Array::from_shape_vec(
                (1, 2),
                vec![
                    (self.det_w as f32 / scale) as i64,
                    (self.det_h as f32 / scale) as i64,
                ],
            )
            .map_err(shape_err)?,
        )
        .map_err(ort_err("detection input"))?;
        let mut det = lock(&self.det);
        let out = det
            .run(ort::inputs!["images" => images, "orig_target_sizes" => size])
            .map_err(ort_err("detection"))?;
        let boxes = out["boxes"]
            .try_extract_array::<f32>()
            .map_err(ort_err("detection output"))?;
        let scores = out["scores"]
            .try_extract_array::<f32>()
            .map_err(ort_err("detection output"))?;
        let mut res = Vec::new();
        let n = scores.shape().get(1).copied().unwrap_or(0);
        for i in 0..n {
            if scores[[0, i]] > DET_THRESHOLD {
                let c = |v: f32, m: f32| v.clamp(0.0, m) as u32;
                res.push([
                    c(boxes[[0, i, 0]], w0),
                    c(boxes[[0, i, 1]], h0),
                    c(boxes[[0, i, 2]], w0),
                    c(boxes[[0, i, 3]], h0),
                ]);
            }
        }
        res.sort_by_key(|b| b[1]);
        Ok(res)
    }

    fn recognise(
        &self,
        img: &image::RgbImage,
        boxes: &[[u32; 4]],
        idx: &[usize],
        vertical: bool,
        out: &mut [Vec<Cand>],
    ) -> Result<(), OcrError> {
        let (th, tw) = if vertical {
            (VREC_H, VREC_W)
        } else {
            (REC_H, REC_W)
        };
        let mut tensors: Vec<Vec<f32>> = Vec::new();
        let mut metas: Vec<SegMeta> = Vec::new();
        for &i in idx {
            let [x1, y1, x2, y2] = boxes[i];
            let Some(c) = crop(img, x1, y1, x2, y2) else {
                continue;
            };
            let (w, h) = (c.width() as f32, c.height() as f32);
            if !vertical {
                let mut new_h = REC_H as f32;
                let scale = new_h / h;
                let mut new_w = (w * scale).round();
                if new_w > REC_W as f32 {
                    let sw = REC_W as f32 / new_w;
                    new_w = REC_W as f32;
                    new_h = (new_h * sw).round();
                }
                let r = resize_bilinear(&c, (new_w as u32).max(1), (new_h as u32).max(1));
                let mut buf = vec![0f32; 3 * th * tw];
                write_bgr_chw(&mut buf, th, tw, &r);
                tensors.push(buf);
                metas.push(SegMeta {
                    line: i,
                    gx0: x1 as f32,
                    gy0: y1 as f32,
                    gx1: x2 as f32,
                    gy1: y2 as f32,
                    eff_w: new_w,
                    eff_h: new_h,
                });
            } else {
                let scale = VREC_W as f32 / w;
                let full = h * scale;
                let (max_h, starts, seg_h): (f32, Vec<f32>, f32) = if full > VREC_H as f32 {
                    let seg_h = VREC_MAX_CONTENT_H / scale;
                    let stride = (VREC_MAX_CONTENT_H - VREC_OVERLAP) / scale;
                    let mut starts = Vec::new();
                    let mut cy = y1 as f32;
                    while cy + seg_h < y2 as f32 {
                        starts.push(cy);
                        cy += stride;
                    }
                    let last = y2 as f32 - seg_h;
                    if starts.last().is_none_or(|s| last > s + 1.0) {
                        starts.push(last);
                    }
                    (VREC_MAX_CONTENT_H, starts, seg_h)
                } else {
                    (VREC_H as f32, vec![y1 as f32], (y2 - y1) as f32)
                };
                for sy in starts {
                    let sy1 = sy.round() as u32;
                    let sy2 = ((sy + seg_h).round() as u32).min(y2);
                    let Some(seg) = crop(img, x1, sy1, x2, sy2) else {
                        continue;
                    };
                    let new_h = (seg.height() as f32 * scale).round().min(max_h).max(1.0);
                    let r = resize_bilinear(&seg, VREC_W as u32, new_h as u32);
                    let mut buf = vec![0f32; 3 * th * tw];
                    write_bgr_chw(&mut buf, th, tw, &r);
                    tensors.push(buf);
                    metas.push(SegMeta {
                        line: i,
                        gx0: x1 as f32,
                        gy0: sy1 as f32,
                        gx1: x2 as f32,
                        gy1: sy2 as f32,
                        eff_w: VREC_W as f32,
                        eff_h: new_h,
                    });
                }
            }
        }
        let shape_err =
            |e: ndarray::ShapeError| OcrError::Engine(format!("recognition input: {e}"));
        for (chunk_t, chunk_m) in tensors.chunks(MAX_BATCH).zip(metas.chunks(MAX_BATCH)) {
            let n = chunk_t.len();
            let flat: Vec<f32> = chunk_t.concat();
            let images =
                Tensor::from_array(Array::from_shape_vec((n, 3, th, tw), flat).map_err(shape_err)?)
                    .map_err(ort_err("recognition input"))?;
            let size = Tensor::from_array(
                Array::from_shape_vec((1, 2), vec![tw as i64, th as i64]).map_err(shape_err)?,
            )
            .map_err(ort_err("recognition input"))?;
            let mut sess = lock(if vertical { &self.vrec } else { &self.rec });
            let res = sess
                .run(ort::inputs!["images" => images, "orig_target_sizes" => size])
                .map_err(ort_err("recognition"))?;
            let codes = res["char_codes"]
                .try_extract_array::<i32>()
                .map_err(ort_err("recognition output"))?;
            let rboxes = res["boxes"]
                .try_extract_array::<f32>()
                .map_err(ort_err("recognition output"))?;
            let scores = res["scores"]
                .try_extract_array::<f32>()
                .map_err(ort_err("recognition output"))?;
            let k_max = scores.shape().get(1).copied().unwrap_or(0);
            for (b, m) in chunk_m.iter().enumerate() {
                let (cw, ch) = (m.gx1 - m.gx0, m.gy1 - m.gy0);
                for k in 0..k_max {
                    let s = scores[[b, k]];
                    if s < REC_THRESHOLD {
                        continue;
                    }
                    let Some(chr) = char::from_u32(codes[[b, k]] as u32) else {
                        continue;
                    };
                    let (rx1, ry1, rx2, ry2) = (
                        rboxes[[b, k, 0]],
                        rboxes[[b, k, 1]],
                        rboxes[[b, k, 2]],
                        rboxes[[b, k, 3]],
                    );
                    if !vertical {
                        if rx1 >= m.eff_w {
                            continue;
                        }
                        let (rx1, rx2) = (rx1.min(m.eff_w), rx2.min(m.eff_w));
                        let gx1 = m.gx0 + ((rx1 / m.eff_w) * cw).trunc();
                        let gx2 = m.gx0 + ((rx2 / m.eff_w) * cw).trunc();
                        out[m.line].push(Cand {
                            ch: chr,
                            conf: s,
                            interval: (gx1, gx2),
                        });
                    } else {
                        if ry1 >= m.eff_h {
                            continue;
                        }
                        let (ry1, ry2) = (ry1.min(m.eff_h), ry2.min(m.eff_h));
                        let gy1 = m.gy0 + ((ry1 / m.eff_h) * ch).trunc();
                        let gy2 = m.gy0 + ((ry2 / m.eff_h) * ch).trunc();
                        if gy2 <= gy1 {
                            continue;
                        }
                        out[m.line].push(Cand {
                            ch: chr,
                            conf: s,
                            interval: (gy1, gy2),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn recognize_pixel_boxes(
        &self,
        img: &image::RgbImage,
        boxes: &[[u32; 4]],
    ) -> Result<Vec<OcrLine>, OcrError> {
        let _span =
            tracing::info_span!(iwr_core::spans::OCR_RECOGNIZE, boxes = boxes.len()).entered();
        let mut cands: Vec<Vec<Cand>> = (0..boxes.len()).map(|_| Vec::new()).collect();
        let (mut hi, mut vi) = (Vec::new(), Vec::new());
        for (i, b) in boxes.iter().enumerate() {
            let (w, h) = (b[2] as i64 - b[0] as i64, b[3] as i64 - b[1] as i64);
            if w <= 0 || h <= 0 {
                continue;
            }
            if h > w { vi.push(i) } else { hi.push(i) }
        }
        if !hi.is_empty() {
            self.recognise(img, boxes, &hi, false, &mut cands)?;
        }
        if !vi.is_empty() {
            self.recognise(img, boxes, &vi, true, &mut cands)?;
        }
        Ok(boxes
            .iter()
            .zip(cands)
            .map(|(b, c)| {
                let (text, confidence) = nms_text(c);
                let bbox = Rect::new(
                    b[0] as f32,
                    b[1] as f32,
                    (b[2] - b[0]) as f32,
                    (b[3] - b[1]) as f32,
                );
                OcrLine {
                    text,
                    confidence,
                    bbox,
                    // meikiocr routes boxes taller than wide to its vertical recogniser.
                    vertical: b[3] - b[1] > b[2] - b[0],
                }
            })
            .collect())
    }
}

fn to_pixel_box(b: &TextBox, w: u32, h: u32) -> [u32; 4] {
    match PixelRect::from_rect(&b.bbox, w, h) {
        Some(r) => [r.x, r.y, r.right(), r.bottom()],
        None => [0, 0, 0, 0],
    }
}

impl OcrEngine for MeikiOcr {
    fn id(&self) -> &'static str {
        "meikiocr"
    }

    fn detect(&self, image: ImageView<'_>, _hints: &OcrHints) -> Result<Vec<TextBox>, OcrError> {
        let rgb = image.to_rgb_image()?;
        Ok(self
            .detect_rgb(&rgb)?
            .into_iter()
            .map(|b| {
                let mut t = TextBox::from_rect(Rect::new(
                    b[0] as f32,
                    b[1] as f32,
                    b[2].saturating_sub(b[0]) as f32,
                    b[3].saturating_sub(b[1]) as f32,
                ));
                t.score = DET_THRESHOLD;
                t
            })
            .collect())
    }

    fn recognize_boxes(
        &self,
        image: ImageView<'_>,
        boxes: &[TextBox],
        _hints: &OcrHints,
    ) -> Result<Vec<OcrLine>, OcrError> {
        let rgb = image.to_rgb_image()?;
        let pboxes: Vec<[u32; 4]> = boxes
            .iter()
            .map(|b| to_pixel_box(b, rgb.width(), rgb.height()))
            .collect();
        let mut lines = self.recognize_pixel_boxes(&rgb, &pboxes)?;
        // Keep the caller's boxes (same order, one line per box).
        for (l, b) in lines.iter_mut().zip(boxes) {
            l.bbox = b.bbox;
        }
        Ok(lines)
    }

    fn recognize(&self, image: ImageView<'_>, _hints: &OcrHints) -> Result<Vec<OcrLine>, OcrError> {
        let rgb = image.to_rgb_image()?;
        let boxes = self.detect_rgb(&rgb)?;
        let lines = self.recognize_pixel_boxes(&rgb, &boxes)?;
        Ok(crate::fusion::reading_order(
            lines.into_iter().filter(|l| !l.text.is_empty()).collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_resize_keeps_pixels() {
        let mut img = image::RgbImage::new(3, 2);
        img.put_pixel(1, 1, image::Rgb([10, 20, 30]));
        let r = resize_bilinear(&img, 3, 2);
        assert_eq!(r.get_pixel(1, 1).0, [10, 20, 30]);
    }

    #[test]
    fn bgr_order() {
        let mut img = image::RgbImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgb([255, 0, 51]));
        let mut buf = vec![0f32; 3];
        write_bgr_chw(&mut buf, 1, 1, &img);
        assert!((buf[0] - 0.2).abs() < 1e-6 && buf[1] == 0.0 && buf[2] == 1.0);
    }

    #[test]
    fn nms_keeps_best_of_overlapping_candidates_and_fixes_swaps() {
        let c = |ch, conf, a, b| Cand {
            ch,
            conf,
            interval: (a, b),
        };
        let (text, conf) = nms_text(vec![
            c('冗', 0.9, 20.0, 30.0),
            c('談', 0.8, 0.0, 10.0),
            c('X', 0.2, 1.0, 9.0),
        ]);
        assert_eq!(text, "冗談");
        assert!((conf - 0.85).abs() < 1e-6);
    }
}
