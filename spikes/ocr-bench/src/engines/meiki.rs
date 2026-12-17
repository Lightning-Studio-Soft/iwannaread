//! meikiocr: D-FINE line detector plus a recogniser that detects characters.
//! Port of rtr46/meikiocr `meikiocr/ocr.py` at commit 52aa607 (v0.3.5).

use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use image::RgbImage;
use ndarray::Array;
use ort::session::Session;
use ort::value::Tensor;

use super::{Engine, OcrLine, Threads, Timing, ms_since, session};
use crate::imgutil::{crop, resize_bilinear, write_bgr_chw};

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

pub struct Meiki {
    name: String,
    det: Session,
    rec: Session,
    vrec: Session,
    det_w: usize,
    det_h: usize,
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

impl Meiki {
    pub fn new(
        name: &str,
        det_model: &Path,
        rec_dir: &Path,
        threads: Threads,
        det_w: usize,
        det_h: usize,
    ) -> Result<Self> {
        Ok(Meiki {
            name: name.into(),
            det: session(det_model, threads)?,
            rec: session(&rec_dir.join("meiki.text.rec.v0.960x32.onnx"), threads)?,
            vrec: session(
                &rec_dir.join("meiki.text.rec.v0.vertical.32x480.onnx"),
                threads,
            )?,
            det_w,
            det_h,
        })
    }

    fn detect(&mut self, img: &RgbImage) -> Result<Vec<[u32; 4]>> {
        let (w0, h0) = (img.width() as f32, img.height() as f32);
        let scale = (self.det_w as f32 / w0).min(self.det_h as f32 / h0);
        let (rw, rh) = (((w0 * scale) as u32).max(1), ((h0 * scale) as u32).max(1));
        let resized = resize_bilinear(img, rw, rh);
        let mut buf = vec![0f32; 3 * self.det_h * self.det_w];
        write_bgr_chw(&mut buf, self.det_h, self.det_w, &resized);
        let images =
            Tensor::from_array(Array::from_shape_vec((1, 3, self.det_h, self.det_w), buf)?)?;
        // numpy truncates the float target size when casting to int64.
        let size = Tensor::from_array(Array::from_shape_vec(
            (1, 2),
            vec![
                (self.det_w as f32 / scale) as i64,
                (self.det_h as f32 / scale) as i64,
            ],
        )?)?;
        let out = self
            .det
            .run(ort::inputs!["images" => images, "orig_target_sizes" => size])?;
        let boxes = out["boxes"].try_extract_array::<f32>()?;
        let scores = out["scores"].try_extract_array::<f32>()?;
        let mut res = Vec::new();
        for i in 0..scores.shape()[1] {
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
        &mut self,
        img: &RgbImage,
        boxes: &[[u32; 4]],
        idx: &[usize],
        vertical: bool,
        out: &mut [Vec<Cand>],
    ) -> Result<()> {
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
        for (chunk_t, chunk_m) in tensors.chunks(MAX_BATCH).zip(metas.chunks(MAX_BATCH)) {
            let n = chunk_t.len();
            let flat: Vec<f32> = chunk_t.concat();
            let images = Tensor::from_array(Array::from_shape_vec((n, 3, th, tw), flat)?)?;
            let size =
                Tensor::from_array(Array::from_shape_vec((1, 2), vec![tw as i64, th as i64])?)?;
            let sess = if vertical {
                &mut self.vrec
            } else {
                &mut self.rec
            };
            let res = sess.run(ort::inputs!["images" => images, "orig_target_sizes" => size])?;
            let codes = res["char_codes"].try_extract_array::<i32>()?;
            let boxes = res["boxes"].try_extract_array::<f32>()?;
            let scores = res["scores"].try_extract_array::<f32>()?;
            for (b, m) in chunk_m.iter().enumerate() {
                let (cw, ch) = (m.gx1 - m.gx0, m.gy1 - m.gy0);
                for k in 0..scores.shape()[1] {
                    let s = scores[[b, k]];
                    if s < REC_THRESHOLD {
                        continue;
                    }
                    let Some(chr) = char::from_u32(codes[[b, k]] as u32) else {
                        continue;
                    };
                    let (rx1, ry1, rx2, ry2) = (
                        boxes[[b, k, 0]],
                        boxes[[b, k, 1]],
                        boxes[[b, k, 2]],
                        boxes[[b, k, 3]],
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
}

/// Greedy 1-D non-maximum suppression, then sort along the line.
fn nms_text(mut cands: Vec<Cand>) -> String {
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
    let mut text: String = acc.iter().map(|c| c.ch).collect();
    for (wrong, right) in SWAPPED_PAIRS {
        if text.contains(wrong) {
            text = text.replacen(wrong, right, 1);
        }
    }
    text
}

impl Engine for Meiki {
    fn name(&self) -> &str {
        &self.name
    }

    fn ocr(&mut self, img: &RgbImage) -> Result<(Vec<OcrLine>, Timing)> {
        let t0 = Instant::now();
        let boxes = self.detect(img)?;
        let det_ms = ms_since(t0);
        let t1 = Instant::now();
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
            self.recognise(img, &boxes, &hi, false, &mut cands)?;
        }
        if !vi.is_empty() {
            self.recognise(img, &boxes, &vi, true, &mut cands)?;
        }
        let rec_ms = ms_since(t1);
        let lines = boxes
            .iter()
            .zip(cands)
            .map(|(b, c)| {
                let conf = if c.is_empty() {
                    0.0
                } else {
                    c.iter().map(|x| x.conf).sum::<f32>() / c.len() as f32
                };
                OcrLine {
                    text: nms_text(c),
                    bbox: [b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32],
                    conf,
                }
            })
            .filter(|l| !l.text.is_empty())
            .collect();
        Ok((
            lines,
            Timing {
                det_ms: Some(det_ms),
                rec_ms: Some(rec_ms),
            },
        ))
    }
}
