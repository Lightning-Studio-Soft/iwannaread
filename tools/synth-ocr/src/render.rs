//! Rasterisation helpers: game-like backgrounds, dialogue panels, text with
//! outlines and shadows, and post-raster augmentations.

use image::{ImageBuffer, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use tiny_skia::{
    Color, FillRule, GradientStop, LineJoin, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, Transform,
};

use crate::rng::Rng;

pub type Rgb8 = [u8; 3];

pub fn color(c: Rgb8, a: f32) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn solid(c: Rgb8, a: f32, aa: bool) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c, a));
    p.anti_alias = aa;
    p
}

fn shader_paint(shader: Shader<'static>) -> Paint<'static> {
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

fn rand_color(rng: &mut Rng, lo: u8, hi: u8) -> Rgb8 {
    [
        rng.range_i32(lo as i32, hi as i32) as u8,
        rng.range_i32(lo as i32, hi as i32) as u8,
        rng.range_i32(lo as i32, hi as i32) as u8,
    ]
}

const SCENE_PALETTES: &[(&str, [Rgb8; 3])] = &[
    ("sky", [[96, 160, 230], [170, 210, 245], [240, 236, 220]]),
    ("sunset", [[60, 50, 110], [220, 110, 90], [250, 200, 120]]),
    ("night", [[10, 14, 40], [40, 40, 90], [90, 70, 120]]),
    ("room", [[120, 90, 70], [190, 160, 130], [230, 215, 190]]),
    ("forest", [[30, 70, 40], [80, 130, 70], [170, 200, 140]]),
    (
        "classroom",
        [[200, 190, 170], [230, 225, 210], [150, 170, 190]],
    ),
];

/// A soft "scene" behind a dialogue box: gradient, bokeh and silhouettes.
pub fn scene_background(pix: &mut Pixmap, rng: &mut Rng) -> &'static str {
    let (w, h) = (pix.width() as f32, pix.height() as f32);
    let (name, pal) = *rng.pick(SCENE_PALETTES);
    let stops = vec![
        GradientStop::new(0.0, color(pal[0], 1.0)),
        GradientStop::new(rng.range_f32(0.35, 0.65), color(pal[1], 1.0)),
        GradientStop::new(1.0, color(pal[2], 1.0)),
    ];
    let angle = rng.range_f32(-0.4, 0.4);
    let (x0, y0) = (w * 0.5 - angle * h, 0.0);
    let (x1, y1) = (w * 0.5 + angle * h, h);
    if let Some(sh) = LinearGradient::new(
        Point::from_xy(x0, y0),
        Point::from_xy(x1, y1),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        pix.fill_rect(
            Rect::from_xywh(0.0, 0.0, w, h).unwrap_or_else(|| unreachable!()),
            &shader_paint(sh),
            Transform::identity(),
            None,
        );
    }
    for _ in 0..rng.range_i32(3, 9) {
        let c = Point::from_xy(rng.range_f32(0.0, w), rng.range_f32(0.0, h));
        let r = rng.range_f32(0.05, 0.3) * w.max(h);
        let col = rand_color(rng, 120, 255);
        let stops = vec![
            GradientStop::new(0.0, color(col, rng.range_f32(0.15, 0.45))),
            GradientStop::new(1.0, color(col, 0.0)),
        ];
        if let Some(sh) =
            RadialGradient::new(c, 0.0, c, r, stops, SpreadMode::Pad, Transform::identity())
        {
            pix.fill_rect(
                Rect::from_xywh(0.0, 0.0, w, h).unwrap_or_else(|| unreachable!()),
                &shader_paint(sh),
                Transform::identity(),
                None,
            );
        }
    }
    if rng.chance(0.5) {
        // Building / furniture silhouettes along the bottom.
        let base = rand_color(rng, 20, 90);
        let mut x = 0.0;
        while x < w {
            let bw = rng.range_f32(0.05, 0.2) * w;
            let bh = rng.range_f32(0.1, 0.5) * h;
            if let Some(r) = Rect::from_xywh(x, h - bh, bw, bh) {
                pix.fill_rect(
                    r,
                    &solid(base, rng.range_f32(0.5, 0.9), true),
                    Transform::identity(),
                    None,
                );
            }
            x += bw + rng.range_f32(0.0, 0.05) * w;
        }
    }
    name
}

/// A busy, high-contrast background for outlined text.
pub fn busy_background(pix: &mut Pixmap, rng: &mut Rng) -> &'static str {
    let (w, h) = (pix.width() as f32, pix.height() as f32);
    scene_background(pix, rng);
    let n = rng.range_i32(40, 120);
    for _ in 0..n {
        let col = rand_color(rng, 0, 255);
        let paint = solid(col, rng.range_f32(0.4, 1.0), true);
        let kind = rng.range_i32(0, 3);
        let cx = rng.range_f32(-0.1, 1.1) * w;
        let cy = rng.range_f32(-0.1, 1.1) * h;
        let size = rng.range_f32(0.02, 0.25) * w.max(h);
        match kind {
            0 => {
                if let Some(p) = PathBuilder::from_circle(cx, cy, size * 0.5) {
                    pix.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
            1 => {
                if let Some(r) = Rect::from_xywh(cx, cy, size, size * rng.range_f32(0.2, 1.5)) {
                    let t = Transform::from_rotate_at(rng.range_f32(0.0, 90.0), cx, cy);
                    pix.fill_rect(r, &paint, t, None);
                }
            }
            2 => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx, cy);
                pb.line_to(
                    cx + rng.range_f32(-1.0, 1.0) * size * 2.0,
                    cy + rng.range_f32(-1.0, 1.0) * size * 2.0,
                );
                if let Some(p) = pb.finish() {
                    let st = Stroke {
                        width: rng.range_f32(1.0, 8.0),
                        ..Stroke::default()
                    };
                    pix.stroke_path(&p, &paint, &st, Transform::identity(), None);
                }
            }
            _ => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx, cy);
                pb.line_to(cx + size, cy + rng.range_f32(-1.0, 1.0) * size);
                pb.line_to(cx + rng.range_f32(-1.0, 1.0) * size, cy + size);
                pb.close();
                if let Some(p) = pb.finish() {
                    pix.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
    }
    if rng.chance(0.4) {
        // Diagonal stripes, like a speed-line or pattern backdrop.
        let col = rand_color(rng, 0, 255);
        let paint = solid(col, rng.range_f32(0.2, 0.5), true);
        let gap = rng.range_f32(6.0, 24.0);
        let st = Stroke {
            width: rng.range_f32(1.0, gap * 0.5),
            ..Stroke::default()
        };
        let mut x = -h;
        while x < w {
            let mut pb = PathBuilder::new();
            pb.move_to(x, 0.0);
            pb.line_to(x + h, h);
            if let Some(p) = pb.finish() {
                pix.stroke_path(&p, &paint, &st, Transform::identity(), None);
            }
            x += gap;
        }
    }
    "busy"
}

/// Rounded rectangle path.
pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PanelStyle {
    pub fill: Rgb8,
    pub alpha: f32,
    pub radius: f32,
    pub border: Option<(Rgb8, f32)>,
    pub aa: bool,
}

pub fn draw_panel(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, st: &PanelStyle) {
    if let Some(p) = rounded_rect(x, y, w, h, st.radius) {
        pix.fill_path(
            &p,
            &solid(st.fill, st.alpha, st.aa),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        if let Some((bc, bw)) = st.border {
            let inset = bw / 2.0;
            if let Some(bp) = rounded_rect(
                x + inset,
                y + inset,
                w - bw,
                h - bw,
                (st.radius - inset).max(0.0),
            ) {
                let stroke = Stroke {
                    width: bw,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pix.stroke_path(
                    &bp,
                    &solid(bc, 1.0, st.aa),
                    &stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

pub fn draw_ellipse(
    pix: &mut Pixmap,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    fill: Rgb8,
    border: Option<(Rgb8, f32)>,
) {
    if let Some(r) = Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0)
        && let Some(p) = PathBuilder::from_oval(r)
    {
        pix.fill_path(
            &p,
            &solid(fill, 1.0, true),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        if let Some((bc, bw)) = border {
            let stroke = Stroke {
                width: bw,
                ..Stroke::default()
            };
            pix.stroke_path(
                &p,
                &solid(bc, 1.0, true),
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextStyle {
    pub fill: Rgb8,
    pub alpha: f32,
    /// Outline colour and thickness in pixels (the visible ring around glyphs).
    pub outline: Option<(Rgb8, f32)>,
    /// Drop shadow colour and offset in pixels.
    pub shadow: Option<(Rgb8, f32)>,
    pub aa: bool,
}

pub fn draw_text(pix: &mut Pixmap, path: &Path, st: &TextStyle) {
    if let Some((sc, off)) = st.shadow {
        let t = Transform::from_translate(off, off);
        if let Some((_, ow)) = st.outline {
            let stroke = Stroke {
                width: ow * 2.0,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pix.stroke_path(path, &solid(sc, st.alpha * 0.8, st.aa), &stroke, t, None);
        }
        pix.fill_path(
            path,
            &solid(sc, st.alpha * 0.8, st.aa),
            FillRule::Winding,
            t,
            None,
        );
    }
    if let Some((oc, ow)) = st.outline {
        let stroke = Stroke {
            width: ow * 2.0,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pix.stroke_path(
            path,
            &solid(oc, st.alpha, st.aa),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    pix.fill_path(
        path,
        &solid(st.fill, st.alpha, st.aa),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

/// Drop alpha (the canvas is always fully covered by an opaque background).
pub fn to_rgb(pix: &Pixmap) -> RgbImage {
    let (w, h) = (pix.width(), pix.height());
    let mut img: RgbImage = ImageBuffer::new(w, h);
    for (i, p) in pix.pixels().iter().enumerate() {
        let c = p.demultiply();
        img.put_pixel(
            i as u32 % w,
            i as u32 / w,
            Rgb([c.red(), c.green(), c.blue()]),
        );
    }
    img
}

/// Nearest-neighbour integer upscale for pixel-art boxes.
pub fn upscale_nearest(img: &RgbImage, k: u32) -> RgbImage {
    image::imageops::resize(
        img,
        img.width() * k,
        img.height() * k,
        image::imageops::FilterType::Nearest,
    )
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AugLabel {
    /// Down-then-up resampling factor, simulating DPI scaling.
    pub resample: Option<f32>,
    pub blur_sigma: Option<f32>,
    pub noise_sigma: Option<f32>,
    pub jpeg_quality: Option<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct AugProbs {
    pub resample: f32,
    pub blur: f32,
    pub noise: f32,
    pub noise_max: f32,
    pub jpeg: f32,
}

pub fn augment(img: RgbImage, rng: &mut Rng, p: AugProbs) -> anyhow::Result<(RgbImage, AugLabel)> {
    let mut lab = AugLabel::default();
    let mut img = img;
    let (w, h) = (img.width(), img.height());
    if rng.chance(p.resample) {
        let f = rng.range_f32(0.6, 0.9);
        let small = image::imageops::resize(
            &img,
            ((w as f32 * f).round() as u32).max(1),
            ((h as f32 * f).round() as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
        img = image::imageops::resize(&small, w, h, image::imageops::FilterType::Triangle);
        lab.resample = Some(f);
    }
    if rng.chance(p.blur) {
        let s = rng.range_f32(0.4, 0.9);
        img = image::imageops::blur(&img, s);
        lab.blur_sigma = Some(s);
    }
    if rng.chance(p.noise) {
        let sigma = rng.range_f32(2.0, p.noise_max);
        for px in img.pixels_mut() {
            for c in px.0.iter_mut() {
                // Irwin-Hall approximation of a Gaussian.
                let n = (rng.f32() + rng.f32() + rng.f32() + rng.f32() - 2.0) * 1.732 * sigma;
                *c = (*c as f32 + n).round().clamp(0.0, 255.0) as u8;
            }
        }
        lab.noise_sigma = Some(sigma);
    }
    if rng.chance(p.jpeg) {
        let q = rng.range_i32(55, 92) as u8;
        let mut buf = Vec::new();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q);
        img.write_with_encoder(enc)?;
        img = image::load_from_memory_with_format(&buf, image::ImageFormat::Jpeg)?.to_rgb8();
        lab.jpeg_quality = Some(q);
    }
    Ok((img, lab))
}
