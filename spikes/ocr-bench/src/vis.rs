//! Evidence images: a crop with the engine's detected boxes, and the
//! recognised text listed against the ground truth.

use std::io::BufRead;
use std::path::Path;

use ab_glyph::{FontRef, PxScale, VariableFont};
use anyhow::{Context, Result, anyhow};
use image::{Rgb, RgbImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_hollow_rect_mut, draw_text_mut, text_size};
use imageproc::rect::Rect;

use crate::Record;
use crate::data;

const NOTO_SANS: &str = "nix-noto-cjk-sans/share/fonts/opentype/noto-cjk/NotoSansCJK-VF.otf.ttc";

fn wrap(font: &FontRef, scale: PxScale, text: &str, max: u32) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        let mut t = cur.clone();
        t.push(c);
        if text_size(scale, font, &t).0 > max && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            cur.push(c);
        } else {
            cur = t;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn vis(
    data_dir: &Path,
    results: &Path,
    ids: &[String],
    out_dir: &Path,
    fonts: &Path,
    width: u32,
) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let font_data = std::fs::read(fonts.join(NOTO_SANS))
        .context("caption font (run tools/synth-ocr/scripts/fetch-fonts.sh)")?;
    let mut font = FontRef::try_from_slice_and_index(&font_data, 0).map_err(|e| anyhow!("{e}"))?;
    font.set_variation(b"wght", 400.0);
    let labels = data::load(data_dir)?;
    let f = std::fs::File::open(results)?;
    let recs: Vec<Record> = std::io::BufReader::new(f)
        .lines()
        .skip(1)
        .filter_map(|l| l.ok())
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str::<Record>(&l).map(|mut r| {
                crate::rescore(&mut r);
                r
            })
        })
        .collect::<std::result::Result<_, _>>()?;
    let pad = 10u32;
    let scale = PxScale::from(17.0);
    let line_h = 24u32;
    for id in ids {
        let rec = recs
            .iter()
            .find(|r| &r.id == id)
            .ok_or_else(|| anyhow!("{id} not in {}", results.display()))?;
        let label = labels
            .iter()
            .find(|l| &l.id == id)
            .ok_or_else(|| anyhow!("{id} not in labels"))?;
        let crop = image::open(data_dir.join(&label.file))?.to_rgb8();
        let s = ((width - 2 * pad) as f32 / crop.width() as f32).min(1.0);
        let (cw, ch) = (
            ((crop.width() as f32) * s).round() as u32,
            ((crop.height() as f32) * s).round() as u32,
        );
        let mut crop = if s < 1.0 {
            image::imageops::resize(&crop, cw, ch, image::imageops::FilterType::Triangle)
        } else {
            crop
        };
        // Lines the furigana filter removes (Japanese only) are drawn in orange.
        let kept = if rec.lang == "ja" {
            crate::order::drop_furigana(rec.lines.clone())
        } else {
            rec.lines.clone()
        };
        let is_kept =
            |l: &crate::engines::OcrLine| kept.iter().any(|k| k.bbox == l.bbox && k.text == l.text);
        for l in &rec.lines {
            let [x0, y0, x1, y1] = l.bbox.map(|v| v * s);
            let (c1, c2) = if is_kept(l) {
                (Rgb([0, 255, 0]), Rgb([0, 120, 0]))
            } else {
                (Rgb([255, 150, 0]), Rgb([150, 80, 0]))
            };
            let r = Rect::at(x0.round() as i32, y0.round() as i32).of_size(
                ((x1 - x0).round() as u32).max(1),
                ((y1 - y0).round() as u32).max(1),
            );
            draw_hollow_rect_mut(&mut crop, r, c1);
            let r2 = Rect::at(x0.round() as i32 - 1, y0.round() as i32 - 1).of_size(
                ((x1 - x0).round() as u32 + 2).max(1),
                ((y1 - y0).round() as u32 + 2).max(1),
            );
            draw_hollow_rect_mut(&mut crop, r2, c2);
        }
        let max_text = width - 2 * pad;
        let mut text_rows: Vec<(String, Rgb<u8>)> = Vec::new();
        let head = format!(
            "{} | {} threads={} | {} | {:.1} ms | CER {:.1}% ({}/{})",
            rec.engine,
            id,
            rec.threads,
            label.font.id,
            rec.total_ms,
            rec.score.cer() * 100.0,
            rec.score.edits,
            rec.score.ref_len
        );
        for w in wrap(&font, scale, &head, max_text) {
            text_rows.push((w, Rgb([60, 60, 60])));
        }
        for (i, l) in label.text_with_furigana.split('\n').enumerate() {
            for w in wrap(&font, scale, &format!("GT{}: {l}", i + 1), max_text) {
                text_rows.push((w, Rgb([160, 20, 20])));
            }
        }
        for (i, l) in rec.lines.iter().enumerate() {
            let (tag, col) = if is_kept(l) {
                ("", Rgb([10, 90, 10]))
            } else {
                ("  [dropped by furigana filter]", Rgb([170, 90, 0]))
            };
            for w in wrap(
                &font,
                scale,
                &format!("OCR{}: {}{tag}", i + 1, l.text),
                max_text,
            ) {
                text_rows.push((w, col));
            }
        }
        if rec.lines.is_empty() {
            text_rows.push(("OCR: (nothing detected)".into(), Rgb([10, 90, 10])));
        }
        let h = pad + ch + pad + text_rows.len() as u32 * line_h + pad;
        let text_w = text_rows
            .iter()
            .map(|(t, _)| text_size(scale, &font, t).0)
            .max()
            .unwrap_or(0);
        let width = (cw.max(text_w) + 2 * pad).min(width);
        let mut canvas = RgbImage::from_pixel(width, h, Rgb([250, 250, 250]));
        image::imageops::overlay(&mut canvas, &crop, pad as i64, pad as i64);
        let mut y = pad + ch + pad;
        for (t, c) in &text_rows {
            draw_text_mut(&mut canvas, *c, pad as i32, y as i32, scale, &font, t);
            y += line_h;
        }
        draw_filled_rect_mut(
            &mut canvas,
            Rect::at(0, 0).of_size(width, 2),
            Rgb([200, 200, 200]),
        );
        let name = format!("{}-{}.png", rec.engine, id);
        canvas.save(out_dir.join(&name))?;
        eprintln!("wrote {}", out_dir.join(name).display());
    }
    Ok(())
}
