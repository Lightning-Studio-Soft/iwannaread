//! Pure functions over OCR lines and pixels: speaker detection for dialogue
//! boxes, grouping lines into blocks with an alignment, and sampling a
//! block's fill and text colour. No capture, no threads; unit-tested here.

use iwr_bus::Align;
use iwr_core::Rect;
use iwr_vision::OcrLine;
use iwr_vision::text::join_lines;

/// A dialogue box read as speaker plus line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogueText {
    pub speaker: Option<String>,
    pub text: String,
}

/// Longest name (characters, brackets removed) still taken for a speaker.
pub const SPEAKER_MAX_CHARS: usize = 10;

/// Brackets name boxes put around speakers: 【葵】, 「葵」, [Aoi], (Aoi).
const NAME_BRACKETS: &[char] = &[
    '【', '】', '「', '」', '『', '』', '[', ']', '(', ')', '（', '）', '〔', '〕', '<', '>', '〈',
    '〉', '《', '》', ':', '：',
];

fn strip_name(s: &str) -> String {
    s.trim().trim_matches(NAME_BRACKETS).trim().to_owned()
}

/// Read a dialogue box: when its first line is a short line above the rest,
/// narrower than them and not a sentence, it is the speaker's name.
/// `lines` are in reading order (top to bottom for horizontal text).
pub fn split_speaker(lines: &[OcrLine]) -> DialogueText {
    let texts =
        |ls: &[OcrLine]| join_lines(&ls.iter().map(|l| l.text.as_str()).collect::<Vec<_>>());
    if let [first, rest @ ..] = lines
        && !rest.is_empty()
        && !first.vertical
    {
        let name = strip_name(&first.text);
        let chars = name.chars().count();
        let widest = rest.iter().map(|l| l.bbox.width).fold(0.0_f32, f32::max);
        let above = first.bbox.bottom() <= rest[0].bbox.y + 0.25 * first.bbox.height;
        let sentence = first
            .text
            .trim_end()
            .ends_with(['。', '！', '？', '!', '?', '.', '…', '、', ',']);
        if chars > 0
            && chars <= SPEAKER_MAX_CHARS
            && above
            && !sentence
            && first.bbox.width < 0.6 * widest
        {
            return DialogueText {
                speaker: Some(name),
                text: texts(rest),
            };
        }
    }
    DialogueText {
        speaker: None,
        text: texts(lines),
    }
}

/// Subtitle mode: a read's dialogue lines, and the rows of UI labels read
/// with them. When the read has Japanese in it, a line with none that is a
/// text of its own (not stacked with a Japanese line as [`group_lines`]
/// stacks a paragraph, nor on a Japanese line's row) is a label: a visual
/// novel's quick menu under the box ("Auto Skip Log Save Load Menu") was
/// joined to every line, and two lines sharing that suffix scored as
/// duplicates. A speaker's name above the line ([Aoi]) stays. A read with no
/// Japanese is all dialogue: English text through a capture card is shown as
/// read. Returns (dialogue, labels), each in reading order.
pub fn split_labels(lines: &[OcrLine]) -> (Vec<OcrLine>, Vec<OcrLine>) {
    let japanese: Vec<bool> = lines
        .iter()
        .map(|l| iwr_translate::has_japanese(&l.text))
        .collect();
    if !japanese.iter().any(|&j| j) {
        return (lines.to_vec(), Vec::new());
    }
    let rects: Vec<Rect> = lines.iter().map(|l| l.bbox).collect();
    let mut with_japanese = vec![false; lines.len()];
    for group in group_lines(&rects) {
        if group.iter().any(|&i| japanese[i]) {
            for i in group {
                with_japanese[i] = true;
            }
        }
    }
    // On a Japanese line's row (its column, for vertical text): an English
    // word the detector boxed apart from the sentence around it.
    let beside = |i: usize| {
        lines.iter().zip(&japanese).any(|(j, &is_j)| {
            let (a, b) = (&lines[i].bbox, &j.bbox);
            let overlap = if j.vertical {
                a.right().min(b.right()) - a.x.max(b.x)
            } else {
                a.bottom().min(b.bottom()) - a.y.max(b.y)
            };
            let size = if j.vertical {
                a.width.min(b.width)
            } else {
                a.height.min(b.height)
            };
            is_j && overlap >= 0.5 * size
        })
    };
    let mut label: Vec<bool> = (0..lines.len())
        .map(|i| !(japanese[i] || with_japanese[i] || beside(i)))
        .collect();
    // The first line, taken for a label, may be the speaker's name.
    if label.first() == Some(&true) {
        let named: Vec<OcrLine> = lines
            .iter()
            .zip(&label)
            .enumerate()
            .filter(|&(i, (_, &is_label))| i == 0 || !is_label)
            .map(|(_, (l, _))| l.clone())
            .collect();
        if split_speaker(&named).speaker.is_some() {
            label[0] = false;
        }
    }
    let (labels, dialogue): (Vec<_>, Vec<_>) = lines
        .iter()
        .zip(&label)
        .partition(|&(_, &is_label)| is_label);
    let strip = |v: Vec<(&OcrLine, &bool)>| v.into_iter().map(|(l, _)| l.clone()).collect();
    (strip(dialogue), strip(labels))
}

/// Group lines into blocks. Two lines join a block when they are stacked
/// closely (gap at most 0.6 line heights), have similar heights (ratio at
/// least 0.75) and overlap horizontally. Returns line indices per block, each
/// block in reading order, blocks ordered by their first line.
pub fn group_lines(rects: &[Rect]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by(|&a, &b| {
        rects[a]
            .y
            .total_cmp(&rects[b].y)
            .then(rects[a].x.total_cmp(&rects[b].x))
    });
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let r = rects[i];
        let joins = |b: &Vec<usize>| {
            let Some(&last) = b.last() else { return false };
            let l = rects[last];
            let (h0, h1) = (l.height.max(1.0), r.height.max(1.0));
            let ratio = h0.min(h1) / h0.max(h1);
            let gap = r.y - l.bottom();
            let overlap = l.right().min(r.right()) - l.x.max(r.x);
            ratio >= 0.75 && gap <= 0.6 * h0.max(h1) && gap >= -0.5 * h0.min(h1) && overlap > 0.0
        };
        match blocks.iter_mut().find(|b| joins(b)) {
            Some(b) => b.push(i),
            None => blocks.push(vec![i]),
        }
    }
    blocks
}

/// The narrowest column, as a share of the widest, that still joins a
/// column beside it. The detector's boxes of one bubble's columns differ by
/// a quarter: on the Manga preset's page "この手紙" was 64 px wide and
/// "だれが書いたの？" 86 (0.74). A ruby column is about a third.
pub const COLUMN_WIDTHS: f32 = 0.6;

/// Group lines into blocks, vertical (tategaki) columns too: horizontal
/// lines as [`group_lines`] does; a column joins the block of the column on
/// its right when the two stand close side by side (gap at most one column
/// width: columns stand further apart than lines), have similar widths
/// (ratio at least [`COLUMN_WIDTHS`]) and overlap vertically. A vertical
/// block is in reading order, right to left; a line and a column never
/// share a block. `vertical[i]` belongs to line `i`.
pub fn group_text(rects: &[Rect], vertical: &[bool]) -> Vec<Vec<usize>> {
    let is_vertical = |i: usize| vertical.get(i).copied().unwrap_or(false);
    let across: Vec<usize> = (0..rects.len()).filter(|&i| !is_vertical(i)).collect();
    let mut columns: Vec<usize> = (0..rects.len()).filter(|&i| is_vertical(i)).collect();
    let mut blocks: Vec<Vec<usize>> =
        group_lines(&across.iter().map(|&i| rects[i]).collect::<Vec<_>>())
            .into_iter()
            .map(|g| g.into_iter().map(|k| across[k]).collect())
            .collect();
    columns.sort_by(|&a, &b| {
        rects[b]
            .right()
            .total_cmp(&rects[a].right())
            .then(rects[a].y.total_cmp(&rects[b].y))
    });
    let mut vblocks: Vec<Vec<usize>> = Vec::new();
    for i in columns {
        let r = rects[i];
        let joins = |b: &Vec<usize>| {
            let Some(&last) = b.last() else { return false };
            let l = rects[last];
            let (w0, w1) = (l.width.max(1.0), r.width.max(1.0));
            let ratio = w0.min(w1) / w0.max(w1);
            let gap = l.x - r.right();
            let overlap = l.bottom().min(r.bottom()) - l.y.max(r.y);
            ratio >= COLUMN_WIDTHS && gap <= w0.max(w1) && gap >= -0.5 * w0.min(w1) && overlap > 0.0
        };
        match vblocks.iter_mut().find(|b| joins(b)) {
            Some(b) => b.push(i),
            None => vblocks.push(vec![i]),
        }
    }
    blocks.extend(vblocks);
    blocks
}

