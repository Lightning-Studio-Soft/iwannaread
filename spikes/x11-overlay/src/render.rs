//! CPU rendering of the overlay panel: a translucent dark rounded panel with
//! white, black-outlined text (Japanese and English), drawn with tiny-skia from
//! ab_glyph glyph outlines. Output is premultiplied RGBA, the format tiny-skia
//! uses and the format an ARGB32 X11 window expects (after a byte swizzle).

use ab_glyph::{Font, FontVec, OutlineCurve, ScaleFont, VariableFont};
use anyhow::{Context, Result, bail};
use tiny_skia::{Color, FillRule, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// Default font: Noto Sans CJK (SIL OFL 1.1) from nixpkgs, linked into .cache/fonts.
pub const DEFAULT_FONT: &str =
    ".cache/fonts/nix-noto-cjk-sans/share/fonts/opentype/noto-cjk/NotoSansCJK-VF.otf.ttc";

/// Panel size in logical pixels. The physical size is this times the scale.
pub const PANEL_W: f32 = 760.0;
pub const PANEL_H: f32 = 196.0;

pub const JA_TEXT: &str = "この先は危険だ。引き返せ！";
pub const EN_TEXT: &str = "It's dangerous ahead. Turn back!";

pub struct Fonts {
    pub font: FontVec,
    pub family: String,
    pub weight: Option<f32>,
}

pub fn load_font(path: &str, index: u32, weight: f32) -> Result<Fonts> {
    let data = std::fs::read(path).with_context(|| format!("reading font {path}"))?;
    let family = family_name(&data, index).unwrap_or_else(|| "unknown".into());
    let mut font = FontVec::try_from_vec_and_index(data, index)
        .map_err(|e| anyhow::anyhow!("parsing font {path}#{index}: {e}"))?;
    let weight = font.set_variation(b"wght", weight).then_some(weight);
    if font.glyph_id('危').0 == 0 {
        bail!("font {path}#{index} ({family}) has no glyph for 危");
    }
    Ok(Fonts {
        font,
        family,
        weight,
    })
}

/// Family name (nameID 1, Windows platform) of face `index`, read straight from
/// the `name` table because ab_glyph does not expose names.
fn family_name(data: &[u8], index: u32) -> Option<String> {
    let rd16 =
        |o: usize| -> Option<u16> { Some(u16::from_be_bytes([*data.get(o)?, *data.get(o + 1)?])) };
    let rd32 = |o: usize| -> Option<u32> {
        Some(u32::from_be_bytes([
            *data.get(o)?,
            *data.get(o + 1)?,
            *data.get(o + 2)?,
            *data.get(o + 3)?,
        ]))
    };
    let mut off = 0usize;
    if data.get(0..4)? == b"ttcf" {
        off = rd32(12 + 4 * index as usize)? as usize;
    }
    let num_tables = rd16(off + 4)? as usize;
    let mut name_off = None;
    for i in 0..num_tables {
        let rec = off + 12 + 16 * i;
        if data.get(rec..rec + 4)? == b"name" {
            name_off = Some(rd32(rec + 8)? as usize);
        }
    }
    let n = name_off?;
    let count = rd16(n + 2)? as usize;
    let strings = n + rd16(n + 4)? as usize;
    for i in 0..count {
        let r = n + 6 + 12 * i;
        let (platform, name_id) = (rd16(r)?, rd16(r + 6)?);
        if platform == 3 && name_id == 1 {
            let (len, so) = (rd16(r + 8)? as usize, rd16(r + 10)? as usize);
            let bytes = data.get(strings + so..strings + so + len)?;
            let units: Vec<u16> = bytes
                .chunks(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16(&units).ok();
        }
    }
    None
}

/// Builds the path of `text` with its baseline starting at (x, y), in pixels.
fn text_path(font: &FontVec, text: &str, px: f32, x: f32, y: f32) -> Option<tiny_skia::Path> {
    let scaled = font.as_scaled(px);
    let (sx, sy) = (scaled.h_scale_factor(), scaled.v_scale_factor());
    let mut pb = PathBuilder::new();
    let mut pen = x;
    let mut prev = None;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        if let Some(p) = prev {
            pen += scaled.kern(p, id);
        }
        if let Some(outline) = font.outline(id) {
            let map = |p: ab_glyph::Point| (pen + p.x * sx, y - p.y * sy);
            let mut last: Option<(f32, f32)> = None;
            for curve in &outline.curves {
                let start = match curve {
                    OutlineCurve::Line(a, _)
                    | OutlineCurve::Quad(a, _, _)
                    | OutlineCurve::Cubic(a, _, _, _) => map(*a),
                };
                if last.is_none_or(|l| (l.0 - start.0).abs() > 1e-4 || (l.1 - start.1).abs() > 1e-4)
                {
                    if last.is_some() {
                        pb.close();
                    }
                    pb.move_to(start.0, start.1);
                }
                let end = match curve {
                    OutlineCurve::Line(_, b) => {
                        let b = map(*b);
                        pb.line_to(b.0, b.1);
                        b
                    }
                    OutlineCurve::Quad(_, c, b) => {
                        let (c, b) = (map(*c), map(*b));
                        pb.quad_to(c.0, c.1, b.0, b.1);
                        b
                    }
                    OutlineCurve::Cubic(_, c1, c2, b) => {
                        let (c1, c2, b) = (map(*c1), map(*c2), map(*b));
                        pb.cubic_to(c1.0, c1.1, c2.0, c2.1, b.0, b.1);
                        b
                    }
                };
                last = Some(end);
            }
            if last.is_some() {
                pb.close();
            }
        }
        pen += scaled.h_advance(id);
        prev = Some(id);
    }
    pb.finish()
}

fn paint(r: u8, g: u8, b: u8, a: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(r, g, b, a));
    p.anti_alias = true;
    p
}

