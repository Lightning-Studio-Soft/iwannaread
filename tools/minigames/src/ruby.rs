//! Lines with furigana: markup `{漢字|かんじ}` puts the reading above the
//! base, small, like the ruby in a visual novel. Lines wrap at the width the
//! dialogue box gives them (a ruby group never splits; closing punctuation
//! never starts a row), and a typewriter shows the first `n` base characters
//! while the rest keep their place, drawn transparent, so nothing reflows.

use iced::widget::{Column, Row, Space, column, text};
use iced::{Alignment, Color, Element, Font, Length};

/// One piece of a line: plain text, or a base with its reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Plain(String),
    Ruby { base: String, reading: String },
}

/// Parse `{base|reading}` markup. An unclosed brace is kept as text.
pub fn parse(markup: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut rest = markup;
    let mut plain = String::new();
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        match (after.find('|'), after.find('}')) {
            (Some(bar), Some(close)) if bar < close => {
                plain.push_str(&rest[..open]);
                if !plain.is_empty() {
                    out.push(Seg::Plain(std::mem::take(&mut plain)));
                }
                out.push(Seg::Ruby {
                    base: after[..bar].to_owned(),
                    reading: after[bar + 1..close].to_owned(),
                });
                rest = &after[close + 1..];
            }
            _ => {
                plain.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Seg::Plain(plain));
    }
    out
}

/// The text as read on screen without the readings (the OCR truth).
pub fn plain(markup: &str) -> String {
    parse(markup)
        .into_iter()
        .map(|s| match s {
            Seg::Plain(t) => t,
            Seg::Ruby { base, .. } => base,
        })
        .collect()
}

/// The text with readings in parentheses: `漢字(かんじ)`.
pub fn with_readings(markup: &str) -> String {
    parse(markup)
        .into_iter()
        .map(|s| match s {
            Seg::Plain(t) => t,
            Seg::Ruby { base, reading } => format!("{base}({reading})"),
        })
        .collect()
}

/// Base characters in the line (what a typewriter counts).
pub fn char_count(markup: &str) -> usize {
    plain(markup).chars().count()
}

/// Width of one character, in units of the font size: full-width CJK and
/// punctuation are square; ASCII is about half.
pub fn char_width(c: char) -> f32 {
    if c.is_ascii() {
        if c == ' ' { 0.3 } else { 0.58 }
    } else if ('\u{FF61}'..='\u{FF9F}').contains(&c) {
        0.5
    } else {
        1.0
    }
}

fn str_width(s: &str) -> f32 {
    s.chars().map(char_width).sum()
}

/// Characters that may not start a row (kinsoku shori, the common subset).
fn no_start(c: char) -> bool {
    "、。，．！？!?）」』】〉》…ー・ぁぃぅぇぉっゃゅょァィゥェォッャュョ".contains(c)
}

/// A laid-out unit: one plain character or one whole ruby group.
#[derive(Debug, Clone, PartialEq)]
struct Unit {
    base: String,
    reading: Option<String>,
    /// Width in font-size units, at base size (readings at `RUBY_SCALE`).
    width: f32,
}

/// Reading size as a fraction of the base size.
pub const RUBY_SCALE: f32 = 0.5;

fn units(segs: &[Seg]) -> Vec<Unit> {
    let mut out = Vec::new();
    for s in segs {
        match s {
            Seg::Plain(t) => out.extend(t.chars().map(|c| Unit {
                base: c.to_string(),
                reading: None,
                width: char_width(c),
            })),
            Seg::Ruby { base, reading } => out.push(Unit {
                base: base.clone(),
                reading: Some(reading.clone()),
                width: str_width(base).max(str_width(reading) * RUBY_SCALE),
            }),
        }
    }
    out
}

/// Split into rows that fit `max_width` (in font-size units). `\n` breaks.
fn wrap(units: Vec<Unit>, max_width: f32) -> Vec<Vec<Unit>> {
    let mut rows: Vec<Vec<Unit>> = vec![Vec::new()];
    let mut w = 0.0;
    for u in units {
        if u.base == "\n" {
            rows.push(Vec::new());
            w = 0.0;
            continue;
        }
        let first = u.base.chars().next().unwrap_or(' ');
        let fits = w + u.width <= max_width + 1e-3;
        let row_empty = rows.last().is_none_or(Vec::is_empty);
        if !fits && !row_empty && !no_start(first) {
            rows.push(Vec::new());
            w = 0.0;
        }
        w += u.width;
        if let Some(r) = rows.last_mut() {
            r.push(u);
        }
    }
    rows.retain(|r| !r.is_empty());
    rows
}

