//! manga-ocr (kha-white/manga-ocr-base, Apache-2.0) via the onnx-community
//! ONNX export: ViT encoder + BERT decoder, reading a whole box at once.
//! It is recognition-only, so it is given the full dialogue-box crop.
//!
//! Decoding is greedy with the model's `no_repeat_ngram_size = 3` rule. The
//! upstream package uses beam search (4 beams); the export has no
//! past-key-value decoder, so every step re-runs the decoder on the full prefix.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use image::RgbImage;
use ndarray::Array;
use ort::session::Session;
use ort::value::Tensor;

use super::{Engine, OcrLine, Threads, Timing, ms_since, session};

const START: i64 = 2; // [CLS], decoder_start_token_id
const EOS: i64 = 3; // [SEP]
const MAX_LEN: usize = 300;
const NO_REPEAT_NGRAM: usize = 3;

pub struct MangaOcr {
    name: String,
    enc: Session,
    dec: Session,
    vocab: Vec<String>,
}

impl MangaOcr {
    pub fn new(name: &str, onnx_dir: &Path, vocab: &Path, threads: Threads) -> Result<Self> {
        let vocab: Vec<String> = std::fs::read_to_string(vocab)
            .with_context(|| vocab.display().to_string())?
            .lines()
            .map(|s| s.to_string())
            .collect();
        Ok(MangaOcr {
            name: name.into(),
            enc: session(&onnx_dir.join("onnx/encoder_model.onnx"), threads)?,
            dec: session(&onnx_dir.join("onnx/decoder_model.onnx"), threads)?,
            vocab,
        })
    }

    fn pixel_values(img: &RgbImage) -> Result<Tensor<f32>> {
        // manga_ocr: PIL convert("L").convert("RGB"), then ViTImageProcessor:
        // bilinear resize to 224x224 (PIL anti-aliases when shrinking), x/255, (x-0.5)/0.5.
        let gray = image::imageops::grayscale(img);
        let r = image::imageops::resize(&gray, 224, 224, image::imageops::FilterType::Triangle);
        let mut buf = vec![0f32; 3 * 224 * 224];
        for (x, y, p) in r.enumerate_pixels() {
            let v = (p.0[0] as f32 / 255.0 - 0.5) / 0.5;
            let i = y as usize * 224 + x as usize;
            buf[i] = v;
            buf[224 * 224 + i] = v;
            buf[2 * 224 * 224 + i] = v;
        }
        Ok(Tensor::from_array(Array::from_shape_vec(
            (1, 3, 224, 224),
            buf,
        )?)?)
    }

    fn decode_tokens(&self, ids: &[i64]) -> String {
        let mut s = String::new();
        for &id in ids {
            let Some(tok) = self.vocab.get(id as usize) else {
                continue;
            };
            if tok.starts_with('[') && tok.ends_with(']') || tok.starts_with("<unused") {
                continue;
            }
            s.push_str(tok.strip_prefix("##").unwrap_or(tok));
        }
        // manga_ocr post_process: drop whitespace, … -> ..., runs of [・.] -> dots.
        let s: String = s.split_whitespace().collect();
        let s = s.replace('…', "...");
        let mut out = String::new();
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '・' || chars[i] == '.' {
                let mut j = i;
                while j < chars.len() && (chars[j] == '・' || chars[j] == '.') {
                    j += 1;
                }
                if j - i >= 2 {
                    out.extend(std::iter::repeat_n('.', j - i));
                } else {
                    out.push(chars[i]);
                }
                i = j;
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }
}

/// Tokens banned at the next step by the no-repeat-n-gram rule.
fn banned(ids: &[i64], n: usize) -> Vec<i64> {
    if ids.len() + 1 < n {
        return Vec::new();
    }
    let prefix = &ids[ids.len() + 1 - n..];
    ids.windows(n)
        .filter(|w| &w[..n - 1] == prefix)
        .map(|w| w[n - 1])
        .collect()
}

impl Engine for MangaOcr {
    fn name(&self) -> &str {
        &self.name
    }

    fn ocr(&mut self, img: &RgbImage) -> Result<(Vec<OcrLine>, Timing)> {
        let t0 = Instant::now();
        let pv = Self::pixel_values(img)?;
        let hidden = {
            let enc = self.enc.run(ort::inputs!["pixel_values" => pv])?;
            enc["last_hidden_state"]
                .try_extract_array::<f32>()?
                .to_owned()
        };
        let enc_ms = ms_since(t0);
        let t1 = Instant::now();
        let hidden = Tensor::from_array(hidden)?;
        let mut ids: Vec<i64> = vec![START];
        while ids.len() < MAX_LEN {
            let input = Tensor::from_array(Array::from_shape_vec((1, ids.len()), ids.clone())?)?;
            let out = self
                .dec
                .run(ort::inputs!["input_ids" => input, "encoder_hidden_states" => &hidden])?;
            let logits = out["logits"].try_extract_array::<f32>()?;
            let last = ids.len() - 1;
            let ban = banned(&ids, NO_REPEAT_NGRAM);
            let mut best = (f32::MIN, 0i64);
            for v in 0..logits.shape()[2] {
                let l = logits[[0, last, v]];
                if l > best.0 && !ban.contains(&(v as i64)) {
                    best = (l, v as i64);
                }
            }
            if best.1 == EOS {
                break;
            }
            ids.push(best.1);
        }
        let text = self.decode_tokens(&ids[1..]);
        let dec_ms = ms_since(t1);
        let line = OcrLine {
            text,
            bbox: [0.0, 0.0, img.width() as f32, img.height() as f32],
            conf: 1.0,
        };
        Ok((
            vec![line],
            Timing {
                det_ms: Some(enc_ms),
                rec_ms: Some(dec_ms),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_repeat_ngram_bans_completion() {
        // ... a b c ... a b -> c is banned.
        assert_eq!(banned(&[1, 7, 8, 9, 5, 7, 8], 3), vec![9]);
        assert!(banned(&[1, 2], 3).is_empty());
    }
}
