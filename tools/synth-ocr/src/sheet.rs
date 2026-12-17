//! Contact sheets: samples with their labelled line boxes (red), furigana
//! boxes (blue) and ground-truth text drawn underneath, for human review.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use tiny_skia::{IntSize, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

use crate::fonts::FontSet;
use crate::layout::{self, Unit};
use crate::sample::Label;

fn stroke_box(pix: &mut Pixmap, b: [f32; 4], s: f32, ox: f32, oy: f32, rgb: [u8; 3]) {
    if let Some(r) = Rect::from_ltrb(ox + b[0] * s, oy + b[1] * s, ox + b[2] * s, oy + b[3] * s) {
        let p = PathBuilder::from_rect(r);
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 230);
        pix.stroke_path(
            &p,
            &paint,
            &Stroke {
                width: 1.5,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );
    }
}

fn caption_lines(face: &rustybuzz::Face, text: &str, px: f32, max: f32) -> Vec<String> {
    let units: Vec<Unit> = text
        .chars()
        .map(|c| Unit {
            text: c.to_string(),
            ruby: None,
            is_space: false,
        })
        .collect();
    let measure = |s: &str| layout::shape(face, s, px, false).advance;
    layout::wrap(&units, max, &measure)
        .iter()
        .map(|l| l.iter().map(|u| u.text.as_str()).collect())
        .collect()
}

pub fn contact_sheet(
    fonts: &FontSet,
    dir: &Path,
    labels: &[Label],
    ids: &[String],
    out: &Path,
    width: u32,
) -> Result<()> {
    let cap_px = 15.0f32;
    let pad = 10.0f32;
    let mut rows = Vec::new();
    for id in ids {
        let l = labels
            .iter()
            .find(|l| &l.id == id)
            .ok_or_else(|| anyhow!("no sample {id}"))?;
        let img = image::open(dir.join(&l.file))
            .with_context(|| format!("opening {}", l.file))?
            .to_rgb8();
        let s = ((width as f32 - 2.0 * pad) / img.width() as f32).min(1.0);
        let (w, h) = (
            ((img.width() as f32) * s).round() as u32,
            ((img.height() as f32) * s).round() as u32,
        );
        let img = if s < 1.0 {
            image::imageops::resize(
                &img,
                w.max(1),
                h.max(1),
                image::imageops::FilterType::Triangle,
            )
        } else {
            img
        };
        let font_id = if l.lang == "ko" {
            "noto-sans-cjk-kr-400"
        } else {
            "noto-sans-cjk-jp-400"
        };
        rows.push((l, img, s, font_id));
    }
    let mut caps = Vec::new();
    let mut total_h = pad;
    for (l, img, _, font_id) in &rows {
        let f = fonts
            .by_id(font_id)
            .ok_or_else(|| anyhow!("caption font missing"))?;
        let face = f.face()?;
        let head = format!(
            "{}  seed={}  font={} {}px  {}x{}",
            l.id, l.seed, l.font.id, l.font_px, l.width, l.height
        );
        let mut lines = caption_lines(&face, &head, cap_px, width as f32 - 2.0 * pad);
        let gt = l.text_with_furigana.replace('\n', " ⏎ ");
        lines.extend(caption_lines(
            &face,
            &format!("GT: {gt}"),
            cap_px,
            width as f32 - 2.0 * pad,
        ));
        total_h += img.height() as f32 + 6.0 + lines.len() as f32 * cap_px * 1.4 + pad;
        caps.push(lines);
    }
    let mut pix =
        Pixmap::new(width, total_h.ceil() as u32).ok_or_else(|| anyhow!("bad sheet size"))?;
    pix.fill(tiny_skia::Color::from_rgba8(250, 250, 250, 255));
    let mut y = pad;
    for ((l, img, s, font_id), lines) in rows.iter().zip(&caps) {
        let rgba: Vec<u8> = img
            .pixels()
            .flat_map(|p| [p.0[0], p.0[1], p.0[2], 255])
            .collect();
        let size =
            IntSize::from_wh(img.width(), img.height()).ok_or_else(|| anyhow!("empty image"))?;
        let sp = Pixmap::from_vec(rgba, size).ok_or_else(|| anyhow!("pixmap"))?;
        pix.draw_pixmap(
            pad as i32,
            y as i32,
            sp.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        for line in &l.lines {
            stroke_box(&mut pix, line.bbox, *s, pad, y.floor(), [230, 30, 30]);
        }
        for r in &l.ruby {
            stroke_box(&mut pix, r.reading_bbox, *s, pad, y.floor(), [30, 80, 230]);
        }
        y += img.height() as f32 + 6.0;
        let f = fonts
            .by_id(font_id)
            .ok_or_else(|| anyhow!("caption font missing"))?;
        let face = f.face()?;
        for text in lines {
            let run = layout::shape(&face, text, cap_px, false);
            let base = y + cap_px;
            if let (Some(p), _) = layout::run_path(&face, &run, pad, base, false, None) {
                let mut paint = Paint::default();
                paint.set_color_rgba8(20, 20, 20, 255);
                pix.fill_path(
                    &p,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            y += cap_px * 1.4;
        }
        y += pad;
    }
    pix.save_png(out)
        .with_context(|| format!("writing {}", out.display()))?;
    Ok(())
}