/// Rows the line takes at `size` in a box `width` pixels wide.
pub fn row_count(markup: &str, size: f32, width: f32) -> usize {
    wrap(units(&parse(markup)), width / size.max(1.0)).len()
}

/// The line as widgets: rows of characters with readings above ruby groups,
/// the first `revealed` base characters in `color`, the rest transparent.
pub fn view<'a, M: 'a>(
    markup: &str,
    revealed: usize,
    size: f32,
    width: f32,
    color: Color,
    font: Font,
) -> Element<'a, M> {
    let rs = size * RUBY_SCALE;
    let rows = wrap(units(&parse(markup)), width / size.max(1.0));
    let mut shown = 0usize;
    let mut col = Column::new().spacing(size * 0.1);
    let piece = |s: String, sz: f32, c: Color| {
        text(s)
            .size(sz)
            .font(font)
            .color(c)
            .line_height(1.2)
            .wrapping(text::Wrapping::None)
    };
    for r in rows {
        let mut line = Row::new().align_y(Alignment::End);
        // Runs of plain characters are drawn as one text each, split where
        // the reveal ends.
        let mut run = String::new();
        let mut run_visible = true;
        let flush = |line: Row<'a, M>, run: &mut String, visible: bool| -> Row<'a, M> {
            if run.is_empty() {
                return line;
            }
            let c = if visible { color } else { Color::TRANSPARENT };
            line.push(column![
                Space::new().width(1.0).height(rs * 1.2),
                piece(std::mem::take(run), size, c)
            ])
        };
        for u in r {
            let n = u.base.chars().count();
            match &u.reading {
                None => {
                    let visible = shown < revealed;
                    if visible != run_visible {
                        line = flush(line, &mut run, run_visible);
                        run_visible = visible;
                    }
                    run.push_str(&u.base);
                }
                Some(reading) => {
                    line = flush(line, &mut run, run_visible);
                    // The base appears character by character; the reading
                    // once its whole base is out.
                    let k = revealed.saturating_sub(shown).min(n);
                    let base: Vec<char> = u.base.chars().collect();
                    let vis: String = base[..k].iter().collect();
                    let hid: String = base[k..].iter().collect();
                    let rc = if k == n { color } else { Color::TRANSPARENT };
                    let mut b = Row::new();
                    if !vis.is_empty() {
                        b = b.push(piece(vis, size, color));
                    }
                    if !hid.is_empty() {
                        b = b.push(piece(hid, size, Color::TRANSPARENT));
                    }
                    line = line.push(
                        column![piece(reading.clone(), rs, rc), b].align_x(Alignment::Center),
                    );
                }
            }
            shown += n;
        }
        line = flush(line, &mut run, run_visible);
        col = col.push(line);
    }
    col.width(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn markup_parses_into_plain_and_ruby() {
        assert_eq!(
            parse("岬の{灯台|とうだい}まで"),
            vec![
                Seg::Plain("岬の".into()),
                Seg::Ruby {
                    base: "灯台".into(),
                    reading: "とうだい".into()
                },
                Seg::Plain("まで".into()),
            ]
        );
        assert_eq!(plain("岬の{灯台|とうだい}まで"), "岬の灯台まで");
        assert_eq!(with_readings("{机|つくえ}"), "机(つくえ)");
        assert_eq!(char_count("{便箋|びんせん}。"), 3);
        // Not markup: kept as typed.
        assert_eq!(plain("a{b}c{"), "a{b}c{");
    }

    #[test]
    fn wrapping_keeps_groups_and_kinsoku() {
        let rows = wrap(units(&parse("あいう{灯台|とうだい}。")), 4.0);
        let texts: Vec<String> = rows
            .iter()
            .map(|r| r.iter().map(|u| u.base.as_str()).collect())
            .collect();
        // 灯台 (2 wide) does not fit after あいう (3): it moves down whole,
        // and 。 stays with it rather than starting a row.
        assert_eq!(texts, ["あいう", "灯台。"]);
        let rows = wrap(units(&parse("あいうえ。")), 4.0);
        assert_eq!(rows.len(), 1, "。 never starts a row");
        assert_eq!(row_count("あ\nい", 10.0, 1000.0), 2);
    }
}
