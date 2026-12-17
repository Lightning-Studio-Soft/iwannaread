//! Text shaping (rustybuzz), glyph placement and line wrapping.

use rustybuzz::{Direction, Face, UnicodeBuffer, ttf_parser};
use tiny_skia::{Path, PathBuilder};

/// Axis-aligned box in pixels: [x0, y0, x1, y1].
pub type BBox = [f32; 4];

pub fn bbox_union(a: Option<BBox>, b: BBox) -> BBox {
    match a {
        None => b,
        Some(a) => [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ],
    }
}

#[derive(Clone, Debug)]
pub struct PlacedGlyph {
    pub gid: ttf_parser::GlyphId,
    /// Screen position of the glyph's outline origin, relative to the run origin.
    pub x: f32,
    pub y: f32,
    /// Byte offset of the first character this glyph belongs to.
    pub cluster: u32,
    /// Pen interval along the flow direction, relative to the run origin.
    pub pen_start: f32,
    pub pen_end: f32,
}

#[derive(Clone, Debug)]
pub struct ShapedRun {
    pub text: String,
    pub glyphs: Vec<PlacedGlyph>,
    /// Total advance along the flow direction, in pixels.
    pub advance: f32,
    pub scale: f32,
}

/// Shape `text` at `px` pixels per em. Horizontal runs have their origin on
/// the baseline at the left edge; vertical runs at the column centre, top.
pub fn shape(face: &Face, text: &str, px: f32, vertical: bool) -> ShapedRun {
    let mut buf = UnicodeBuffer::new();
    buf.push_str(text);
    buf.guess_segment_properties();
    if vertical {
        buf.set_direction(Direction::TopToBottom);
    } else {
        buf.set_direction(Direction::LeftToRight);
    }
    let out = rustybuzz::shape(face, &[], buf);
    let s = px / face.units_per_em() as f32;
    let mut glyphs = Vec::with_capacity(out.len());
    let (mut pen_x, mut pen_y) = (0i32, 0i32);
    for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
        let gx = (pen_x + pos.x_offset) as f32 * s;
        let gy = -((pen_y + pos.y_offset) as f32) * s;
        let (start, end) = if vertical {
            (-(pen_y as f32) * s, -((pen_y + pos.y_advance) as f32) * s)
        } else {
            (pen_x as f32 * s, (pen_x + pos.x_advance) as f32 * s)
        };
        glyphs.push(PlacedGlyph {
            gid: ttf_parser::GlyphId(info.glyph_id as u16),
            x: gx,
            y: gy,
            cluster: info.cluster,
            pen_start: start,
            pen_end: end,
        });
        pen_x += pos.x_advance;
        pen_y += pos.y_advance;
    }
    let advance = if vertical {
        -(pen_y as f32) * s
    } else {
        pen_x as f32 * s
    };
    ShapedRun {
        text: text.to_string(),
        glyphs,
        advance,
        scale: s,
    }
}

struct Builder<'a> {
    pb: &'a mut PathBuilder,
    ox: f32,
    oy: f32,
    s: f32,
}

impl ttf_parser::OutlineBuilder for Builder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(self.ox + x * self.s, self.oy - y * self.s);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(self.ox + x * self.s, self.oy - y * self.s);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(
            self.ox + x1 * self.s,
            self.oy - y1 * self.s,
            self.ox + x * self.s,
            self.oy - y * self.s,
        );
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(
            self.ox + x1 * self.s,
            self.oy - y1 * self.s,
            self.ox + x2 * self.s,
            self.oy - y2 * self.s,
            self.ox + x * self.s,
            self.oy - y * self.s,
        );
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// Glyph outlines of a run placed at (ox, oy), plus the ink bounding box.
/// `snap` rounds glyph origins to whole pixels (pixel fonts).
/// `range` limits drawing to glyphs whose cluster byte offset lies in [lo, hi).
pub fn run_path(
    face: &Face,
    run: &ShapedRun,
    ox: f32,
    oy: f32,
    snap: bool,
    range: Option<(u32, u32)>,
) -> (Option<Path>, Option<BBox>) {
    let mut pb = PathBuilder::new();
    let mut bbox: Option<BBox> = None;
    for g in &run.glyphs {
        if let Some((lo, hi)) = range
            && (g.cluster < lo || g.cluster >= hi)
        {
            continue;
        }
        let (mut gx, mut gy) = (ox + g.x, oy + g.y);
        if snap {
            gx = gx.round();
            gy = gy.round();
        }
        let mut b = Builder {
            pb: &mut pb,
            ox: gx,
            oy: gy,
            s: run.scale,
        };
        if let Some(r) = face.outline_glyph(g.gid, &mut b) {
            let gb = [
                gx + r.x_min as f32 * run.scale,
                gy - r.y_max as f32 * run.scale,
                gx + r.x_max as f32 * run.scale,
                gy - r.y_min as f32 * run.scale,
            ];
            bbox = Some(bbox_union(bbox, gb));
        }
    }
    (pb.finish(), bbox)
}

