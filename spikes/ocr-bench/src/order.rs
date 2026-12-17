//! Reading order for detected lines, and the furigana filter.

use crate::engines::OcrLine;

fn h(b: &[f32; 4]) -> f32 {
    b[3] - b[1]
}
fn w(b: &[f32; 4]) -> f32 {
    b[2] - b[0]
}

/// True when most detected boxes are tall, i.e. vertical text columns.
pub fn looks_vertical(lines: &[OcrLine]) -> bool {
    let tall = lines
        .iter()
        .filter(|l| h(&l.bbox) > 1.5 * w(&l.bbox))
        .count();
    let wide = lines
        .iter()
        .filter(|l| w(&l.bbox) > 1.5 * h(&l.bbox))
        .count();
    tall > wide
}

/// Sort lines into reading order. Horizontal: rows top to bottom, then left
/// to right within a row. Vertical: columns right to left, then top to bottom.
pub fn reading_order(mut lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let vertical = looks_vertical(&lines);
    // Axis along which lines stack (y for rows, -x for columns).
    let across = |b: &[f32; 4]| {
        if vertical {
            (-b[2], -b[0])
        } else {
            (b[1], b[3])
        }
    };
    let along = |b: &[f32; 4]| if vertical { b[1] } else { b[0] };
    lines.sort_by(|a, b| {
        let (a0, a1) = across(&a.bbox);
        let (b0, b1) = across(&b.bbox);
        (a0 + a1).total_cmp(&(b0 + b1))
    });
    let mut groups: Vec<Vec<OcrLine>> = Vec::new();
    for l in lines {
        let (l0, l1) = across(&l.bbox);
        let joined = groups.last_mut().is_some_and(|g| {
            let (g0, g1) = g.iter().fold((f32::MAX, f32::MIN), |(m0, m1), x| {
                let (x0, x1) = across(&x.bbox);
                (m0.min(x0), m1.max(x1))
            });
            let overlap = (l1.min(g1) - l0.max(g0)).max(0.0);
            overlap > 0.5 * (l1 - l0).min(g1 - g0)
        });
        if joined {
            if let Some(g) = groups.last_mut() {
                g.push(l);
            }
        } else {
            groups.push(vec![l]);
        }
    }
    let mut out = Vec::new();
    for mut g in groups {
        g.sort_by(|a, b| along(&a.bbox).total_cmp(&along(&b.bbox)));
        out.extend(g);
    }
    out
}

/// Boxes thinner than this fraction of the body text are treated as furigana.
/// Furigana are about half the base size, but detector boxes carry padding that
/// scales with height (PP-OCR DB unclip), so the measured ratio is 0.55-0.7.
/// The design report suggested 0.6; that missed most PP-OCR furigana boxes on
/// ocr-synth-v1, so 0.75 is used (tuned on that set; same-size lines are ~1.0).
pub const FURIGANA_RATIO: f32 = 0.75;

/// Drop boxes much thinner than the body text: furigana rows (or columns) sit
/// next to their base text at about half its size. The body thickness is the
/// median line thickness weighted by character count, so short furigana runs
/// and spurious detections (a background shape read as one character) cannot
/// set the reference.
pub fn drop_furigana(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let vertical = looks_vertical(&lines);
    let thick = |l: &OcrLine| if vertical { w(&l.bbox) } else { h(&l.bbox) };
    let mut weighted: Vec<(f32, usize)> = lines
        .iter()
        .map(|l| (thick(l), l.text.chars().count().max(1)))
        .collect();
    weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = weighted.iter().map(|x| x.1).sum();
    let mut acc = 0;
    let mut body = 0.0f32;
    for (t, n) in &weighted {
        acc += n;
        if 2 * acc >= total {
            body = *t;
            break;
        }
    }
    lines
        .into_iter()
        .filter(|l| thick(l) >= FURIGANA_RATIO * body)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str, b: [f32; 4]) -> OcrLine {
        OcrLine {
            text: t.into(),
            bbox: b,
            conf: 1.0,
        }
    }

    fn texts(v: &[OcrLine]) -> Vec<&str> {
        v.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn horizontal_rows_then_left_to_right() {
        let v = vec![
            line("c", [10.0, 60.0, 200.0, 90.0]),
            line("b", [120.0, 12.0, 300.0, 40.0]),
            line("a", [10.0, 10.0, 110.0, 42.0]),
        ];
        assert_eq!(texts(&reading_order(v)), vec!["a", "b", "c"]);
    }

    #[test]
    fn vertical_columns_right_to_left() {
        let v = vec![
            line("left", [10.0, 10.0, 40.0, 300.0]),
            line("right-bottom", [60.0, 200.0, 90.0, 400.0]),
            line("right-top", [60.0, 10.0, 90.0, 190.0]),
        ];
        assert_eq!(
            texts(&reading_order(v)),
            vec!["right-top", "right-bottom", "left"]
        );
    }

    #[test]
    fn furigana_rows_are_dropped() {
        let v = vec![
            line("きょう", [20.0, 0.0, 60.0, 12.0]),
            line("今日は雨", [10.0, 14.0, 200.0, 40.0]),
            line("明日", [10.0, 50.0, 80.0, 76.0]),
        ];
        assert_eq!(texts(&drop_furigana(v)), vec!["今日は雨", "明日"]);
    }

    #[test]
    fn spurious_tall_box_does_not_set_reference() {
        let v = vec![
            line("1", [0.0, 0.0, 90.0, 115.0]),
            line("「経験値を百獲得した。」", [60.0, 30.0, 480.0, 77.0]),
        ];
        assert_eq!(
            texts(&drop_furigana(v)),
            vec!["1", "「経験値を百獲得した。」"]
        );
    }
}