/// Lines drawn differently are different texts, however close: split each
/// group (lines in reading order) where a line's colours turn over (dark
/// text on light against light on dark) or its background changes a lot. A
/// speaker's name plate (dark on a light plate) sat right on a game's dialogue
/// box (white on dark), and the two were translated as one ("Kirishima
/// Soma, Rio. Don't engage with him."). `colours[i]` belongs to line `i`.
pub fn split_by_colour(
    groups: Vec<Vec<usize>>,
    colours: &[Option<BlockColours>],
) -> Vec<Vec<usize>> {
    let lum = |c: [f32; 4]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let differ = |a: &BlockColours, b: &BlockColours| {
        let fills: f32 = (0..3).map(|k| (a.fill[k] - b.fill[k]).abs()).sum();
        let light_on_dark = |c: &BlockColours| c.text.map(|t| lum(t) > lum(c.fill));
        let turned = matches!(
            (light_on_dark(a), light_on_dark(b)),
            (Some(x), Some(y)) if x != y
        );
        turned || fills > SPLIT_FILL
    };
    let mut out = Vec::new();
    for group in groups {
        let mut run: Vec<usize> = Vec::new();
        for i in group {
            let split = run.last().is_some_and(|&j| {
                matches!((&colours.get(j).copied().flatten(), &colours.get(i).copied().flatten()),
                    (Some(a), Some(b)) if differ(a, b))
            });
            if split {
                out.push(std::mem::take(&mut run));
            }
            run.push(i);
        }
        if !run.is_empty() {
            out.push(run);
        }
    }
    out
}

/// Backgrounds this far apart (sum of RGB, 0..3) are different boxes.
const SPLIT_FILL: f32 = 0.6;

/// Boxes the detector split out of one text line: they overlap vertically by
/// at least 60% of the smaller box, and are at most 0.8 line heights apart
/// horizontally (glyphs with gaps, such as pixel-font kana, split this way).
/// Returns groups of indices, each sorted left to right; singletons included.
pub fn same_line_groups(rects: &[Rect]) -> Vec<Vec<usize>> {
    let n = rects.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (rects[i], rects[j]);
            let v = a.bottom().min(b.bottom()) - a.y.max(b.y);
            let gap = a.x.max(b.x) - a.right().min(b.right());
            let h = a.height.max(b.height);
            if v >= 0.6 * a.height.min(b.height) && gap <= 0.8 * h {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                parent[ri] = rj;
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut index: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        let g = *index.entry(r).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    for g in &mut groups {
        g.sort_by(|&a, &b| rects[a].x.total_cmp(&rects[b].x));
    }
    groups
}

/// `r` grown by `dx` on the left and right and `dy` on the top and bottom,
/// clipped to `bounds`.
pub fn pad(r: &Rect, dx: f32, dy: f32, bounds: &Rect) -> Rect {
    let x0 = (r.x - dx).max(bounds.x);
    let y0 = (r.y - dy).max(bounds.y);
    let x1 = (r.right() + dx).min(bounds.right());
    let y1 = (r.bottom() + dy).min(bounds.bottom());
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// The smallest rectangle around `rects`.
pub fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Rect::new(
            x,
            y,
            a.right().max(b.right()) - x,
            a.bottom().max(b.bottom()) - y,
        )
    })
}

/// How a block's lines are aligned. Several lines: whichever of left edges,
/// centres or right edges agree best (within half a line height), else left.
/// A single line gives no evidence; it is centred in its own box, which is
/// exactly where the original was.
pub fn alignment(rects: &[Rect]) -> Align {
    if rects.len() < 2 {
        return Align::Center;
    }
    let spread = |f: &dyn Fn(&Rect) -> f32| {
        let v: Vec<f32> = rects.iter().map(f).collect();
        let lo = v.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        hi - lo
    };
    let tol = 0.5 * rects.iter().map(|r| r.height).sum::<f32>() / rects.len() as f32;
    let left = spread(&|r| r.x);
    let centre = spread(&|r| r.x + r.width / 2.0);
    let right = spread(&|r| r.right());
    let best = left.min(centre).min(right);
    if best > tol || best == left {
        Align::Left
    } else if best == centre {
        Align::Center
    } else {
        Align::Right
    }
}

fn median(v: &mut [u8]) -> u8 {
    if v.is_empty() {
        return 0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable(mid).1
}

/// Sampled colours of one block, RGBA in 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockColours {
    /// The colour behind the glyphs: the median of the block's pixels, most
    /// of which are background. This is what hides the original.
    pub fill: [f32; 4],
    /// The median colour of the block's pixels that differ most from the
    /// fill (the glyphs), when they stand out at all.
    pub text: Option<[f32; 4]>,
    /// The background is one flat colour (a text box, a chip), so an opaque
    /// fill of `fill` is seamless; otherwise (art, gradients) blur it.
    pub uniform: bool,
}

/// How far a background pixel may stray from the fill and still count as
/// the same flat colour (sum of RGB differences).
const FLAT_TOLERANCE: u32 = 24;

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3)
        .map(|c| (a[c] as i32 - b[c] as i32).unsigned_abs())
        .sum()
}

/// Sample a block's colours. `rect` is in pixels of an image of
/// `width`×`height`; `px(x, y)` returns the pixel as RGB.
///
/// The fill comes from inside the block, not from a ring around it: a ring
/// around a tight box on a small chip reaches past the chip (Phase 1 found a
/// purple fill on a dark lyric chip that way), while inside the box the
/// background is exactly what sits behind the glyphs.
pub fn sample_colours(
    rect: &Rect,
    width: u32,
    height: u32,
    px: impl Fn(u32, u32) -> [u8; 3],
) -> Option<BlockColours> {
    let (w, h) = (width as i64, height as i64);
    let clamp = |v: f32, hi: i64| (v.round() as i64).clamp(0, hi);
    let (x0, y0) = (clamp(rect.x, w), clamp(rect.y, h));
    let (x1, y1) = (clamp(rect.right(), w), clamp(rect.bottom(), h));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step = (((x1 - x0) * (y1 - y0)) as f64 / 40_000.0).sqrt().max(1.0) as usize;
    let mut pixels: Vec<[u8; 3]> = Vec::new();
    for y in (y0..y1).step_by(step) {
        for x in (x0..x1).step_by(step) {
            pixels.push(px(x as u32, y as u32));
        }
    }
    let mut ch: [Vec<u8>; 3] = Default::default();
    for p in &pixels {
        for c in 0..3 {
            ch[c].push(p[c]);
        }
    }
    let fill = [median(&mut ch[0]), median(&mut ch[1]), median(&mut ch[2])];
    let mut by_distance: Vec<([u8; 3], u32)> =
        pixels.iter().map(|p| (*p, distance(*p, fill))).collect();
    by_distance.sort_by_key(|e| std::cmp::Reverse(e.1));
    // Glyph pixels: the 15% farthest from the fill.
    let top = &by_distance[..(by_distance.len() * 15 / 100).max(1).min(by_distance.len())];
    let text = (top.first().is_some_and(|e| e.1 >= 60)).then(|| {
        let mut ch: [Vec<u8>; 3] = Default::default();
        for (p, _) in top {
            for c in 0..3 {
                ch[c].push(p[c]);
            }
        }
        rgba([median(&mut ch[0]), median(&mut ch[1]), median(&mut ch[2])])
    });
    // Flat: the closest 60% of the pixels (background, glyph-free even for
    // dense CJK) all sit within the tolerance of the fill.
    let background = &by_distance[by_distance.len() * 40 / 100..];
    let uniform = background.iter().all(|e| e.1 <= FLAT_TOLERANCE);
    Some(BlockColours {
        fill: rgba(fill),
        text,
        uniform,
    })
}