/// Pen interval [start, end) covered by the characters at byte range
/// [byte_start, byte_end) of the run's text.
pub fn char_span(run: &ShapedRun, byte_start: u32, byte_end: u32) -> Option<(f32, f32)> {
    let mut span: Option<(f32, f32)> = None;
    for g in &run.glyphs {
        if g.cluster >= byte_start && g.cluster < byte_end {
            span = Some(match span {
                None => (g.pen_start, g.pen_end),
                Some((a, b)) => (a.min(g.pen_start), b.max(g.pen_end)),
            });
        }
    }
    span
}

/// Characters that may not start a line (Japanese kinsoku shori).
const NO_START: &str =
    "、。，．・：；？！ー…」』）〕］｝〉》ゃゅょっぁぃぅぇぉゎャュョッァィゥェォヮ!?,.)]";
/// Characters that may not end a line.
const NO_END: &str = "「『（〔［｛〈《(";

#[derive(Clone, Debug)]
pub struct Unit {
    pub text: String,
    /// Index of the ruby group this unit is, if any.
    pub ruby: Option<usize>,
    pub is_space: bool,
}

/// Greedy line breaking over units with a width function. Japanese text
/// passes one unit per character (ruby groups whole); Latin and Hangul pass
/// words and spaces.
pub fn wrap(units: &[Unit], max: f32, width: &dyn Fn(&str) -> f32) -> Vec<Vec<Unit>> {
    let mut lines: Vec<Vec<Unit>> = Vec::new();
    let mut cur: Vec<Unit> = Vec::new();
    let line_text = |l: &[Unit]| l.iter().map(|u| u.text.as_str()).collect::<String>();
    for u in units {
        if u.is_space && cur.is_empty() {
            continue;
        }
        let mut trial = cur.clone();
        trial.push(u.clone());
        let w = width(line_text(&trial).trim_end());
        if w <= max || cur.is_empty() {
            cur = trial;
            continue;
        }
        // Overflow: break before `u`, honouring kinsoku.
        let first = u.text.chars().next().unwrap_or(' ');
        if NO_START.contains(first) {
            // Hang the punctuation on the current line.
            cur.push(u.clone());
            continue;
        }
        if u.is_space {
            lines.push(trim_spaces(std::mem::take(&mut cur)));
            continue;
        }
        let mut next = Vec::new();
        while let Some(last) = cur.last() {
            let lc = last.text.chars().last().unwrap_or(' ');
            if NO_END.contains(lc) && cur.len() > 1 {
                next.insert(0, cur.pop().unwrap_or_else(|| unreachable!()));
            } else {
                break;
            }
        }
        lines.push(trim_spaces(std::mem::take(&mut cur)));
        next.push(u.clone());
        cur = next;
    }
    if !cur.is_empty() {
        lines.push(trim_spaces(cur));
    }
    lines.retain(|l| !l.is_empty());
    lines
}

fn trim_spaces(mut l: Vec<Unit>) -> Vec<Unit> {
    while l.last().is_some_and(|u| u.is_space) {
        l.pop();
    }
    while l.first().is_some_and(|u| u.is_space) {
        l.remove(0);
    }
    l
}

/// Split Latin/Hangul text into word and space units.
pub fn word_units(text: &str) -> Vec<Unit> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c == ' ' {
            if !word.is_empty() {
                out.push(Unit {
                    text: std::mem::take(&mut word),
                    ruby: None,
                    is_space: false,
                });
            }
            out.push(Unit {
                text: " ".into(),
                ruby: None,
                is_space: true,
            });
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        out.push(Unit {
            text: word,
            ruby: None,
            is_space: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<Unit> {
        s.chars()
            .map(|c| Unit {
                text: c.to_string(),
                ruby: None,
                is_space: false,
            })
            .collect()
    }

    fn join(lines: &[Vec<Unit>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.iter().map(|u| u.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn wraps_by_width_and_hangs_punctuation() {
        let w = |s: &str| s.chars().count() as f32;
        let lines = wrap(&chars("あいうえお。かきく"), 5.0, &w);
        assert_eq!(join(&lines), vec!["あいうえお。", "かきく"]);
    }

    #[test]
    fn opening_bracket_moves_down() {
        let w = |s: &str| s.chars().count() as f32;
        let lines = wrap(&chars("あいう「えお」"), 4.0, &w);
        assert_eq!(join(&lines), vec!["あいう", "「えお」"]);
    }

    #[test]
    fn words_wrap_at_spaces() {
        let w = |s: &str| s.chars().count() as f32;
        let lines = wrap(&word_units("the quick brown fox"), 10.0, &w);
        assert_eq!(join(&lines), vec!["the quick", "brown fox"]);
    }
}
