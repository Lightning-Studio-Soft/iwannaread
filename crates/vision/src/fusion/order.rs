//! Reading order for detected lines.

use iwr_core::Rect;

use crate::OcrLine;

/// True when most boxes are tall, i.e. the text is in vertical columns.
pub fn looks_vertical(boxes: &[Rect]) -> bool {
    let tall = boxes.iter().filter(|b| b.height > 1.5 * b.width).count();
    let wide = boxes.iter().filter(|b| b.width > 1.5 * b.height).count();
    tall > wide
}

/// Indices of `boxes` in reading order.
///
/// - Horizontal text: rows top to bottom, then left to right within a row.
/// - Vertical text (most boxes tall): columns right to left, then top to
///   bottom within a column.
///
/// Two boxes share a row (column) when they overlap by more than half of the
/// thinner one across the line direction. Engine order is never trusted.
pub fn reading_order_indices(boxes: &[Rect]) -> Vec<usize> {
    let vertical = looks_vertical(boxes);
    // Extent across the line direction (y for rows, -x for columns).
    let across = |b: &Rect| {
        if vertical {
            (-b.right(), -b.x)
        } else {
            (b.y, b.bottom())
        }
    };
    let along = |b: &Rect| if vertical { b.y } else { b.x };
    let mut idx: Vec<usize> = (0..boxes.len()).collect();
    // Ties on the centre are broken by the boxes themselves, never by their
    // input position: rows form greedily in this order, so an input-order
    // tie-break made the grouping depend on the engine's order (found by
    // the `reading_order_is_a_permutation_independent_of_input_order` property).
    idx.sort_by(|&a, &b| {
        let (ba, bb) = (&boxes[a], &boxes[b]);
        let (a0, a1) = across(ba);
        let (b0, b1) = across(bb);
        (a0 + a1)
            .total_cmp(&(b0 + b1))
            .then(a0.total_cmp(&b0))
            .then(along(ba).total_cmp(&along(bb)))
            .then(ba.width.total_cmp(&bb.width))
            .then(ba.height.total_cmp(&bb.height))
            .then(a.cmp(&b))
    });
    let mut groups: Vec<(f32, f32, Vec<usize>)> = Vec::new();
    for i in idx {
        let (l0, l1) = across(&boxes[i]);
        match groups.last_mut() {
            Some((g0, g1, members))
                if (l1.min(*g1) - l0.max(*g0)).max(0.0) > 0.5 * (l1 - l0).min(*g1 - *g0) =>
            {
                *g0 = g0.min(l0);
                *g1 = g1.max(l1);
                members.push(i);
            }
            _ => groups.push((l0, l1, vec![i])),
        }
    }
    let mut out = Vec::with_capacity(boxes.len());
    for (_, _, mut members) in groups {
        // Stable: exact ties keep their (geometric) order across the line.
        members.sort_by(|&a, &b| along(&boxes[a]).total_cmp(&along(&boxes[b])));
        out.extend(members);
    }
    out
}

/// Sort lines into reading order (see [`reading_order_indices`]).
pub fn reading_order(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let boxes: Vec<Rect> = lines.iter().map(|l| l.bbox).collect();
    let order = reading_order_indices(&boxes);
    let mut slots: Vec<Option<OcrLine>> = lines.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> OcrLine {
        OcrLine {
            text: t.into(),
            confidence: 1.0,
            bbox: Rect::new(x0, y0, x1 - x0, y1 - y0),
            vertical: y1 - y0 > 1.5 * (x1 - x0),
        }
    }

    fn texts(v: &[OcrLine]) -> Vec<&str> {
        v.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn horizontal_rows_then_left_to_right() {
        let v = vec![
            line("c", 10.0, 60.0, 200.0, 90.0),
            line("b", 120.0, 12.0, 300.0, 40.0),
            line("a", 10.0, 10.0, 110.0, 42.0),
        ];
        assert_eq!(texts(&reading_order(v)), vec!["a", "b", "c"]);
    }

    #[test]
    fn vertical_columns_right_to_left() {
        let v = vec![
            line("left", 10.0, 10.0, 40.0, 300.0),
            line("right-bottom", 60.0, 200.0, 90.0, 400.0),
            line("right-top", 60.0, 10.0, 90.0, 190.0),
        ];
        assert_eq!(
            texts(&reading_order(v)),
            vec!["right-top", "right-bottom", "left"]
        );
    }

    #[test]
    fn empty_and_single() {
        assert!(reading_order(Vec::new()).is_empty());
        assert_eq!(
            reading_order_indices(&[Rect::new(0.0, 0.0, 1.0, 1.0)]),
            vec![0]
        );
    }
}