/// Draws outlined text: a black stroke under a white fill.
fn outlined_text(
    pm: &mut Pixmap,
    font: &FontVec,
    text: &str,
    px: f32,
    x: f32,
    y: f32,
    outline: f32,
) {
    if let Some(path) = text_path(font, text, px, x, y) {
        let stroke = Stroke {
            width: outline * 2.0,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(
            &path,
            &paint(0, 0, 0, 255),
            &stroke,
            Transform::identity(),
            None,
        );
        pm.fill_path(
            &path,
            &paint(255, 255, 255, 255),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    // Circle arcs approximated with cubic Béziers (k = 0.5523).
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Physical size of the panel at `scale`.
pub fn panel_size(scale: f32) -> (u32, u32) {
    (
        (PANEL_W * scale).round() as u32,
        (PANEL_H * scale).round() as u32,
    )
}

/// Renders the panel into a pixmap of `surface` size, with the panel's top-left
/// corner at `at` (physical pixels). Everything outside the panel is fully
/// transparent.
pub fn render_panel(
    fonts: &Fonts,
    scale: f32,
    surface: (u32, u32),
    at: (f32, f32),
    label: &str,
) -> Result<Pixmap> {
    let mut pm = Pixmap::new(surface.0, surface.1).context("pixmap size")?;
    let s = scale;
    let (ox, oy) = at;
    let (pw, ph) = panel_size(scale);
    // Panel: dark, 80% opaque, with a faint light border.
    let body = rounded_rect(ox, oy, pw as f32, ph as f32, 18.0 * s).context("panel path")?;
    pm.fill_path(
        &body,
        &paint(14, 16, 24, 204),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    let border = rounded_rect(
        ox + 0.5 * s,
        oy + 0.5 * s,
        pw as f32 - s,
        ph as f32 - s,
        17.5 * s,
    )
    .context("border")?;
    let stroke = Stroke {
        width: 1.0 * s,
        ..Stroke::default()
    };
    pm.stroke_path(
        &border,
        &paint(255, 255, 255, 56),
        &stroke,
        Transform::identity(),
        None,
    );

    let font = &fonts.font;
    outlined_text(
        &mut pm,
        font,
        JA_TEXT,
        34.0 * s,
        ox + 28.0 * s,
        oy + 58.0 * s,
        2.0 * s,
    );
    outlined_text(
        &mut pm,
        font,
        EN_TEXT,
        30.0 * s,
        ox + 28.0 * s,
        oy + 112.0 * s,
        2.0 * s,
    );
    // Small label (scale and mode) for humans reading the screenshots.
    if let Some(path) = text_path(font, label, 15.0 * s, ox + 28.0 * s, oy + 176.0 * s) {
        pm.fill_path(
            &path,
            &paint(200, 205, 215, 255),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    // Sharpness target: 1-buffer-pixel black/white vertical stripes. If the
    // compositor maps buffer pixels 1:1 to screen pixels they stay pure black
    // and white; any resampling turns them grey.
    let tx = (ox + pw as f32 - 28.0 * s - 96.0).round();
    let ty = (oy + ph as f32 - 22.0 * s - 18.0).round();
    for i in 0..96 {
        let (r, g, b) = if i % 2 == 0 {
            (255, 255, 255)
        } else {
            (0, 0, 0)
        };
        if let Some(rect) = Rect::from_xywh(tx + i as f32, ty, 1.0, 18.0) {
            let mut p = paint(r, g, b, 255);
            p.anti_alias = false;
            pm.fill_rect(rect, &p, Transform::identity(), None);
        }
    }
    Ok(pm)
}

/// Converts tiny-skia's premultiplied RGBA to the byte order of a little-endian
/// ARGB32 X11 ZPixmap (B, G, R, A), still premultiplied.
pub fn to_bgra_premul(pm: &Pixmap) -> Vec<u8> {
    let mut out = pm.data().to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    out
}
