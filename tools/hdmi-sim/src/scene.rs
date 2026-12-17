//! The pictures a console would send: a visual-novel dialogue screen and a
//! rhythm-game screen with lyric chips, drawn into an RGB buffer with
//! ab_glyph and Noto Sans CJK, plus the tick strip `iwr-capture-probe`
//! decodes.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};

/// Tightly packed RGB, `width * height * 3` bytes.
#[derive(Clone)]
pub struct Rgb {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Rgb {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; (width * height * 3) as usize],
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        let (x0, y0) = (x.max(0) as u32, y.max(0) as u32);
        let x1 = ((x + w).max(0) as u32).min(self.width);
        let y1 = ((y + h).max(0) as u32).min(self.height);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = ((yy * self.width + xx) * 3) as usize;
                self.data[i..i + 3].copy_from_slice(&c);
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, c: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 3) as usize;
        let a = a.clamp(0.0, 1.0);
        for (v, ch) in self.data[i..i + 3].iter_mut().zip(c) {
            let d = f32::from(*v);
            *v = (d + (f32::from(ch) - d) * a).round() as u8;
        }
    }

    /// Draw `text` with its top at `y` (the ascent is added), starting at `x`.
    /// Returns the advance width.
    pub fn text(
        &mut self,
        font: &FontRef<'_>,
        px: f32,
        x: f32,
        y: f32,
        c: [u8; 3],
        text: &str,
    ) -> f32 {
        let scaled = font.as_scaled(PxScale::from(px));
        let mut caret = point(x, y + scaled.ascent());
        let mut prev = None;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(p) = prev {
                caret.x += scaled.kern(p, id);
            }
            let g = id.with_scale_and_position(px, caret);
            caret.x += scaled.h_advance(id);
            prev = Some(id);
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    self.blend(
                        b.min.x as i32 + gx as i32,
                        b.min.y as i32 + gy as i32,
                        c,
                        cov,
                    );
                });
            }
        }
        caret.x - x
    }

    /// The width `text` would take.
    pub fn measure(font: &FontRef<'_>, px: f32, text: &str) -> f32 {
        let scaled = font.as_scaled(PxScale::from(px));
        let mut w = 0.0;
        let mut prev = None;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(p) = prev {
                w += scaled.kern(p, id);
            }
            w += scaled.h_advance(id);
            prev = Some(id);
        }
        w
    }

    /// Vertical gradient from `top` to `bottom`.
    pub fn gradient(&mut self, top: [u8; 3], bottom: [u8; 3]) {
        let h = self.height.max(2) - 1;
        for y in 0..self.height {
            let t = y as f32 / h as f32;
            let c = [0, 1, 2].map(|k| {
                (f32::from(top[k]) + (f32::from(bottom[k]) - f32::from(top[k])) * t).round() as u8
            });
            self.fill_rect(0, y as i32, self.width as i32, 1, c);
        }
    }
}

/// One row of a script: an optional speaker and the line (the
/// `iwr-stimulus --script` format: `speaker<TAB>line` or `line`; blank rows
/// and `#` comments skipped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptLine {
    pub speaker: Option<String>,
    pub text: String,
}