/// The plate a one-line text sits on when the plate is not one flat colour
/// (a game's story screens: the speaker's name on a light, textured, slanted
/// plate with a thin dark border), in pixels. Five rows (and five columns)
/// clear of the glyphs are each followed outwards from `rect` (the text,
/// frame pixels) while they stay near the text's background
/// (`colours.fill`); a row ends at its first run of `PLATE_EDGE` pixels that
/// are not (a border, or what is beyond the plate), so single speckles pass
/// and a thin border stops it even against a wall of the plate's colour.
/// Each side is the median of its rows. `None` unless three rows close on
/// every side within `PLATE_REACH` line heights above and below and as many
/// text widths beside: a dialogue box or the open picture is no plate.
pub fn plate(
    rect: &Rect,
    line_height: f32,
    bounds: &Rect,
    colours: &BlockColours,
    px: impl Fn(u32, u32) -> [u8; 3],
) -> Option<Rect> {
    let to_u8 = |c: [f32; 4]| [0, 1, 2].map(|k| (c[k].clamp(0.0, 1.0) * 255.0).round() as u8);
    let (fill, ink) = (to_u8(colours.fill), to_u8(colours.text?));
    // Near the background: within 40% of the way to the text's colour.
    let tol = (distance(fill, ink) as f32 * 0.4).max(48.0) as u32;
    let near = |x: f32, y: f32| {
        x >= bounds.x
            && y >= bounds.y
            && x < bounds.right()
            && y < bounds.bottom()
            && distance(px(x as u32, y as u32), fill) <= tol
    };
    // From `start` by `step`: the last position near the background before
    // the first run of `PLATE_EDGE` that are not, or `None` at `limit`.
    let edge = |start: f32, step: f32, limit: f32, member: &dyn Fn(f32) -> bool| {
        let (mut at, mut last, mut miss) = (start, None, 0u32);
        while (limit - at) * step > 0.0 {
            if member(at) {
                last = Some(at);
                miss = 0;
            } else {
                miss += 1;
                if miss >= PLATE_EDGE {
                    return Some(last.unwrap_or(start - step));
                }
            }
            at += step;
        }
        None
    };
    // One side: the median of five lines' edges, if three of them close.
    let side = |lines: [f32; 5], walk: &dyn Fn(f32) -> Option<f32>| {
        let mut found: Vec<f32> = lines.iter().filter_map(|&l| walk(l)).collect();
        if found.len() < 3 {
            return None;
        }
        found.sort_by(f32::total_cmp);
        Some(found[found.len() / 2])
    };
    let five =
        |from: f32, to: f32| [0, 1, 2, 3, 4].map(|i| from + (to - from) * (i as f32 + 0.5) / 5.0);
    let rows = five(
        rect.y + 0.15 * rect.height,
        rect.bottom() - 0.15 * rect.height,
    );
    let reach_x = PLATE_REACH * rect.width;
    let left = side(rows, &|y| {
        edge(rect.x - 1.0, -1.0, rect.x - reach_x, &|x| near(x, y))
    })?;
    let right = side(rows, &|y| {
        edge(rect.right(), 1.0, rect.right() + reach_x, &|x| near(x, y))
    })?;
    let cols = five(rect.x + 0.1 * rect.width, rect.right() - 0.1 * rect.width);
    let reach_y = PLATE_REACH * line_height;
    let top = side(cols, &|x| {
        edge(rect.y - 1.0, -1.0, rect.y - reach_y, &|y| near(x, y))
    })?;
    let bottom = side(cols, &|x| {
        edge(rect.bottom(), 1.0, rect.bottom() + reach_y, &|y| near(x, y))
    })?;
    let (l, t) = (left.min(rect.x), top.min(rect.y));
    let (r, b) = (
        (right + 1.0).max(rect.right()),
        (bottom + 1.0).max(rect.bottom()),
    );
    // A plate holds one line: taller than two and it is a text box.
    (b - t <= 2.0 * line_height.max(1.0) + rect.height).then(|| Rect::new(l, t, r - l, b - t))
}

/// How far a plate may reach beyond its text: line heights above and below,
/// text widths to either side.
const PLATE_REACH: f32 = 2.0;
/// Pixels in a row, not near the background, that end a plate: its border.
/// A lone speckle is one.
const PLATE_EDGE: u32 = 2;

/// How far the flat `fill` colour around `rect` extends, in pixels: the box
/// the translation may use on a flat background (the whole chip or text box,
/// not just the original glyphs), never beyond `bounds`. Scans outwards from
/// each edge along its glyph-free margin rows or columns and stops at the
/// first pixel that leaves the fill's colour on any of them.
pub fn flat_room(
    rect: &Rect,
    bounds: &Rect,
    fill: [f32; 4],
    px: impl Fn(u32, u32) -> [u8; 3],
) -> Rect {
    let f = [
        (fill[0] * 255.0).round() as u8,
        (fill[1] * 255.0).round() as u8,
        (fill[2] * 255.0).round() as u8,
    ];
    let flat = |x: f32, y: f32| distance(px(x as u32, y as u32), f) <= FLAT_TOLERANCE;
    // Scan along the block's margin rows and columns (just inside its
    // edges), which are glyph-free: rows through the text would stop at the
    // first glyph the detector missed, leaving it visible.
    let rows = [rect.y + 1.0, rect.bottom() - 2.0];
    let cols = [rect.x + 1.0, rect.right() - 2.0];
    let mut left = rect.x;
    while left - 1.0 >= bounds.x && rows.iter().all(|&y| flat(left - 1.0, y)) {
        left -= 1.0;
    }
    let mut right = rect.right();
    while right + 1.0 < bounds.right() && rows.iter().all(|&y| flat(right, y)) {
        right += 1.0;
    }
    let mut top = rect.y;
    while top - 1.0 >= bounds.y && cols.iter().all(|&x| flat(x, top - 1.0)) {
        top -= 1.0;
    }
    let mut bottom = rect.bottom();
    while bottom + 1.0 < bounds.bottom() && cols.iter().all(|&x| flat(x, bottom)) {
        bottom += 1.0;
    }
    // A side that ran into the bounds found no chip or box edge (a gradient
    // background, say): there the room stays at the text.
    if left - 1.0 < bounds.x {
        left = rect.x;
    }
    if right + 1.0 >= bounds.right() {
        right = rect.right();
    }
    if top - 1.0 < bounds.y {
        top = rect.y;
    }
    if bottom + 1.0 >= bounds.bottom() {
        bottom = rect.bottom();
    }
    Rect::new(left, top, right - left, bottom - top)
}

/// The original text's whole extent: `rect` grown over the text-coloured ink
/// that continues from it, in pixels of the frame, never beyond `bounds`.
/// The detector's box can stop short of the glyphs it read (a 17 px box over
/// a 22 px hint line) and OCR can miss the end of a line (a pixel-font lyric
/// read as 明日なんて待っ, its ていられない unread); a translation drawn at
/// the box, or a room scanned from it, then leaves the original showing.
///
/// Ink is a pixel nearer the text's colour than the fill's, and within 30%
/// of the way between them. Rows grow while the next row out has ink, at
/// most half a line height each way; then columns grow along those rows,
/// across gaps up to [`INK_GAP`] line heights (spaces between words), and
/// stop at a column whose ink runs on above and below the line (a rule or a
/// border, not a glyph). A side that grew gets `margin` past the ink, as the
/// detector's box does. Without a text colour, `rect` is returned.
///
/// Growth stays on the line's own background, in two guards:
/// - **Fill.** A column continues the line only if the pixels around it, a
///   window half a line height to each side across the line's rows, are at
///   least [`INK_FILL_SHARE`] (a quarter) fill: within 15% of the way from
///   the fill to the text colour (at least 40 apart in summed channels) of
///   the fill. A window, not the column: a glyph's upright stroke fills its
///   column's rows with ink, but the pixels beside it are the line's
///   background. Artwork beside a label has no such background, however much
///   of it is as light as the text (a menu's white and grey text colour is
///   all over the character art next to its buttons), and ends the walk.
/// - **Reach.** No side grows past the larger of [`INK_REACH_LINES`] line
///   heights and [`INK_REACH_WIDTH`] of the box's width beyond the box, which
///   still covers an unread tail of a line.
pub fn ink_extent(
    rect: &Rect,
    bounds: &Rect,
    colours: &BlockColours,
    line_height: f32,
    margin: f32,
    px: impl Fn(u32, u32) -> [u8; 3],
) -> Rect {
    let to_u8 = |c: [f32; 4]| [0, 1, 2].map(|k| (c[k].clamp(0.0, 1.0) * 255.0).round() as u8);
    let Some(text) = colours.text else {
        return *rect;
    };
    let (fill, ink) = (to_u8(colours.fill), to_u8(text));
    let tol = (distance(fill, ink) as f32 * 0.3).max(48.0) as u32;
    let (x0, y0) = (bounds.x.max(0.0).ceil(), bounds.y.max(0.0).ceil());
    let (x1, y1) = (bounds.right().floor(), bounds.bottom().floor());
    let is_ink = |x: f32, y: f32| {
        if x < x0 || y < y0 || x >= x1 || y >= y1 {
            return false;
        }
        let p = px(x as u32, y as u32);
        let d = distance(p, ink);
        d <= tol && d < distance(p, fill)
    };
    let line_h = line_height.max(1.0);
    let (left, right) = (rect.x.floor().max(x0), rect.right().ceil().min(x1));
    let reach = (INK_REACH_LINES * line_h)
        .max(INK_REACH_WIDTH * rect.width)
        .ceil();
    let (lo, hi) = ((left - reach).max(x0), (right + reach).min(x1));
    let fill_tol = ((distance(fill, ink) as f32 * 0.15) as u32).max(40);
    let is_fill = |x: f32, y: f32| {
        x >= x0 && y >= y0 && x < x1 && y < y1 && {
            let p = px(x as u32, y as u32);
            distance(p, fill) <= fill_tol && distance(p, fill) < distance(p, ink)
        }
    };
    // Two ink pixels make a row of glyphs; one is a speckle.
    let row_has_ink = |y: f32| {
        let mut n = 0;
        let mut x = left;
        while x < right {
            if is_ink(x, y) {
                n += 1;
                if n >= 2 {
                    return true;
                }
            }
            x += 1.0;
        }
        false
    };
    let reach_y = (0.5 * line_h).ceil();
    let mut top = rect.y.floor().max(y0);
    while top - 1.0 >= y0 && rect.y - (top - 1.0) <= reach_y && row_has_ink(top - 1.0) {
        top -= 1.0;
    }
    let mut bottom = rect.bottom().ceil().min(y1);
    while bottom < y1 && bottom + 1.0 - rect.bottom() <= reach_y && row_has_ink(bottom) {
        bottom += 1.0;
    }
    // A column of the line: ink somewhere in its rows, and not a rule that
    // runs on past the line on both sides.
    let half = (0.5 * line_h).ceil();
    let on_fill = |x: f32| {
        let (mut fills, mut n) = (0u32, 0u32);
        let mut xx = x - half;
        while xx <= x + half {
            let mut y = top;
            while y < bottom {
                n += 1;
                fills += u32::from(is_fill(xx, y));
                y += 1.0;
            }
            xx += 1.0;
        }
        n > 0 && fills as f32 >= INK_FILL_SHARE * n as f32
    };
    let col = |x: f32| {
        let mut y = top;
        let mut any = false;
        while y < bottom {
            if is_ink(x, y) {
                any = true;
                break;
            }
            y += 1.0;
        }
        any && !(is_ink(x, top - 2.0) && is_ink(x, bottom + 1.0)) && on_fill(x)
    };
    let gap = (INK_GAP * line_h).ceil();
    let walk = |from: f32, step: f32| {
        let (mut at, mut last, mut miss) = (from, None, 0.0);
        while at >= lo && at < hi && miss <= gap {
            if col(at) {
                last = Some(at);
                miss = 0.0;
            } else {
                miss += 1.0;
            }
            at += step;
        }
        last
    };
    // `ink` is the outer edge of the ink found past `edge` (direction `out`).
    let grow = |edge: f32, ink: Option<f32>, out: f32, limit: f32| match ink {
        Some(i) if (i - edge) * out > 0.0 => {
            let m = i + out * margin;
            if out > 0.0 {
                m.min(limit)
            } else {
                m.max(limit)
            }
        }
        _ => edge,
    };
    let l = grow(rect.x, walk(left - 1.0, -1.0), -1.0, x0);
    let r = grow(rect.right(), walk(right, 1.0).map(|x| x + 1.0), 1.0, x1);
    let t = grow(rect.y, Some(top), -1.0, y0);
    let b = grow(rect.bottom(), Some(bottom), 1.0, y1);
    Rect::new(l, t, r - l, b - t)
}

