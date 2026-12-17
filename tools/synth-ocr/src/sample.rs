//! Composes one labelled sample per (bucket, seed).

use anyhow::{Result, anyhow, bail};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

use crate::bank::{self, Seg};
use crate::fonts::{FontSet, LoadedFont, Role};
use crate::layout::{self, BBox, ShapedRun, Unit};
use crate::render::{self, AugLabel, AugProbs, PanelStyle, Rgb8, TextStyle};
use crate::rng::Rng;

pub const GENERATOR: &str = concat!("synth-ocr ", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Bucket {
    JaClean,
    JaOutline,
    JaRuby,
    JaPixel,
    JaVertical,
    JaTypewriter,
    EnClean,
    EnOutline,
    KoClean,
}

impl Bucket {
    pub const ALL: [Bucket; 9] = [
        Bucket::JaClean,
        Bucket::JaOutline,
        Bucket::JaRuby,
        Bucket::JaPixel,
        Bucket::JaVertical,
        Bucket::JaTypewriter,
        Bucket::EnClean,
        Bucket::EnOutline,
        Bucket::KoClean,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Bucket::JaClean => "ja-clean",
            Bucket::JaOutline => "ja-outline",
            Bucket::JaRuby => "ja-ruby",
            Bucket::JaPixel => "ja-pixel",
            Bucket::JaVertical => "ja-vertical",
            Bucket::JaTypewriter => "ja-typewriter",
            Bucket::EnClean => "en-clean",
            Bucket::EnOutline => "en-outline",
            Bucket::KoClean => "ko-clean",
        }
    }

    pub fn from_name(s: &str) -> Option<Bucket> {
        Bucket::ALL.into_iter().find(|b| b.name() == s)
    }

    pub fn lang(self) -> Lang {
        match self {
            Bucket::EnClean | Bucket::EnOutline => Lang::En,
            Bucket::KoClean => Lang::Ko,
            _ => Lang::Ja,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ja,
    En,
    Ko,
}

impl Lang {
    fn code(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
            Lang::Ko => "ko",
        }
    }
    fn lines(self) -> &'static [&'static str] {
        match self {
            Lang::Ja => bank::JA_LINES,
            Lang::En => bank::EN_LINES,
            Lang::Ko => bank::KO_LINES,
        }
    }
    fn names(self) -> &'static [&'static str] {
        match self {
            Lang::Ja => bank::JA_NAMES,
            Lang::En => bank::EN_NAMES,
            Lang::Ko => bank::KO_NAMES,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontLabel {
    pub id: String,
    pub file: String,
    pub face_index: u32,
    pub wght: Option<f32>,
    pub license: String,
    pub source: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineLabel {
    /// Visible text of this line (base text only, no furigana).
    pub text: String,
    /// Ink bounding box [x0, y0, x1, y1] in output pixels, outline included.
    pub bbox: BBox,
    /// "name" for a speaker name, "body" for dialogue.
    pub role: String,
    /// Furigana readings shown above this line, concatenated in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ruby_text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RubyLabel {
    pub line: usize,
    pub base: String,
    pub reading: String,
    pub base_bbox: BBox,
    pub reading_bbox: BBox,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RevealLabel {
    pub visible_chars: usize,
    pub total_chars: usize,
    /// The next character, drawn faintly (mid-fade), and excluded from `text`.
    pub fading_char: Option<String>,
    pub fading_alpha: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StyleLabel {
    pub background: String,
    pub panel: Option<PanelStyle>,
    pub text: TextStyle,
    pub name_fill: Option<Rgb8>,
    pub line_pitch: f32,
    pub ruby_px: Option<f32>,
    pub reveal: Option<RevealLabel>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Label {
    pub id: String,
    pub file: String,
    pub bucket: String,
    pub lang: String,
    /// Per-sample seed: `synth-ocr render --bucket <bucket> --seed <seed>` reproduces it.
    pub seed: u64,
    pub generator: String,
    pub font: FontLabel,
    /// Font size in output pixels (after any pixel-art upscale).
    pub font_px: f32,
    pub pixel_scale: u32,
    pub vertical: bool,
    pub width: u32,
    pub height: u32,
    /// Visible text in reading order, one line per `\n`, without furigana.
    pub text: String,
    /// Same, with each furigana line inserted before its base line.
    pub text_with_furigana: String,
    /// Typewriter samples: the whole text the box will show once revealed.
    pub full_text: Option<String>,
    pub lines: Vec<LineLabel>,
    pub ruby: Vec<RubyLabel>,
    pub style: StyleLabel,
    pub aug: AugLabel,
    pub png_sha256: String,
}

fn font_label(f: &LoadedFont) -> FontLabel {
    FontLabel {
        id: f.spec.id.into(),
        file: f.spec.file.into(),
        face_index: f.index,
        wght: f.spec.wght,
        license: f.spec.license.into(),
        source: f.spec.source.into(),
        sha256: f.sha256.clone(),
    }
}

/// Ruby group: base text and reading.
#[derive(Clone, Debug)]
struct Group {
    base: String,
    reading: String,
}

/// Turn markup segments into wrap units. Japanese: one unit per character,
/// one per ruby group. Latin/Hangul: words and spaces.
fn units_for(lang: Lang, segs: &[Seg], groups: &mut Vec<Group>) -> Vec<Unit> {
    match lang {
        Lang::Ja => {
            let mut out = Vec::new();
            for s in segs {
                if let Some(r) = &s.reading {
                    groups.push(Group {
                        base: s.text.clone(),
                        reading: r.clone(),
                    });
                    out.push(Unit {
                        text: s.text.clone(),
                        ruby: Some(groups.len() - 1),
                        is_space: false,
                    });
                } else {
                    for c in s.text.chars() {
                        out.push(Unit {
                            text: c.to_string(),
                            ruby: None,
                            is_space: false,
                        });
                    }
                }
            }
            out
        }
        _ => layout::word_units(&bank::plain_text(segs)),
    }
}

fn units_text(units: &[Unit]) -> String {
    units.iter().map(|u| u.text.as_str()).collect()
}

fn pick_font<'a>(fonts: &'a FontSet, role: Role, rng: &mut Rng) -> Result<&'a LoadedFont> {
    let list = fonts.with_role(role);
    if list.is_empty() {
        bail!("no font for role {role:?}");
    }
    Ok(*rng.pick(&list))
}

/// Draw sentences from the bank until they wrap into at least `want` lines;
/// keep the first `want` lines.
#[allow(clippy::too_many_arguments)]
fn compose_body(
    lang: Lang,
    font: &LoadedFont,
    rng: &mut Rng,
    want: usize,
    max: f32,
    measure: &dyn Fn(&str) -> f32,
    groups: &mut Vec<Group>,
    filter: &dyn Fn(&str) -> bool,
) -> Result<Vec<Vec<Unit>>> {
    let mut units: Vec<Unit> = Vec::new();
    let mut lines = Vec::new();
    for _ in 0..12 {
        let mut chosen = None;
        for _ in 0..64 {
            let s = *rng.pick(lang.lines());
            let segs = bank::parse_markup(s);
            let plain = bank::plain_text(&segs);
            if font.covers(&plain) && filter(&plain) {
                chosen = Some(segs);
                break;
            }
        }
        let segs = chosen.ok_or_else(|| anyhow!("font {} covers no sentence", font.spec.id))?;
        if !units.is_empty() && lang != Lang::Ja {
            units.push(Unit {
                text: " ".into(),
                ruby: None,
                is_space: true,
            });
        }
        units.extend(units_for(lang, &segs, groups));
        lines = layout::wrap(&units, max, measure);
        if lines.len() >= want {
            break;
        }
    }
    lines.truncate(want);
    Ok(lines)
}

fn weighted_lines(rng: &mut Rng) -> usize {
    *rng.weighted(&[(1usize, 0.2), (2, 0.35), (3, 0.3), (4, 0.15)])
}

const DARK_PANELS: &[Rgb8] = &[
    [12, 16, 32],
    [0, 0, 0],
    [30, 20, 40],
    [20, 40, 70],
    [40, 40, 40],
    [50, 20, 20],
];
const LIGHT_PANELS: &[Rgb8] = &[
    [255, 255, 255],
    [250, 245, 230],
    [235, 240, 250],
    [240, 230, 240],
];
const LIGHT_TEXT: &[Rgb8] = &[[255, 255, 255], [255, 250, 230], [230, 240, 255]];
const DARK_TEXT: &[Rgb8] = &[[20, 20, 20], [60, 40, 30], [20, 30, 70]];
const NAME_ON_DARK: &[Rgb8] = &[[255, 216, 102], [140, 220, 255], [255, 170, 170]];
const NAME_ON_LIGHT: &[Rgb8] = &[[180, 40, 40], [30, 90, 160], [120, 60, 20]];
const OUTLINE_COLORS: &[Rgb8] = &[[0, 0, 0], [20, 20, 60], [60, 20, 20], [40, 0, 60]];

fn clean_style(rng: &mut Rng) -> (PanelStyle, TextStyle, Rgb8) {
    let dark = rng.chance(0.65);
    let (fill, text, name) = if dark {
        (
            *rng.pick(DARK_PANELS),
            *rng.pick(LIGHT_TEXT),
            *rng.pick(NAME_ON_DARK),
        )
    } else {
        (
            *rng.pick(LIGHT_PANELS),
            *rng.pick(DARK_TEXT),
            *rng.pick(NAME_ON_LIGHT),
        )
    };
    let border = if rng.chance(0.6) {
        let bc = if dark {
            *rng.pick(&[[255, 255, 255], [200, 180, 120], [150, 190, 230]])
        } else {
            *rng.pick(&[[90, 90, 90], [150, 120, 70], [70, 100, 150]])
        };
        Some((bc, rng.range_f32(1.5, 4.0)))
    } else {
        None
    };
    let panel = PanelStyle {
        fill,
        alpha: if dark {
            rng.range_f32(0.65, 0.92)
        } else {
            rng.range_f32(0.8, 0.96)
        },
        radius: rng.range_f32(0.0, 18.0),
        border,
        aa: true,
    };
    let shadow = if rng.chance(0.3) {
        Some((
            if dark { [0, 0, 0] } else { [150, 150, 150] },
            rng.range_f32(1.0, 2.0),
        ))
    } else {
        None
    };
    (
        panel,
        TextStyle {
            fill: text,
            alpha: 1.0,
            outline: None,
            shadow,
            aa: true,
        },
        name,
    )
}

fn outline_style(rng: &mut Rng) -> (Option<PanelStyle>, TextStyle, Rgb8) {
    let ow = *rng.pick(&[2.0f32, 2.5, 3.0]);
    let text = TextStyle {
        fill: *rng.pick(&[[255, 255, 255], [255, 252, 220], [230, 245, 255]]),
        alpha: 1.0,
        outline: Some((*rng.pick(OUTLINE_COLORS), ow)),
        shadow: if rng.chance(0.3) {
            Some(([0, 0, 0], rng.range_f32(1.0, 3.0)))
        } else {
            None
        },
        aa: true,
    };
    let panel = if rng.chance(0.25) {
        Some(PanelStyle {
            fill: [0, 0, 0],
            alpha: rng.range_f32(0.1, 0.3),
            radius: rng.range_f32(0.0, 12.0),
            border: None,
            aa: true,
        })
    } else {
        None
    };
    (panel, text, *rng.pick(&[[255, 220, 120], [160, 230, 255]]))
}

fn expand(b: BBox, by: f32) -> BBox {
    [b[0] - by, b[1] - by, b[2] + by, b[3] + by]
}

fn scale_box(b: BBox, k: f32) -> BBox {
    [b[0] * k, b[1] * k, b[2] * k, b[3] * k]
}

struct LineLayout {
    role: &'static str,
    units: Vec<Unit>,
    run: ShapedRun,
}

/// Render one sample. Returns the image and its label (without file name or PNG hash).
pub fn render(fonts: &FontSet, bucket: Bucket, seed: u64) -> Result<(RgbImage, Label)> {
    let mut rng = Rng::new(seed);
    match bucket {
        Bucket::JaVertical => render_vertical(fonts, bucket, seed, &mut rng),
        _ => render_horizontal(fonts, bucket, seed, &mut rng),
    }
}

fn render_horizontal(
    fonts: &FontSet,
    bucket: Bucket,
    seed: u64,
    rng: &mut Rng,
) -> Result<(RgbImage, Label)> {
    let lang = bucket.lang();
    let pixel = bucket == Bucket::JaPixel;
    let role = match bucket {
        Bucket::JaPixel => Role::JaPixel,
        Bucket::EnClean | Bucket::EnOutline => Role::EnText,
        Bucket::KoClean => Role::KoText,
        _ => Role::JaText,
    };
    let font = pick_font(fonts, role, rng)?;
    let face = font.face()?;
    let upem = face.units_per_em() as f32;

    let px: f32 = match bucket {
        Bucket::JaPixel => 16.0,
        Bucket::JaOutline | Bucket::EnOutline => rng.range_i32(20, 48) as f32,
        Bucket::EnClean => rng.range_i32(16, 40) as f32,
        Bucket::KoClean => rng.range_i32(18, 40) as f32,
        _ => rng.range_i32(18, 44) as f32,
    };
    let pixel_scale: u32 = if pixel {
        *rng.weighted(&[(1u32, 0.2), (2, 0.5), (3, 0.3)])
    } else {
        1
    };
    let max_w = match lang {
        Lang::Ja if pixel => rng.range_i32(10, 20) as f32 * px,
        Lang::Ja => rng.range_i32(12, 26) as f32 * px,
        Lang::En => rng.range_f32(12.0, 22.0) * px,
        Lang::Ko => rng.range_f32(10.0, 20.0) * px,
    };

    let n_lines = weighted_lines(rng);
    let with_name = n_lines >= 2 && rng.chance(0.35);
    let body_lines = if with_name { n_lines - 1 } else { n_lines };

    let measure = |s: &str| layout::shape(&face, s, px, false).advance;
    let mut groups: Vec<Group> = Vec::new();
    let mut lines: Vec<(&'static str, Vec<Unit>)> = Vec::new();
    if with_name {
        let mut name = None;
        for _ in 0..32 {
            let n = *rng.pick(lang.names());
            let segs = bank::parse_markup(n);
            if font.covers(&bank::plain_text(&segs)) {
                name = Some(segs);
                break;
            }
        }
        if let Some(segs) = name {
            let mut u = units_for(lang, &segs, &mut groups);
            if lang == Lang::Ja && rng.chance(0.5) {
                u.insert(
                    0,
                    Unit {
                        text: "【".into(),
                        ruby: None,
                        is_space: false,
                    },
                );
                u.push(Unit {
                    text: "】".into(),
                    ruby: None,
                    is_space: false,
                });
            }
            if font.covers(&units_text(&u)) {
                lines.push(("name", u));
            }
        }
    }
    let any = |_: &str| true;
    for l in compose_body(
        lang,
        font,
        rng,
        body_lines,
        max_w,
        &measure,
        &mut groups,
        &any,
    )? {
        lines.push(("body", l));
    }

    // Which ruby groups to show.
    let show_ruby: Vec<bool> = if bucket == Bucket::JaRuby {
        let mut v: Vec<bool> = groups.iter().map(|_| rng.chance(0.6)).collect();
        if !v.is_empty() && !v.iter().any(|b| *b) {
            let i = rng.range_usize(0, v.len() - 1);
            v[i] = true;
        }
        v
    } else {
        vec![false; groups.len()]
    };
    let ruby_px = if bucket == Bucket::JaRuby {
        Some((px * rng.range_f32(0.45, 0.55)).round().max(8.0))
    } else {
        None
    };

    // Styles.
    let (panel, mut text_style, name_fill, bg_kind) = match bucket {
        Bucket::JaOutline | Bucket::EnOutline => {
            let (p, t, n) = outline_style(rng);
            (p, t, n, "busy")
        }
        Bucket::JaPixel => {
            let fill = *rng.pick(&[[16, 24, 96], [0, 0, 0], [20, 60, 30], [60, 20, 70]]);
            let p = PanelStyle {
                fill,
                alpha: 1.0,
                radius: 0.0,
                border: Some(([255, 255, 255], 2.0)),
                aa: false,
            };
            (
                Some(p),
                TextStyle {
                    fill: [255, 255, 255],
                    alpha: 1.0,
                    outline: None,
                    shadow: None,
                    aa: false,
                },
                [255, 230, 120],
                "scene",
            )
        }
        _ => {
            let (p, t, n) = clean_style(rng);
            (Some(p), t, n, "scene")
        }
    };
    if pixel {
        text_style.aa = false;
    }

    // Layout.
    let shaped: Vec<LineLayout> = lines
        .into_iter()
        .map(|(role, units)| {
            let t = units_text(&units);
            LineLayout {
                role,
                units,
                run: layout::shape(&face, &t, px, false),
            }
        })
        .collect();
    let has_ruby = shaped
        .iter()
        .any(|l| l.units.iter().any(|u| u.ruby.is_some_and(|g| show_ruby[g])));
    let ruby_band = match ruby_px {
        Some(r) if has_ruby => (r * 1.15).ceil(),
        _ => 0.0,
    };
    let asc = face.ascender() as f32 * px / upem;
    let desc = -(face.descender() as f32) * px / upem;
    let mut pitch = px * rng.range_f32(1.25, 1.6) + ruby_band;
    if pixel {
        pitch = pitch.round();
    }
    let text_w = shaped.iter().map(|l| l.run.advance).fold(0.0f32, f32::max);
    let text_h = (shaped.len() as f32 - 1.0) * pitch + ruby_band + asc + desc;
    let outline_px = text_style.outline.map(|(_, w)| w).unwrap_or(0.0);
    let (pad_x, pad_y) = (
        (px * rng.range_f32(0.6, 1.4) + outline_px).round(),
        (px * rng.range_f32(0.5, 1.1) + outline_px).round(),
    );
    let extra = (text_w * rng.range_f32(0.0, 0.3)).round();
    let margin = if pixel {
        rng.range_i32(2, 8) as f32
    } else {
        rng.range_i32(4, 24) as f32
    };
    let pw = (text_w + 2.0 * pad_x + extra).ceil();
    let ph = (text_h + 2.0 * pad_y).ceil();
    let (w, h) = ((pw + 2.0 * margin) as u32, (ph + 2.0 * margin) as u32);
    let mut pix = Pixmap::new(w, h).ok_or_else(|| anyhow!("bad canvas {w}x{h}"))?;

    let background = if bg_kind == "busy" {
        render::busy_background(&mut pix, rng)
    } else {
        render::scene_background(&mut pix, rng)
    };
    if let Some(p) = &panel {
        render::draw_panel(&mut pix, margin, margin, pw, ph, p);
        if pixel {
            // Classic double border: a 1 px inner line, 2 px in from the outer one.
            let inner = PanelStyle {
                fill: p.fill,
                alpha: 0.0,
                radius: 0.0,
                border: Some(([200, 200, 200], 1.0)),
                aa: false,
            };
            render::draw_panel(
                &mut pix,
                margin + 4.0,
                margin + 4.0,
                pw - 8.0,
                ph - 8.0,
                &inner,
            );
        }
    }

    // Typewriter reveal over body characters.
    let mut reveal: Option<RevealLabel> = None;
    let mut visible_limit: Vec<Option<u32>> = vec![None; shaped.len()];
    let mut fading: Option<(usize, u32, u32, f32)> = None;
    let mut full_text = None;
    if bucket == Bucket::JaTypewriter {
        let body: Vec<usize> = (0..shaped.len())
            .filter(|i| shaped[*i].role == "body")
            .collect();
        let total: usize = body
            .iter()
            .map(|i| shaped[*i].run.text.chars().count())
            .sum();
        if total >= 2 {
            let k =
                ((total as f32 * rng.range_f32(0.15, 0.92)).round() as usize).clamp(1, total - 1);
            let mut left = k;
            for &i in &body {
                let t = &shaped[i].run.text;
                let n = t.chars().count();
                if left >= n {
                    left -= n;
                    continue;
                }
                let byte = t
                    .char_indices()
                    .nth(left)
                    .map(|(b, _)| b as u32)
                    .unwrap_or(t.len() as u32);
                visible_limit[i] = Some(byte);
                if rng.chance(0.5) {
                    let next_end = t
                        .char_indices()
                        .nth(left + 1)
                        .map(|(b, _)| b as u32)
                        .unwrap_or(t.len() as u32);
                    let a = rng.range_f32(0.12, 0.35);
                    fading = Some((i, byte, next_end, a));
                }
                // Lines after the cut are not shown yet.
                for &j in body.iter().filter(|j| **j > i) {
                    visible_limit[j] = Some(0);
                }
                break;
            }
            full_text = Some(
                body.iter()
                    .map(|i| shaped[*i].run.text.clone())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            let fading_char =
                fading.map(|(i, a, b, _)| shaped[i].run.text[a as usize..b as usize].to_string());
            reveal = Some(RevealLabel {
                visible_chars: k,
                total_chars: total,
                fading_char,
                fading_alpha: fading.map(|f| f.3),
            });
        }
    }

    // Draw lines.
    let x0 = margin + pad_x;
    let y0 = margin + pad_y;
    let mut line_labels = Vec::new();
    let mut ruby_labels = Vec::new();
    for (i, l) in shaped.iter().enumerate() {
        let line_top = y0 + i as f32 * pitch;
        let baseline = (line_top + ruby_band + asc).round();
        let limit = visible_limit[i];
        if limit == Some(0) {
            continue;
        }
        let range = limit.map(|b| (0u32, b));
        let (path, bbox) = layout::run_path(&face, &l.run, x0, baseline, pixel, range);
        let mut st = text_style.clone();
        if l.role == "name" {
            st.fill = name_fill;
        }
        if let Some(p) = &path {
            render::draw_text(&mut pix, p, &st);
        }
        if let Some((fi, a, b, alpha)) = fading
            && fi == i
        {
            let (fp, _) = layout::run_path(&face, &l.run, x0, baseline, pixel, Some((a, b)));
            if let Some(fp) = fp {
                let mut fs = st.clone();
                fs.alpha = alpha;
                render::draw_text(&mut pix, &fp, &fs);
            }
        }
        let visible_text = match limit {
            Some(b) => l.run.text[..b as usize].to_string(),
            None => l.run.text.clone(),
        };
        // Ruby above shown groups.
        let mut ruby_line = String::new();
        if let Some(rpx) = ruby_px {
            let mut byte = 0u32;
            for u in &l.units {
                let ulen = u.text.len() as u32;
                if let Some(g) = u.ruby
                    && show_ruby[g]
                    && let Some((s0, s1)) = layout::char_span(&l.run, byte, byte + ulen)
                {
                    let rr = layout::shape(&face, &groups[g].reading, rpx, false);
                    let rx = x0 + (s0 + s1) / 2.0 - rr.advance / 2.0;
                    let rbase = (line_top + face.ascender() as f32 * rpx / upem).round();
                    let (rp, rb) = layout::run_path(&face, &rr, rx, rbase, false, None);
                    if let Some(rp) = rp {
                        render::draw_text(&mut pix, &rp, &text_style);
                    }
                    let base_bbox = layout::run_path(
                        &face,
                        &l.run,
                        x0,
                        baseline,
                        false,
                        Some((byte, byte + ulen)),
                    )
                    .1;
                    if let (Some(rb), Some(bb)) = (rb, base_bbox) {
                        ruby_labels.push(RubyLabel {
                            line: line_labels.len(),
                            base: groups[g].base.clone(),
                            reading: groups[g].reading.clone(),
                            base_bbox: scale_box(expand(bb, outline_px), pixel_scale as f32),
                            reading_bbox: scale_box(expand(rb, outline_px), pixel_scale as f32),
                        });
                    }
                    ruby_line.push_str(&groups[g].reading);
                }
                byte += ulen;
            }
        }
        if let Some(b) = bbox {
            line_labels.push(LineLabel {
                text: visible_text,
                bbox: scale_box(expand(b, outline_px), pixel_scale as f32),
                role: l.role.into(),
                ruby_text: if ruby_line.is_empty() {
                    None
                } else {
                    Some(ruby_line)
                },
            });
        }
    }

    let mut img = render::to_rgb(&pix);
    if pixel_scale > 1 {
        img = render::upscale_nearest(&img, pixel_scale);
    }
    let probs = match bucket {
        Bucket::JaPixel => AugProbs {
            resample: 0.0,
            blur: 0.0,
            noise: 0.0,
            noise_max: 4.0,
            jpeg: 0.15,
        },
        Bucket::JaOutline | Bucket::EnOutline => AugProbs {
            resample: 0.2,
            blur: 0.1,
            noise: 0.5,
            noise_max: 12.0,
            jpeg: 0.3,
        },
        _ => AugProbs {
            resample: 0.2,
            blur: 0.1,
            noise: 0.15,
            noise_max: 6.0,
            jpeg: 0.25,
        },
    };
    let (img, aug) = render::augment(img, rng, probs)?;
    let label = finish_label(
        bucket,
        seed,
        font,
        px * pixel_scale as f32,
        pixel_scale,
        false,
        &img,
        line_labels,
        ruby_labels,
        full_text,
        StyleLabel {
            background: background.into(),
            panel,
            text: text_style,
            name_fill: Some(name_fill),
            line_pitch: pitch * pixel_scale as f32,
            ruby_px,
            reveal,
        },
        aug,
    );
    Ok((img, label))
}

fn render_vertical(
    fonts: &FontSet,
    bucket: Bucket,
    seed: u64,
    rng: &mut Rng,
) -> Result<(RgbImage, Label)> {
    let font = pick_font(fonts, Role::JaVertical, rng)?;
    let face = font.face()?;
    let px = rng.range_i32(18, 40) as f32;
    let max_h = rng.range_i32(6, 14) as f32 * px;
    let cols = weighted_lines(rng);
    let measure = |s: &str| layout::shape(&face, s, px, true).advance;
    let mut groups = Vec::new();
    // Vertical boxes avoid Latin letters and digits (they would need rotation rules).
    let no_ascii = |s: &str| s.chars().all(|c| !c.is_ascii());
    let lines = compose_body(
        Lang::Ja,
        font,
        rng,
        cols,
        max_h,
        &measure,
        &mut groups,
        &no_ascii,
    )?;
    let runs: Vec<ShapedRun> = lines
        .iter()
        .map(|u| layout::shape(&face, &units_text(u), px, true))
        .collect();

    let pitch = px * rng.range_f32(1.35, 1.8);
    let block_w = (runs.len() as f32 - 1.0) * pitch + px;
    let block_h = runs.iter().map(|r| r.advance).fold(0.0f32, f32::max);
    let bubble = rng.chance(0.55);
    let margin = rng.range_i32(4, 20) as f32;
    let (w, h, bx, by, style_bg, panel, text) = if bubble {
        let rx = block_w / 2.0 * 1.5 + px * 0.5;
        let ry = block_h / 2.0 * 1.45 + px * 0.5;
        let (w, h) = (
            (2.0 * rx + 2.0 * margin).ceil(),
            (2.0 * ry + 2.0 * margin).ceil(),
        );
        let text = TextStyle {
            fill: [10, 10, 10],
            alpha: 1.0,
            outline: None,
            shadow: None,
            aa: true,
        };
        (
            w,
            h,
            w / 2.0 - block_w / 2.0,
            h / 2.0 - block_h / 2.0,
            "bubble",
            None,
            text,
        )
    } else {
        let (panel, text, _) = clean_style(rng);
        let pad = (px * rng.range_f32(0.6, 1.2)).round();
        let (pw, ph) = ((block_w + 2.0 * pad).ceil(), (block_h + 2.0 * pad).ceil());
        (
            pw + 2.0 * margin,
            ph + 2.0 * margin,
            margin + pad,
            margin + pad,
            "scene",
            Some(panel),
            text,
        )
    };
    let mut pix = Pixmap::new(w as u32, h as u32).ok_or_else(|| anyhow!("bad canvas"))?;
    let background = if bubble {
        // Mid-grey "page" behind a white speech bubble.
        render::scene_background(&mut pix, rng);
        let g = rng.range_i32(90, 200) as u8;
        let page = PanelStyle {
            fill: [g, g, g],
            alpha: rng.range_f32(0.6, 0.95),
            radius: 0.0,
            border: None,
            aa: true,
        };
        render::draw_panel(&mut pix, 0.0, 0.0, w, h, &page);
        let rx = w / 2.0 - margin;
        let ry = h / 2.0 - margin;
        render::draw_ellipse(
            &mut pix,
            w / 2.0,
            h / 2.0,
            rx,
            ry,
            [255, 255, 255],
            Some(([0, 0, 0], rng.range_f32(1.5, 3.5))),
        );
        style_bg
    } else {
        render::scene_background(&mut pix, rng);
        if let Some(p) = &panel {
            render::draw_panel(
                &mut pix,
                margin,
                margin,
                w - 2.0 * margin,
                h - 2.0 * margin,
                p,
            );
        }
        style_bg
    };

    let mut line_labels = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        // Columns run right to left.
        let cx = (bx + block_w - px / 2.0 - i as f32 * pitch).round();
        let (path, bbox) = layout::run_path(&face, run, cx, by.round(), false, None);
        if let Some(p) = &path {
            render::draw_text(&mut pix, p, &text);
        }
        if let Some(b) = bbox {
            line_labels.push(LineLabel {
                text: run.text.clone(),
                bbox: b,
                role: "body".into(),
                ruby_text: None,
            });
        }
    }
    let img = render::to_rgb(&pix);
    let probs = AugProbs {
        resample: 0.2,
        blur: 0.1,
        noise: 0.15,
        noise_max: 6.0,
        jpeg: 0.2,
    };
    let (img, aug) = render::augment(img, rng, probs)?;
    let label = finish_label(
        bucket,
        seed,
        font,
        px,
        1,
        true,
        &img,
        line_labels,
        Vec::new(),
        None,
        StyleLabel {
            background: background.into(),
            panel,
            text,
            name_fill: None,
            line_pitch: pitch,
            ruby_px: None,
            reveal: None,
        },
        aug,
    );
    Ok((img, label))
}

#[allow(clippy::too_many_arguments)]
fn finish_label(
    bucket: Bucket,
    seed: u64,
    font: &LoadedFont,
    font_px: f32,
    pixel_scale: u32,
    vertical: bool,
    img: &RgbImage,
    lines: Vec<LineLabel>,
    ruby: Vec<RubyLabel>,
    full_text: Option<String>,
    style: StyleLabel,
    aug: AugLabel,
) -> Label {
    let text = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut wf = Vec::new();
    for l in &lines {
        if let Some(r) = &l.ruby_text {
            wf.push(r.clone());
        }
        wf.push(l.text.clone());
    }
    let mut lines = lines;
    for l in &mut lines {
        l.bbox = l.bbox.map(|v| (v * 10.0).round() / 10.0);
    }
    Label {
        id: String::new(),
        file: String::new(),
        bucket: bucket.name().into(),
        lang: bucket.lang().code().into(),
        seed,
        generator: GENERATOR.into(),
        font: font_label(font),
        font_px,
        pixel_scale,
        vertical,
        width: img.width(),
        height: img.height(),
        text,
        text_with_furigana: wf.join("\n"),
        full_text,
        lines,
        ruby,
        style,
        aug,
        png_sha256: String::new(),
    }
}