pub fn parse_script(source: &str) -> Vec<ScriptLine> {
    source
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once('\t') {
            Some((s, t)) => ScriptLine {
                speaker: Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
                text: t.trim().to_owned(),
            },
            None => ScriptLine {
                speaker: None,
                text: l.trim().to_owned(),
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneKind {
    Vn,
    Rhythm,
    /// Real screenshots from a folder (`--images DIR`), one per row.
    Images,
}

/// Dialogue box as fractions of the frame (same as `iwr-stimulus`).
pub const DIALOGUE: (f32, f32, f32, f32) = (0.05, 0.70, 0.95, 0.95);

/// The rhythm screen's blocks (fractions of the frame, text, size as a
/// fraction of the height, text colour, chip colour), after
/// `iwr_stimulus::RHYTHM`. Blocks 4 and 5 show the script's current and
/// next line.
type Block = (
    (f32, f32, f32, f32),
    &'static str,
    f32,
    [u8; 3],
    Option<[u8; 3]>,
);
pub const RHYTHM: [Block; 6] = [
    (
        (0.03, 0.04, 0.30, 0.07),
        "♪ 真夜中のサイファー",
        0.040,
        [255, 255, 255],
        Some([199, 31, 133]),
    ),
    (
        (0.70, 0.04, 0.27, 0.07),
        "スコア 1,284,500",
        0.042,
        [255, 235, 89],
        None,
    ),
    (
        (0.76, 0.30, 0.20, 0.08),
        "コンボ 128",
        0.050,
        [255, 255, 255],
        None,
    ),
    (
        (0.33, 0.42, 0.34, 0.10),
        "パーフェクト！",
        0.065,
        [115, 255, 242],
        None,
    ),
    (
        (0.12, 0.74, 0.76, 0.09),
        "",
        0.055,
        [255, 255, 255],
        Some([15, 10, 31]),
    ),
    (
        (0.20, 0.85, 0.60, 0.06),
        "",
        0.036,
        [204, 199, 242],
        Some([15, 10, 31]),
    ),
];

/// Draw the scene for script row `row` (no tick strip).
pub fn render(
    kind: SceneKind,
    font: &FontRef<'_>,
    w: u32,
    h: u32,
    script: &[ScriptLine],
    row: usize,
) -> Rgb {
    let mut img = Rgb::new(w, h);
    let (wf, hf) = (w as f32, h as f32);
    let line = |r: usize| script.get(r % script.len().max(1));
    match kind {
        SceneKind::Vn => {
            img.gradient([58, 40, 104], [112, 82, 150]);
            // Scenery: a moon and two buildings, so the frame is not flat.
            img.fill_rect(
                (wf * 0.72) as i32,
                (hf * 0.10) as i32,
                (hf * 0.12) as i32,
                (hf * 0.12) as i32,
                [236, 228, 196],
            );
            img.fill_rect(
                (wf * 0.08) as i32,
                (hf * 0.30) as i32,
                (wf * 0.14) as i32,
                (hf * 0.40) as i32,
                [44, 32, 80],
            );
            img.fill_rect(
                (wf * 0.26) as i32,
                (hf * 0.38) as i32,
                (wf * 0.10) as i32,
                (hf * 0.32) as i32,
                [52, 38, 92],
            );
            let (x0, y0, x1, y1) = DIALOGUE;
            let (bx, by, bw, bh) = (
                (wf * x0) as i32,
                (hf * y0) as i32,
                (wf * (x1 - x0)) as i32,
                (hf * (y1 - y0)) as i32,
            );
            img.fill_rect(bx - 3, by - 3, bw + 6, bh + 6, [130, 140, 210]);
            img.fill_rect(bx, by, bw, bh, [20, 24, 56]);
            if let Some(l) = line(row) {
                let pad = hf * 0.04;
                if let Some(s) = &l.speaker {
                    img.text(
                        font,
                        hf * 0.041,
                        bx as f32 + pad,
                        by as f32 + hf * 0.02,
                        [255, 220, 140],
                        s,
                    );
                }
                img.text(
                    font,
                    hf * 0.056,
                    bx as f32 + pad,
                    by as f32 + hf * 0.085,
                    [255, 255, 255],
                    &l.text,
                );
            }
        }
        SceneKind::Rhythm => {
            img.gradient([38, 10, 66], [92, 22, 112]);
            // Note lanes and the judgement line.
            for i in 0..4 {
                let x = wf * (0.30 + 0.10 * i as f32);
                img.fill_rect(
                    x as i32,
                    0,
                    (wf * 0.08) as i32,
                    (hf * 0.70) as i32,
                    [60, 24, 96],
                );
            }
            img.fill_rect(
                (wf * 0.28) as i32,
                (hf * 0.66) as i32,
                (wf * 0.44) as i32,
                (hf * 0.008) as i32,
                [240, 200, 255],
            );
            for (i, ((x, y, bw, bh), t, size, color, chip)) in RHYTHM.iter().enumerate() {
                let (bx, by, bw, bh) = (wf * x, hf * y, wf * bw, hf * bh);
                if let Some(c) = chip {
                    img.fill_rect(bx as i32, by as i32, bw as i32, bh as i32, *c);
                }
                let text = match i {
                    4 => line(row).map_or("", |l| l.text.as_str()),
                    5 => line(row + 1).map_or("", |l| l.text.as_str()),
                    _ => t,
                };
                let px = hf * size;
                let tw = Rgb::measure(font, px, text);
                let tx = bx + ((bw - tw) / 2.0).max(px * 0.3);
                let ty = by + (bh - px * 1.16) / 2.0;
                img.text(font, px, tx, ty, *color, text);
            }
        }
        // A screenshot from a file (the row's text is its path), scaled to
        // fit the frame and centred on black, as a console's 720p picture
        // reaches a 1080p capture.
        SceneKind::Images => {
            let path = line(row).map_or("", |l| l.text.as_str());
            match image::open(path) {
                Ok(pic) => fit_into(&mut img, &pic.to_rgb8()),
                Err(e) => eprintln!("iwr-hdmi-sim: {path}: {e}"),
            }
        }
    }
    img
}

/// `pic` scaled to fit `img`, centred; the rest stays black.
fn fit_into(img: &mut Rgb, pic: &image::RgbImage) {
    let (pw, ph) = pic.dimensions();
    if pw == 0 || ph == 0 {
        return;
    }
    let s = (img.width as f32 / pw as f32).min(img.height as f32 / ph as f32);
    let (w, h) = (
        ((pw as f32 * s).round() as u32).clamp(1, img.width),
        ((ph as f32 * s).round() as u32).clamp(1, img.height),
    );
    let scaled = image::imageops::resize(pic, w, h, image::imageops::FilterType::CatmullRom);
    let (x0, y0) = ((img.width - w) / 2, (img.height - h) / 2);
    for (y, row) in scaled.rows().enumerate() {
        let start = (((y0 + y as u32) * img.width + x0) * 3) as usize;
        for (x, p) in row.enumerate() {
            img.data[start + x * 3..start + x * 3 + 3].copy_from_slice(&p.0);
        }
    }
}

/// The images in `dir` (PNG or JPEG), by name, as script rows whose text is
/// the path: `--scene images`.
pub fn image_rows(dir: &std::path::Path) -> Result<Vec<ScriptLine>, String> {
    let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
        })
        .collect();
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|p| ScriptLine {
            speaker: None,
            text: p.display().to_string(),
        })
        .collect())
}

/// Tick strip cell size, px (as `iwr-stimulus --animate-fps`).
pub const STRIP_CELL: u32 = 12;
/// Where the strip starts.
pub const STRIP_AT: (u32, u32) = (16, 16);

/// Draw tick `n` (low 16 bits): red guard, 16 bits MSB first (white 1,
/// black 0), green guard.
pub fn draw_strip(img: &mut Rgb, n: u64) {
    let c = STRIP_CELL as i32;
    let (x0, y0) = (STRIP_AT.0 as i32, STRIP_AT.1 as i32);
    img.fill_rect(x0, y0, c, c, [255, 0, 0]);
    for i in 0..16 {
        let bit = (n >> (15 - i)) & 1 == 1;
        img.fill_rect(
            x0 + c * (i + 1),
            y0,
            c,
            c,
            if bit { [255, 255, 255] } else { [0, 0, 0] },
        );
    }
    img.fill_rect(x0 + c * 17, y0, c, c, [0, 255, 0]);
}