/// The widest gap inside a line, in line heights: [`ink_extent`] goes on
/// across a space between words or a full-width space, not across to
/// another text.
const INK_GAP: f32 = 1.2;

/// The least share of fill pixels around a column for it to belong to the
/// line (see [`ink_extent`]).
const INK_FILL_SHARE: f32 = 0.25;

/// How far past the box [`ink_extent`] may grow a side, in line heights ...
const INK_REACH_LINES: f32 = 6.0;

/// ... or in the box's own width, whichever is more.
const INK_REACH_WIDTH: f32 = 0.75;

/// Which block names the speaker of which. In area mode a name box is a
/// block of its own; `result[j] == Some(i)` when block `i` is a short name
/// (at most 10 characters, no sentence punctuation) just above block `j`,
/// starting near its left edge, and `j`'s text is longer. Each name labels
/// at most the nearest line below it.
///
/// A name box is a horizontal line: a vertical (tategaki) column is never a
/// name. A manga column "おじいさんだよ" above a caption was taken for the
/// caption's speaker, and so never translated (its height, as the line
/// height, let it reach the caption 230 px below).
pub fn speakers(blocks: &[(Rect, &str)]) -> Vec<Option<usize>> {
    let horizontal = |r: &Rect| r.height <= 1.5 * r.width;
    let is_name = |t: &str| {
        let n = t.chars().filter(|c| !c.is_whitespace()).count();
        (1..=10).contains(&n)
            && !t.chars().any(|c| "。、，,.!！?？…「」『』:：".contains(c))
            && !t.chars().all(|c| c.is_ascii_digit() || c.is_whitespace())
    };
    let len = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count();
    let mut out = vec![None; blocks.len()];
    let mut used = vec![false; blocks.len()];
    for (j, (line, text)) in blocks.iter().enumerate() {
        let best = blocks
            .iter()
            .enumerate()
            .filter(|&(i, (name, n))| {
                let gap = line.y - name.bottom();
                i != j
                    && !used[i]
                    && is_name(n)
                    && horizontal(name)
                    && len(text) > len(n)
                    && gap >= -0.25 * name.height
                    && gap <= 1.5 * name.height
                    && name.x >= line.x - 2.0 * name.height
                    && name.x <= line.x + line.width * 0.25
            })
            .min_by(|a, b| {
                let ga = line.y - a.1.0.bottom();
                let gb = line.y - b.1.0.bottom();
                ga.total_cmp(&gb)
            })
            .map(|(i, _)| i);
        if let Some(i) = best {
            out[j] = Some(i);
            used[i] = true;
        }
    }
    out
}

/// Keep blocks' rooms apart: a speaker's name above a line sits on the same
/// flat text box, and two rooms that overlap draw one translation over the
/// other. Where block `i`'s room reaches block `j` or `j`'s room, it stops
/// halfway between the two blocks, on the axis with the wider gap; blocks
/// that overlap each other leave the rooms as they are.
///
/// A fragment of `i`'s own line does not cut it ([`fragment_of`]): OCR split
/// a pixel-font lyric into the line and a one-letter "É" with no room of its
/// own, and the line's room stopped at it, leaving the unread rest of the
/// line visible.
pub fn keep_rooms_apart(rects: &[Rect], rooms: &mut [Option<Rect>]) {
    let before: Vec<Option<Rect>> = rooms.to_vec();
    for (i, room) in rooms.iter_mut().enumerate() {
        let (Some(r), Some(own)) = (room.as_mut(), rects.get(i)) else {
            continue;
        };
        let whole = *r;
        for (j, other) in rects.iter().enumerate() {
            let other_room = before.get(j).copied().flatten().unwrap_or(*other);
            if i == j
                || (intersection(r, other).is_none() && intersection(r, &other_room).is_none())
                || (before.get(j).copied().flatten().is_none() && fragment_of(other, own, &whole))
            {
                continue;
            }
            // The gaps between the blocks, positive where they are apart.
            let below = other.y - own.bottom();
            let above = own.y - other.bottom();
            let right_of = other.x - own.right();
            let left_of = own.x - other.right();
            let gap_y = below.max(above);
            let gap_x = right_of.max(left_of);
            if gap_y < 0.0 && gap_x < 0.0 {
                continue;
            }
            let (mut l, mut t, mut rt, mut b) = (r.x, r.y, r.right(), r.bottom());
            if gap_y >= gap_x {
                if below >= 0.0 {
                    b = b.min(own.bottom() + below / 2.0);
                } else {
                    t = t.max(other.bottom() + above / 2.0);
                }
            } else if right_of >= 0.0 {
                rt = rt.min(own.right() + right_of / 2.0);
            } else {
                l = l.max(other.right() + left_of / 2.0);
            }
            *r = Rect::new(l, t, rt - l, b - t);
        }
    }
}

/// `piece` is a fragment of the line `line` sits on, inside `room` (the
/// line's flat room before any cut): at most about two glyphs wide (its
/// width no more than 2.5 of its height), no taller than the line, on the
/// line's row (at least half of its height within the line's), and wholly
/// inside the room. A speaker's name sits above its line, and a menu item
/// beside another has its own room, so neither is a fragment.
fn fragment_of(piece: &Rect, line: &Rect, room: &Rect) -> bool {
    let overlap = piece.bottom().min(line.bottom()) - piece.y.max(line.y);
    piece.width <= 2.5 * piece.height
        && piece.height <= line.height * 1.2
        && overlap >= 0.5 * piece.height
        && intersection(piece, room) == Some(*piece)
}

fn intersection(a: &Rect, b: &Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

fn rgba(c: [u8; 3]) -> [f32; 4] {
    [
        f32::from(c[0]) / 255.0,
        f32::from(c[1]) / 255.0,
        f32::from(c[2]) / 255.0,
        1.0,
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn colours(fill: [f32; 3], text: [f32; 3]) -> Option<BlockColours> {
        Some(BlockColours {
            fill: [fill[0], fill[1], fill[2], 1.0],
            text: Some([text[0], text[1], text[2], 1.0]),
            uniform: false,
        })
    }

    /// A game's story screen: 霧島蒼真 on a light plate right above a line in the
    /// dark dialogue box, read as one block.
    #[test]
    fn a_name_plate_and_its_line_are_two_texts() {
        let plate = Rect::new(250.0, 670.0, 230.0, 48.0);
        let line = Rect::new(370.0, 720.0, 420.0, 48.0);
        let next = Rect::new(370.0, 775.0, 520.0, 48.0);
        let groups = group_lines(&[plate, line, next]);
        assert_eq!(
            groups,
            vec![vec![0, 1, 2]],
            "close enough to group by place"
        );
        let c = [
            colours([0.82, 0.82, 0.82], [0.1, 0.1, 0.1]),
            colours([0.12, 0.12, 0.13], [0.97, 0.97, 0.97]),
            colours([0.14, 0.13, 0.13], [0.97, 0.97, 0.97]),
        ];
        assert_eq!(split_by_colour(groups, &c), vec![vec![0], vec![1, 2]]);
    }

    /// A game's name plate: light grey, slanted at its left end, speckled, on a
    /// dark scene, with the name in black; the text sits off its centre.
    fn plate_scene(x: u32, y: u32) -> [u8; 3] {
        let in_plate = (670..745).contains(&y) && x < 740 && x as i64 >= 255 + (745 - y as i64) / 3;
        let glyph = (690..725).contains(&y) && (391..627).contains(&x) && (x / 9).is_multiple_of(2);
        let speck = (x * 31 + y * 17).is_multiple_of(23);
        match (in_plate, glyph) {
            (true, true) => [5, 5, 5],
            (true, false) if speck => [120, 120, 120],
            (true, false) => [232, 233, 233],
            _ => [40, 42, 48],
        }
    }

    fn plate_colours() -> BlockColours {
        BlockColours {
            fill: [0.91, 0.91, 0.91, 1.0],
            text: Some([0.02, 0.02, 0.02, 1.0]),
            uniform: false,
        }
    }

    #[test]
    fn a_textured_plate_around_a_name_is_found() {
        let text = Rect::new(391.0, 676.0, 236.0, 62.0);
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let p = plate(&text, 47.0, &bounds, &plate_colours(), plate_scene).unwrap();
        // The slanted end counts where most rows are plate.
        assert!((255.0..300.0).contains(&p.x), "{p:?}");
        assert!((p.right() - 740.0).abs() <= 2.0, "{p:?}");
        assert!(
            (p.y - 670.0).abs() <= 2.0 && (p.bottom() - 745.0).abs() <= 2.0,
            "{p:?}"
        );
    }

    /// A game's corridor scene: the wall behind the plate is nearly the plate's
    /// grey, and only the plate's thin dark border (2 px, slanted at its
    /// left end) tells them apart.
    #[test]
    fn a_bordered_plate_on_a_wall_of_its_colour_is_found() {
        let scene = |x: u32, y: u32| -> [u8; 3] {
            let (x, y) = (x as i64, y as i64);
            let left = 255 + (745 - y) / 3;
            let inside = (670..745).contains(&y) && (left..740).contains(&x);
            let border = (668..747).contains(&y) && (left - 2..742).contains(&x) && !inside;
            let glyph =
                (690..725).contains(&y) && (391..627).contains(&x) && (x / 9).rem_euclid(2) == 0;
            if border || (inside && glyph) {
                [10, 10, 12]
            } else if inside {
                [232, 233, 233]
            } else {
                [205, 208, 212]
            }
        };
        let text = Rect::new(391.0, 676.0, 236.0, 62.0);
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let p = plate(&text, 47.0, &bounds, &plate_colours(), scene).unwrap();
        assert!((255.0..300.0).contains(&p.x), "{p:?}");
        assert!((p.right() - 740.0).abs() <= 2.0, "{p:?}");
        assert!(
            (p.y - 670.0).abs() <= 2.0 && (p.bottom() - 745.0).abs() <= 2.0,
            "{p:?}"
        );
    }

    #[test]
    fn open_picture_and_tall_boxes_are_no_plates() {
        let text = Rect::new(391.0, 676.0, 236.0, 62.0);
        let bounds = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        // The text straight on the scene: its background never ends.
        let open = |_: u32, _: u32| [40, 42, 48];
        let dark = BlockColours {
            fill: [0.16, 0.16, 0.19, 1.0],
            text: Some([1.0, 1.0, 1.0, 1.0]),
            uniform: true,
        };
        assert_eq!(plate(&text, 47.0, &bounds, &dark, open), None);
        // A dialogue box: closed beside, but taller than two lines.
        let boxed = |x: u32, y: u32| {
            if (600..900).contains(&y) && (200..900).contains(&x) {
                [232, 233, 233]
            } else {
                [40, 42, 48]
            }
        };
        let text = Rect::new(391.0, 640.0, 236.0, 62.0);
        assert_eq!(plate(&text, 47.0, &bounds, &plate_colours(), boxed), None);
    }

    /// Lines of one text over art differ in background, not in kind.
    #[test]
    fn lines_of_one_box_stay_together() {
        let c = [
            colours([0.20, 0.22, 0.30], [1.0, 1.0, 1.0]),
            colours([0.35, 0.30, 0.25], [1.0, 1.0, 1.0]),
            None,
        ];
        assert_eq!(
            split_by_colour(vec![vec![0, 1, 2]], &c),
            vec![vec![0, 1, 2]]
        );
    }

    #[test]
    fn a_name_box_above_a_line_is_its_speaker() {
        // The VN dialogue box: 陽斗 above the line, both at its left edge.
        let name = Rect::new(72.0, 392.0, 50.0, 26.0);
        let line = Rect::new(72.0, 430.0, 640.0, 34.0);
        let title = Rect::new(40.0, 40.0, 300.0, 40.0);
        let got = speakers(&[
            (title, "♪真夜中のサイファー"),
            (name, "陽斗"),
            (line, "いいね。でも、その前に駅前の本屋に寄りたい。"),
        ]);
        assert_eq!(got, vec![None, None, Some(1)]);
        // Not a name: punctuation, a number, or text no shorter than the line.
        for not_a_name in ["パーフェクト！", "128", "スコア1,284,500"] {
            assert_eq!(
                speakers(&[(name, not_a_name), (line, "いいね。でも、その前に")])[1],
                None
            );
        }
        // Too far below, or far to the right: not its speaker.
        let far = Rect::new(72.0, 600.0, 640.0, 34.0);
        assert_eq!(speakers(&[(name, "陽斗"), (far, "いいね。でも")])[1], None);
        let right = Rect::new(72.0, 392.0, 50.0, 26.0).translate(500.0, 0.0);
        assert_eq!(
            speakers(&[(right, "陽斗"), (line, "いいね。でも")])[1],
            None
        );
    }

    #[test]
    fn a_vertical_column_is_never_a_speaker() {
        // The manga preset's page (docs/phase2/presets.md): two tategaki
        // columns of one bubble above a horizontal caption. Before, the
        // column "おじいさんだよ" was the caption's speaker and never
        // translated: 6 blocks read, 5 translations.
        let column = Rect::new(170.4, 724.4, 175.2, 533.2);
        let other = Rect::new(264.5, 742.5, 131.0, 315.0);
        let caption = Rect::new(243.8, 1511.8, 562.4, 74.4);
        let got = speakers(&[
            (other, "灯台守の"),
            (column, "おじいさんだよ"),
            (caption, "その夜、港は静かだった。"),
        ]);
        assert_eq!(got, vec![None, None, None]);
        // A one-kanji name box is about as wide as tall: still a name.
        let name = Rect::new(72.0, 392.0, 30.0, 30.0);
        let line = Rect::new(72.0, 430.0, 640.0, 34.0);
        assert_eq!(speakers(&[(name, "湊"), (line, "遅いよ。")])[1], Some(0));
    }

    #[test]
    fn a_lines_room_stops_below_the_speakers_name() {
        // A text box 40..1880 × 700..1000: the speaker at the top left, the
        // line under it; both rooms first cover the whole box.
        let speaker = Rect::new(60.0, 710.0, 60.0, 40.0);
        let line = Rect::new(60.0, 760.0, 900.0, 50.0);
        let boxed = Rect::new(40.0, 700.0, 1840.0, 300.0);
        let mut rooms = [Some(boxed), Some(boxed)];
        keep_rooms_apart(&[speaker, line], &mut rooms);
        assert_eq!(
            rooms[0],
            Some(Rect::new(40.0, 700.0, 1840.0, 55.0)),
            "above the line"
        );
        assert_eq!(
            rooms[1],
            Some(Rect::new(40.0, 755.0, 1840.0, 245.0)),
            "below the name"
        );
        // Side by side: the rooms meet halfway.
        let a = Rect::new(0.0, 0.0, 100.0, 20.0);
        let b = Rect::new(200.0, 0.0, 100.0, 20.0);
        let wide = Rect::new(0.0, 0.0, 300.0, 20.0);
        let mut rooms = [Some(wide), Some(wide), None];
        keep_rooms_apart(&[a, b, Rect::new(0.0, 100.0, 5.0, 5.0)], &mut rooms);
        assert_eq!(rooms[0].unwrap().right(), 150.0);
        assert_eq!(rooms[1].unwrap().x, 150.0);
        assert_eq!(rooms[2], None);
        // A score and a combo counter one above the other, on one gradient:
        // neither room reaches the other's text, but they overlap.
        let score = Rect::new(0.0, 0.0, 100.0, 20.0);
        let combo = Rect::new(0.0, 100.0, 100.0, 20.0);
        let mut rooms = [
            Some(Rect::new(0.0, 0.0, 100.0, 90.0)),
            Some(Rect::new(0.0, 30.0, 100.0, 90.0)),
        ];
        keep_rooms_apart(&[score, combo], &mut rooms);
        assert_eq!(rooms[0].unwrap().bottom(), 60.0);
        assert_eq!(rooms[1].unwrap().y, 60.0);
        // Overlapping blocks: nothing to separate, the room stays.
        let mut rooms = [Some(wide)];
        keep_rooms_apart(&[a, Rect::new(50.0, 5.0, 100.0, 10.0)], &mut rooms);
        assert_eq!(rooms[0], Some(wide));
    }

    fn line(text: &str, x: f32, y: f32, w: f32, h: f32) -> OcrLine {
        OcrLine {
            text: text.into(),
            confidence: 0.99,
            bbox: Rect::new(x, y, w, h),
            vertical: false,
        }
    }

    #[test]
    fn short_first_line_above_is_the_speaker() {
        let d = split_speaker(&[
            line("葵", 80.0, 580.0, 28.0, 30.0),
            line("雨がやっと止んだね。", 80.0, 618.0, 600.0, 40.0),
        ]);
        assert_eq!(d.speaker.as_deref(), Some("葵"));
        assert_eq!(d.text, "雨がやっと止んだね。");
        let d = split_speaker(&[
            line("【美緒】", 80.0, 580.0, 120.0, 30.0),
            line("ねえ、ハル。", 80.0, 618.0, 400.0, 40.0),
            line("またパン？", 80.0, 662.0, 300.0, 40.0),
        ]);
        assert_eq!(d.speaker.as_deref(), Some("美緒"));
        assert_eq!(d.text, "ねえ、ハル。またパン？");
    }

    /// The quick menu under iwr-novel's box, as read with run's default
    /// region (docs/phase2/minigames.md "Found").
    fn quick_menu() -> Vec<OcrLine> {
        [
            ("Auto", 613.0, 40.0),
            ("Skip", 688.0, 39.0),
            ("Log", 765.0, 35.0),
            ("Save", 837.0, 40.0),
            ("Load", 911.0, 42.0),
            ("Menu", 983.0, 45.0),
        ]
        .into_iter()
        .map(|(t, x, w)| line(t, x, 189.0, w, 19.0))
        .collect()
    }

    fn texts(lines: &[OcrLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_row_of_english_labels_is_not_part_of_the_line() {
        let mut read = vec![
            line("灯", 162.0, 5.0, 31.0, 34.0),
            line(
                "「湊くん、遅いよ! もう日が沈んじゃう」",
                90.0,
                72.0,
                516.0,
                34.0,
            ),
        ];
        read.extend(quick_menu());
        let (dialogue, labels) = split_labels(&read);
        assert_eq!(
            texts(&labels),
            ["Auto", "Skip", "Log", "Save", "Load", "Menu"]
        );
        let d = split_speaker(&dialogue);
        assert_eq!(d.speaker.as_deref(), Some("灯"));
        assert_eq!(d.text, "「湊くん、遅いよ! もう日が沈んじゃう」");
        // Narration: no plate.
        let mut read = vec![line(
            "夕暮れの港町に、汽笛が長く響いた。",
            77.0,
            71.0,
            467.0,
            34.0,
        )];
        read.extend(quick_menu());
        let (dialogue, labels) = split_labels(&read);
        assert_eq!(texts(&dialogue), ["夕暮れの港町に、汽笛が長く響いた。"]);
        assert_eq!(labels.len(), 6);
    }

    #[test]
    fn english_in_a_japanese_line_stays_in_it() {
        // One box with both scripts; a word boxed apart on the sentence's
        // row; an English line wrapped under a Japanese one.
        let read = vec![
            line("HPが残り少ない！", 80.0, 100.0, 300.0, 34.0),
            line("「これが", 80.0, 160.0, 140.0, 34.0),
            line("Lightning", 230.0, 162.0, 130.0, 30.0),
            line("だ」", 370.0, 160.0, 60.0, 34.0),
            line("彼はこう言った、", 80.0, 240.0, 400.0, 34.0),
            line("\"See you tomorrow.\"", 80.0, 280.0, 380.0, 34.0),
        ];
        let (dialogue, labels) = split_labels(&read);
        assert!(labels.is_empty(), "{:?}", texts(&labels));
        assert_eq!(dialogue.len(), read.len());
        // Vertical text: a rotated word in the column.
        let mut col = line("彼の名は", 500.0, 40.0, 34.0, 200.0);
        col.vertical = true;
        let read = vec![col, line("Tom", 502.0, 250.0, 30.0, 60.0)];
        assert!(split_labels(&read).1.is_empty());
    }

    #[test]
    fn an_english_speaker_name_is_not_a_label() {
        let mut read = vec![
            line("[Aoi]", 80.0, 0.0, 70.0, 30.0),
            line("雨がやっと止んだね。", 80.0, 72.0, 500.0, 34.0),
        ];
        read.extend(quick_menu());
        let (dialogue, labels) = split_labels(&read);
        assert_eq!(labels.len(), 6);
        let d = split_speaker(&dialogue);
        assert_eq!(d.speaker.as_deref(), Some("Aoi"));
        assert_eq!(d.text, "雨がやっと止んだね。");
    }

    #[test]
    fn a_read_with_no_japanese_is_all_dialogue() {
        // A capture card's English song select: shown as read.
        let mut read = vec![line("Division Select", 80.0, 72.0, 300.0, 34.0)];
        read.extend(quick_menu());
        let (dialogue, labels) = split_labels(&read);
        assert!(labels.is_empty());
        assert_eq!(dialogue.len(), 7);
    }

    #[test]
    fn narration_has_no_speaker() {
        // A wrapped sentence: the first line is long, so it is text.
        let d = split_speaker(&[
            line(
                "窓の外では、まだ雨が降り続いていた。",
                80.0,
                580.0,
                700.0,
                40.0,
            ),
            line("止む気配はない。", 80.0, 624.0, 300.0, 40.0),
        ]);
        assert_eq!(d.speaker, None);
        assert_eq!(
            d.text,
            "窓の外では、まだ雨が降り続いていた。止む気配はない。"
        );
        // A short sentence on its own is never a name.
        let d = split_speaker(&[
            line("はい。", 80.0, 580.0, 60.0, 40.0),
            line("それでいい。", 80.0, 624.0, 300.0, 40.0),
        ]);
        assert_eq!(d.speaker, None);
        let d = split_speaker(&[line("一行だけ", 0.0, 0.0, 100.0, 30.0)]);
        assert_eq!(d.speaker, None);
        assert_eq!(d.text, "一行だけ");
    }

    #[test]
    fn lines_group_into_blocks() {
        // A two-line paragraph, a lyric and a smaller next lyric below it,
        // and a score far to the right.
        let rects = [
            Rect::new(100.0, 100.0, 500.0, 40.0),
            Rect::new(100.0, 150.0, 300.0, 40.0),
            Rect::new(200.0, 600.0, 560.0, 50.0),
            Rect::new(300.0, 688.0, 400.0, 33.0),
            Rect::new(900.0, 100.0, 200.0, 40.0),
        ];
        let g = group_lines(&rects);
        assert_eq!(g, vec![vec![0, 1], vec![4], vec![2], vec![3]]);
        let para: Vec<Rect> = g[0].iter().map(|&i| rects[i]).collect();
        assert_eq!(
            union(para.clone()),
            Some(Rect::new(100.0, 100.0, 500.0, 90.0))
        );
        assert_eq!(alignment(&para), Align::Left);
        assert_eq!(alignment(&[rects[2]]), Align::Center);
        let centred = [
            Rect::new(100.0, 0.0, 400.0, 30.0),
            Rect::new(200.0, 36.0, 200.0, 30.0),
        ];
        assert_eq!(alignment(&centred), Align::Center);
        let right = [
            Rect::new(100.0, 0.0, 400.0, 30.0),
            Rect::new(300.0, 36.0, 200.0, 30.0),
        ];
        assert_eq!(alignment(&right), Align::Right);
    }

    #[test]
    fn split_boxes_of_one_line_rejoin() {
        // As read from the rhythm scene: "マ" split into a tiny box, and
        // "ら" into two, inside their lines; the next line stays apart.
        let rects = [
            Rect::new(238.0, 46.0, 8.0, 5.0),
            Rect::new(245.0, 21.0, 539.0, 46.0),
            Rect::new(352.0, 104.0, 62.0, 35.0),
            Rect::new(441.0, 115.0, 15.0, 11.0),
            Rect::new(453.0, 127.0, 10.0, 6.0),
            Rect::new(456.0, 107.0, 186.0, 29.0),
        ];
        let g = same_line_groups(&rects);
        assert_eq!(g, vec![vec![0, 1], vec![2, 3, 4, 5]]);
        // Two lines of a paragraph never merge, nor do far-apart items.
        let two = [
            Rect::new(0.0, 0.0, 300.0, 30.0),
            Rect::new(0.0, 36.0, 300.0, 30.0),
        ];
        assert_eq!(same_line_groups(&two), vec![vec![0], vec![1]]);
        let far = [
            Rect::new(0.0, 0.0, 100.0, 30.0),
            Rect::new(200.0, 0.0, 100.0, 30.0),
        ];
        assert_eq!(same_line_groups(&far), vec![vec![0], vec![1]]);
        let bounds = Rect::new(0.0, 0.0, 400.0, 200.0);
        assert_eq!(
            pad(&Rect::new(5.0, 50.0, 100.0, 40.0), 10.0, 4.0, &bounds),
            Rect::new(0.0, 46.0, 115.0, 48.0)
        );
    }

    #[test]
    fn fill_is_the_background_and_text_the_glyphs() {
        // A dark chip (16,10,30) with white glyph strokes inside the block.
        let (w, h) = (200_u32, 100_u32);
        let block = Rect::new(50.0, 30.0, 100.0, 40.0);
        let px = |x: u32, y: u32| {
            let glyph = (60..140).contains(&x) && (40..60).contains(&y) && x % 6 < 2;
            if glyph { [255, 255, 255] } else { [16, 10, 30] }
        };
        let c = sample_colours(&block, w, h, px).unwrap();
        assert_eq!(c.fill, rgba([16, 10, 30]));
        assert_eq!(c.text, Some(rgba([255, 255, 255])));
        assert!(c.uniform);
        // A flat block: a fill but no text colour.
        let c = sample_colours(&block, w, h, |_, _| [90, 90, 90]).unwrap();
        assert_eq!(c.text, None);
        // Outside the image: nothing.
        assert!(sample_colours(&Rect::new(300.0, 0.0, 10.0, 10.0), w, h, px).is_none());
    }

    #[test]
    fn a_tight_box_on_a_small_chip_takes_the_chip_colour() {
        // Purple background, a dark chip 48 px tall, text box nearly as tall:
        // a ring around the box would reach the purple; the inside does not.
        let chip = |y: u32| (26..74).contains(&y);
        let px = |x: u32, y: u32| {
            if !chip(y) {
                [90, 20, 110]
            } else if (60..140).contains(&x) && (34..66).contains(&y) && x % 5 < 2 {
                [230, 230, 240]
            } else {
                [16, 10, 30]
            }
        };
        let c = sample_colours(&Rect::new(56.0, 30.0, 88.0, 40.0), 200, 100, px).unwrap();
        assert_eq!(c.fill, rgba([16, 10, 30]));
        assert!(c.uniform);
    }

    #[test]
    fn gradients_are_not_flat() {
        let px = |x: u32, _y: u32| [(x % 256) as u8, 40, 80];
        let c = sample_colours(&Rect::new(10.0, 10.0, 150.0, 30.0), 200, 50, px).unwrap();
        assert!(!c.uniform);
    }

    #[test]
    fn flat_room_covers_glyphs_the_detector_missed() {
        // A chip x 20..180, y 26..74; the detected box is x 60..120, y 34..66;
        // an undetected glyph sits at x 140..150 in the text rows (40..60).
        let px = |x: u32, y: u32| {
            if (140..150).contains(&x) && (40..60).contains(&y) {
                [240, 240, 240]
            } else if (20..180).contains(&x) && (26..74).contains(&y) {
                [16, 10, 30]
            } else {
                [90, 20, 110]
            }
        };
        let room = flat_room(
            &Rect::new(60.0, 34.0, 60.0, 32.0),
            &Rect::new(0.0, 0.0, 200.0, 100.0),
            rgba([16, 10, 30]),
            px,
        );
        assert_eq!(
            room.right(),
            180.0,
            "the fill reaches past the missed glyph"
        );
    }

    #[test]
    fn a_fragment_of_a_line_does_not_cut_its_room() {
        // The pixel-font lyric: a chip x 20..400, y 26..74. OCR found the
        // line at x 40..200 and a one-letter fragment "É" at x 220..236, and
        // missed the glyphs at x 250..330. The fragment has no room of its own.
        let chip = |x: u32, y: u32| (20..400).contains(&x) && (26..74).contains(&y);
        let px = |x: u32, y: u32| {
            let glyph = |x0: u32, x1: u32| (x0..x1).contains(&x) && (38..62).contains(&y);
            if glyph(44, 196) || glyph(222, 234) || glyph(250, 330) {
                [250, 250, 250]
            } else if chip(x, y) {
                [16, 10, 30]
            } else {
                [90, 20, 110]
            }
        };
        let bounds = Rect::new(0.0, 0.0, 420.0, 100.0);
        let line = Rect::new(40.0, 34.0, 160.0, 32.0);
        let fragment = Rect::new(220.0, 36.0, 16.0, 28.0);
        let room = flat_room(&line, &bounds, rgba([16, 10, 30]), px);
        assert_eq!(room, Rect::new(20.0, 26.0, 380.0, 48.0), "the whole chip");
        let mut rooms = [Some(room), None];
        keep_rooms_apart(&[line, fragment], &mut rooms);
        let room = rooms[0].unwrap();
        assert!(
            room.right() >= 330.0,
            "the room reaches past the unread glyphs: {room:?}"
        );
        assert_eq!(rooms[1], None);
        // The cases the cut is for still cut. A speaker's name above the
        // line, with no room of its own, on the same box:
        let name = Rect::new(40.0, 0.0, 30.0, 24.0);
        let boxed = Rect::new(20.0, -10.0, 380.0, 84.0);
        let mut rooms = [Some(boxed), None];
        keep_rooms_apart(&[line, name], &mut rooms);
        assert!(rooms[0].unwrap().y >= name.bottom(), "{rooms:?}");
        // A short label beside the line, with a room of its own:
        let label = Rect::new(220.0, 36.0, 16.0, 28.0);
        let mut rooms = [Some(room), Some(Rect::new(210.0, 30.0, 40.0, 40.0))];
        keep_rooms_apart(&[line, label], &mut rooms);
        assert!(rooms[0].unwrap().right() <= 210.0, "{rooms:?}");
        // A wide word with no room beside the line is not a fragment.
        let word = Rect::new(220.0, 36.0, 120.0, 28.0);
        let mut rooms = [Some(room), None];
        keep_rooms_apart(&[line, word], &mut rooms);
        assert!(rooms[0].unwrap().right() <= 220.0, "{rooms:?}");
    }

    #[test]
    fn tategaki_columns_group_right_to_left() {
        // A bubble of three columns (x 300, 250, 200; 34 wide), a far column
        // (x 40), a narrow ruby-like column beside the first, and a
        // horizontal line under the bubble.
        let rects = [
            Rect::new(250.0, 10.0, 34.0, 150.0),
            Rect::new(40.0, 10.0, 34.0, 150.0),
            Rect::new(300.0, 10.0, 34.0, 140.0),
            Rect::new(200.0, 20.0, 34.0, 120.0),
            Rect::new(336.0, 10.0, 12.0, 60.0),
            Rect::new(200.0, 200.0, 150.0, 30.0),
        ];
        let vertical = [true, true, true, true, true, false];
        let mut groups = group_text(&rects, &vertical);
        groups.sort();
        assert_eq!(groups, vec![vec![1], vec![2, 0, 3], vec![4], vec![5]]);
        // The Manga preset's page, as PP-OCR boxed it: one bubble's two
        // columns 64 and 86 wide; the other bubble's two; the caption.
        let page = [
            Rect::new(947.0, 124.0, 66.0, 258.0),
            Rect::new(658.0, 106.0, 64.0, 240.0),
            Rect::new(575.0, 89.0, 86.0, 499.0),
            Rect::new(295.0, 773.0, 70.0, 254.0),
            Rect::new(222.0, 776.0, 72.0, 430.0),
            Rect::new(251.0, 1519.0, 548.0, 60.0),
        ];
        let mut groups = group_text(&page, &[true, true, true, true, true, false]);
        groups.sort();
        assert_eq!(groups, vec![vec![0], vec![1, 2], vec![3, 4], vec![5]]);
    }

    /// Glyph-like strokes in `x0..x1`, rows `y0..y1`: 20 px glyphs 4 px
    /// apart, two upright strokes and a cross bar each.
    fn glyphs(x: u32, y: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> bool {
        let k = x.wrapping_sub(x0) % 24;
        (x0..x1).contains(&x)
            && (y0..y1).contains(&y)
            && (matches!(k, 2 | 3 | 16 | 17) || (k < 20 && (y0 + y1) / 2 == y))
    }

    #[test]
    fn a_room_covers_the_unread_end_of_a_line() {
        // The pixel-font lyric 3: a dark bar x 20..600, y 26..74; OCR read
        // the glyphs at x 44..196 (box x 40..200, y 34..66) and missed the
        // end of the line at x 210..330, whose strokes run through the box's
        // first and last rows, where `flat_room` scans.
        let (fill, ink) = ([16, 10, 30], [250, 250, 250]);
        let px = |x: u32, y: u32| {
            if glyphs(x, y, 44, 196, 38, 62) || glyphs(x, y, 210, 330, 34, 66) {
                ink
            } else if (20..600).contains(&x) && (26..74).contains(&y) {
                fill
            } else {
                [90, 20, 110]
            }
        };
        let bounds = Rect::new(0.0, 0.0, 640.0, 100.0);
        let line = Rect::new(40.0, 34.0, 160.0, 32.0);
        let colours = BlockColours {
            fill: rgba(fill),
            text: Some(rgba(ink)),
            uniform: true,
        };
        // Before: the room stopped at the first unread glyph.
        assert!(flat_room(&line, &bounds, rgba(fill), px).right() < 220.0);
        let whole = ink_extent(&line, &bounds, &colours, 24.0, 3.0, px);
        assert_eq!(
            whole.right(),
            329.0,
            "past the last unread glyph: {whole:?}"
        );
        assert_eq!((whole.x, whole.y, whole.bottom()), (40.0, 34.0, 66.0));
        let room = flat_room(&whole, &bounds, rgba(fill), px);
        assert_eq!(room, Rect::new(20.0, 26.0, 580.0, 48.0), "the whole bar");
    }

    #[test]
    fn a_block_is_never_shorter_than_its_glyphs() {
        // The song-select hint: light glyphs at x 90..330, y 47..69 on a
        // textured purple, and the detector's box x 100..300, y 50..64.
        let (fill, ink) = ([73, 15, 99], [198, 191, 223]);
        let px = |x: u32, y: u32| {
            if glyphs(x, y, 90, 330, 47, 69) {
                ink
            } else {
                // Texture: a gradient and lighter bubbles, never near the ink.
                let bubble = (x / 40 + y / 30).is_multiple_of(3);
                let g = (x / 8) as u8;
                if bubble {
                    [120, 60 + g / 4, 150]
                } else {
                    [60 + g / 4, 10, 90]
                }
            }
        };
        let bounds = Rect::new(0.0, 0.0, 640.0, 120.0);
        let colours = BlockColours {
            fill: rgba(fill),
            text: Some(rgba(ink)),
            uniform: false,
        };
        let box_ = Rect::new(100.0, 50.0, 200.0, 14.0);
        let r = ink_extent(&box_, &bounds, &colours, 14.0, 2.0, px);
        assert_eq!(
            r,
            Rect::new(88.0, 45.0, 240.0, 26.0),
            "glyphs plus the margin"
        );
        // Text one gap too far along the row is another text; a rule in the
        // text's colour that runs past the line is not a glyph; and with no
        // text colour nothing grows.
        let far = |x: u32, y: u32| {
            if glyphs(x, y, 100, 300, 50, 64) || glyphs(x, y, 330, 400, 50, 64) || x == 305 {
                ink
            } else {
                fill
            }
        };
        let r = ink_extent(&box_, &bounds, &colours, 14.0, 2.0, far);
        assert_eq!(r, box_, "{r:?}");
        let plain = BlockColours {
            text: None,
            ..colours
        };
        assert_eq!(ink_extent(&box_, &bounds, &plain, 14.0, 2.0, px), box_);
    }

    #[test]
    fn a_block_does_not_grow_over_artwork_beside_its_plate() {
        // A menu button: a dark plate x 20..290, y 20..60 with glyphs x 40..280
        // (the detector's box x 40..200, y 30..50, so 80 px of the line are
        // unread), and beside it artwork in the text's own colour: glyph-like
        // light strokes every 24 px on a magenta picture, x 300..560, with
        // no fill in it. The old walk crossed the 20 px between plate and art
        // (less than one gap) and ran on along the strokes to x 560.
        let (fill, ink) = ([14, 12, 20], [245, 245, 245]);
        let px = |x: u32, y: u32| {
            if glyphs(x, y, 40, 280, 30, 50) || glyphs(x, y, 300, 560, 22, 58) {
                ink
            } else if (20..290).contains(&x) && (20..60).contains(&y) {
                fill
            } else {
                [200, 40, 150]
            }
        };
        let bounds = Rect::new(0.0, 0.0, 640.0, 80.0);
        let colours = BlockColours {
            fill: rgba(fill),
            text: Some(rgba(ink)),
            uniform: false,
        };
        let line = Rect::new(40.0, 30.0, 160.0, 20.0);
        let r = ink_extent(&line, &bounds, &colours, 20.0, 3.0, px);
        // The unread tail is covered (last stroke at x 275), the plate is not left.
        assert!(
            (270.0..=290.0).contains(&r.right()),
            "stops at the plate's edge: {r:?}"
        );
        assert_eq!((r.x, r.y, r.bottom()), (40.0, 30.0, 50.0), "{r:?}");
        // The reach alone is not what stops it: with the plate widened under
        // the art the walk runs to the cap, 120 px past the box (6 line heights, x 320).
        let wide = |x: u32, y: u32| {
            if glyphs(x, y, 40, 560, 30, 50) {
                ink
            } else if (20..600).contains(&x) && (20..60).contains(&y) {
                fill
            } else {
                [200, 40, 150]
            }
        };
        let r = ink_extent(&line, &bounds, &colours, 20.0, 3.0, wide);
        assert!(r.right() > 300.0 && r.right() <= 323.0, "the cap: {r:?}");
        // Every side is capped, left too.
        let left = Rect::new(500.0, 30.0, 160.0, 20.0);
        let wide_left = |x: u32, y: u32| {
            if glyphs(x, y, 40, 660, 30, 50) {
                ink
            } else {
                fill
            }
        };
        let bounds = Rect::new(0.0, 0.0, 700.0, 80.0);
        let r = ink_extent(&left, &bounds, &colours, 20.0, 3.0, wide_left);
        assert!(r.x >= 377.0 && r.x < 400.0, "left cap: {r:?}");
    }

    #[test]
    fn flat_room_is_the_whole_chip() {
        // A chip from x 20..180, y 26..74 on a purple background.
        let px = |x: u32, y: u32| {
            if (20..180).contains(&x) && (26..74).contains(&y) {
                [16, 10, 30]
            } else {
                [90, 20, 110]
            }
        };
        let room = flat_room(
            &Rect::new(60.0, 34.0, 80.0, 32.0),
            &Rect::new(0.0, 0.0, 200.0, 100.0),
            rgba([16, 10, 30]),
            px,
        );
        assert_eq!(room, Rect::new(20.0, 26.0, 160.0, 48.0));
        // A gradient, no chip: no edge is found, so the room is the text.
        let gradient = |x: u32, _y: u32| [16, 10, (30 + x / 50) as u8];
        let text = Rect::new(60.0, 34.0, 80.0, 32.0);
        let room = flat_room(
            &text,
            &Rect::new(0.0, 0.0, 200.0, 100.0),
            rgba([16, 10, 31]),
            gradient,
        );
        assert_eq!(room, text);
        // Never past the bounds.
        let room = flat_room(
            &Rect::new(60.0, 34.0, 80.0, 32.0),
            &Rect::new(50.0, 30.0, 100.0, 40.0),
            rgba([16, 10, 30]),
            px,
        );
        assert!(room.x >= 50.0 && room.right() <= 150.0 && room.y >= 30.0 && room.bottom() <= 70.0);
    }
}
