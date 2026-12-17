//! Panel placement math, shared by every surface backend.
//!
//! Everything here works in **global logical coordinates** (the compositor's
//! output layout), so moving the panel between monitors is just choosing which
//! output's surface draws it. Pure functions only: easy to test, and the same
//! on Wayland, X11, Win32 and AppKit.

use iwr_core::{Point, Rect, Size, clamp_f32};
use serde::{Deserialize, Serialize};

pub use crate::output::Output;

/// Body text size from the design report: about 46 px on a 1080 px tall
/// output, scaled with output height, never below the 18 px floor.
pub fn text_size_for_output(output_height: f32) -> f32 {
    (46.0 * output_height / 1080.0).max(18.0).round()
}

/// The default subtitle-bar placement: bottom centre of the output, 70% wide
/// (at most 1400 logical px), lifted 8% of the height off the bottom edge.
pub fn subtitle_rect(output: &Rect, panel_height: f32) -> Rect {
    let width = (output.width * 0.70).min(1400.0);
    let x = output.x + (output.width - width) / 2.0;
    let y = output.bottom() - output.height * 0.08 - panel_height;
    Rect::new(x, y.max(output.y), width, panel_height)
}

/// The 3×3 position grid (the non-drag alternative WCAG 2.5.7 asks for).
/// `col` and `row` are 0..=2; out-of-range values are clamped.
pub fn grid_rect(output: &Rect, col: u8, row: u8, panel: Size) -> Rect {
    let margin = (output.width.min(output.height) * 0.04).round();
    let free_w = (output.width - 2.0 * margin - panel.width).max(0.0);
    let free_h = (output.height - 2.0 * margin - panel.height).max(0.0);
    let fx = f32::from(col.min(2)) / 2.0;
    let fy = f32::from(row.min(2)) / 2.0;
    Rect::new(
        output.x + margin + free_w * fx,
        output.y + margin + free_h * fy,
        panel.width,
        panel.height,
    )
}

/// A guide line shown while dragging when the panel snapped to something.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Guide {
    /// A vertical line at global x.
    Vertical(f32),
    /// A horizontal line at global y.
    Horizontal(f32),
}

/// Magnetic snapping (design report: 10 px, KWin's zone). Pulls the panel onto
/// the output's edges and horizontal centre line, and onto the edges of each
/// `target` (the captured dialogue region, the game window). Returns the
/// snapped rectangle and the guides to draw.
pub fn snap(panel: Rect, output: &Rect, targets: &[Rect], threshold: f32) -> (Rect, Vec<Guide>) {
    // Candidate x positions for the panel's left edge, with the guide each draws.
    let mut xs: Vec<(f32, Guide)> = vec![
        (output.x, Guide::Vertical(output.x)),
        (
            output.right() - panel.width,
            Guide::Vertical(output.right()),
        ),
        (
            output.x + (output.width - panel.width) / 2.0,
            Guide::Vertical(output.x + output.width / 2.0),
        ),
    ];
    let mut ys: Vec<(f32, Guide)> = vec![
        (output.y, Guide::Horizontal(output.y)),
        (
            output.bottom() - panel.height,
            Guide::Horizontal(output.bottom()),
        ),
    ];
    for t in targets {
        xs.push((t.x, Guide::Vertical(t.x)));
        xs.push((t.right() - panel.width, Guide::Vertical(t.right())));
        xs.push((
            t.x + (t.width - panel.width) / 2.0,
            Guide::Vertical(t.x + t.width / 2.0),
        ));
        // Sit exactly on, just above, or just below the target.
        ys.push((t.y, Guide::Horizontal(t.y)));
        ys.push((t.y - panel.height, Guide::Horizontal(t.y)));
        ys.push((t.bottom(), Guide::Horizontal(t.bottom())));
        ys.push((t.bottom() - panel.height, Guide::Horizontal(t.bottom())));
    }
    let pick = |pos: f32, cands: &[(f32, Guide)]| -> Option<(f32, Guide)> {
        cands
            .iter()
            .copied()
            .filter(|(c, _)| (pos - c).abs() <= threshold)
            .min_by(|a, b| (pos - a.0).abs().total_cmp(&(pos - b.0).abs()))
    };
    let mut out = panel;
    let mut guides = Vec::new();
    if let Some((x, g)) = pick(panel.x, &xs) {
        out.x = x;
        guides.push(g);
    }
    if let Some((y, g)) = pick(panel.y, &ys) {
        out.y = y;
        guides.push(g);
    }
    (out, guides)
}

/// The output containing `p`, if any.
pub fn output_at(outputs: &[Output], p: Point) -> Option<&Output> {
    outputs.iter().find(|o| o.rect.contains(p))
}

fn centre(r: &Rect) -> Point {
    Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0)
}

/// The output the panel belongs to: the one containing its centre, else the
/// nearest one. `None` only when there are no outputs.
pub fn output_for_panel<'a>(outputs: &'a [Output], panel: &Rect) -> Option<&'a Output> {
    let c = centre(panel);
    output_at(outputs, c).or_else(|| {
        outputs.iter().min_by(|a, b| {
            let da = dist2(c, &a.rect);
            let db = dist2(c, &b.rect);
            da.total_cmp(&db)
        })
    })
}

fn dist2(p: Point, r: &Rect) -> f32 {
    let dx = (r.x - p.x).max(0.0).max(p.x - r.right());
    let dy = (r.y - p.y).max(0.0).max(p.y - r.bottom());
    dx * dx + dy * dy
}

/// Keep the panel fully visible: move it inside the output that should own it
/// (after a monitor was unplugged, resized or rearranged).
pub fn clamp_to_outputs(panel: Rect, outputs: &[Output]) -> Rect {
    match output_for_panel(outputs, &panel) {
        Some(o) => panel.clamp_within(&o.rect),
        None => panel,
    }
}

/// A rounded rectangle as a union of plain rectangles: blur regions are
/// `wl_region`s, which have no radius (only KDE's blur takes one). Each corner
/// becomes `steps` strips, inset to stay inside the circle, so the blur never
/// shows past the backplate's rounded corners.
pub fn rounded_region(r: &Rect, radius: f32, steps: u32) -> Vec<Rect> {
    let radius = radius.min(r.width / 2.0).min(r.height / 2.0).max(0.0);
    if radius < 1.0 || steps == 0 {
        return vec![*r];
    }
    let band = radius / steps as f32;
    let mut out = vec![Rect::new(
        r.x,
        r.y + radius,
        r.width,
        r.height - 2.0 * radius,
    )];
    for i in 0..steps {
        // Distance from the corner circle's centre to this strip's outer edge.
        let dy = radius - i as f32 * band;
        let inset = radius - (radius * radius - dy * dy).max(0.0).sqrt();
        let (x, w) = (r.x + inset, r.width - 2.0 * inset);
        out.push(Rect::new(x, r.y + i as f32 * band, w, band));
        out.push(Rect::new(x, r.bottom() - (i + 1) as f32 * band, w, band));
    }
    out
}

/// Make a panel dropped on `output` fit it: shrink it to at most 96% of the
/// output (keeping its aspect ratio when `keep_aspect`, as the translated copy
/// does), keep its centre where it was dropped, then move it fully inside.
pub fn fit_to_output(panel: Rect, output: &Rect, keep_aspect: bool) -> Rect {
    let (max_w, max_h) = (output.width * 0.96, output.height * 0.96);
    let (w, h) = if keep_aspect {
        let s = (max_w / panel.width).min(max_h / panel.height).min(1.0);
        (panel.width * s, panel.height * s)
    } else {
        (panel.width.min(max_w), panel.height.min(max_h))
    };
    let (cx, cy) = (panel.x + panel.width / 2.0, panel.y + panel.height / 2.0);
    Rect::new(cx - w / 2.0, cy - h / 2.0, w, h).clamp_within(output)
}

/// Which corner or edge of the panel is being dragged to resize it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Handle {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Resize from `handle` by (dx, dy), keeping the opposite corner fixed and the
/// size at least `min`.
pub fn resize(panel: Rect, handle: Handle, dx: f32, dy: f32, min: Size) -> Rect {
    let (mut l, mut t, mut r, mut b) = (panel.x, panel.y, panel.right(), panel.bottom());
    match handle {
        Handle::TopLeft => {
            l = (l + dx).min(r - min.width);
            t = (t + dy).min(b - min.height);
        }
        Handle::TopRight => {
            r = (r + dx).max(l + min.width);
            t = (t + dy).min(b - min.height);
        }
        Handle::BottomLeft => {
            l = (l + dx).min(r - min.width);
            b = (b + dy).max(t + min.height);
        }
        Handle::BottomRight => {
            r = (r + dx).max(l + min.width);
            b = (b + dy).max(t + min.height);
        }
    }
    Rect::new(l, t, r - l, b - t)
}

/// "Follow the game window": the panel keeps its offset from the window's
/// top-left corner. `offset` is panel.origin - window.origin when the user
/// placed it.
pub fn follow(window: &Rect, offset: Point, size: Size) -> Rect {
    Rect::new(
        window.x + offset.x,
        window.y + offset.y,
        size.width,
        size.height,
    )
}

/// A drag shorter than this (either side) is a click, not a selection.
pub const MIN_SELECTION: f32 = 16.0;

/// The rectangle a picker drag from `a` to `b` selects, kept inside `bounds`
/// (the output it started on). Either drag direction works.
pub fn selection(a: Point, b: Point, bounds: &Rect) -> Rect {
    let cx = |x: f32| clamp_f32(x, bounds.x, bounds.right());
    let cy = |y: f32| clamp_f32(y, bounds.y, bounds.bottom());
    let (x0, x1) = (cx(a.x.min(b.x)), cx(a.x.max(b.x)));
    let (y0, y1) = (cy(a.y.min(b.y)), cy(a.y.max(b.y)));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The smallest candidate box containing `p`: a click in the picker selects
/// the detected text box under the pointer.
pub fn candidate_at(candidates: &[Rect], p: Point) -> Option<Rect> {
    candidates
        .iter()
        .filter(|r| r.contains(p))
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .copied()
}

/// `content` scaled to fit inside `into` with its aspect ratio kept, centred
/// (letterboxed).
pub fn fit_aspect(content: Size, into: &Rect) -> Rect {
    if content.width <= 0.0 || content.height <= 0.0 {
        return *into;
    }
    let s = (into.width / content.width).min(into.height / content.height);
    let (w, h) = (content.width * s, content.height * s);
    Rect::new(
        into.x + (into.width - w) / 2.0,
        into.y + (into.height - h) / 2.0,
        w,
        h,
    )
}

/// Where the translated mirror of an external source (a console through a
/// capture card) opens: the frame's aspect, as large as fits in 80% of the
/// output, centred. It is a panel like the copy, so the user can move it.
pub fn mirror_panel_rect(frame: Size, output: &Rect) -> Rect {
    let inset = Rect::new(
        output.x + output.width * 0.1,
        output.y + output.height * 0.1,
        output.width * 0.8,
        output.height * 0.8,
    );
    fit_aspect(frame, &inset)
}

/// Map `r` from the coordinate frame `from` into `to` (scale and offset per
/// axis). Used to draw the area's blocks inside the copy panel.
pub fn map_rect(r: &Rect, from: &Rect, to: &Rect) -> Rect {
    let sx = if from.width > 0.0 {
        to.width / from.width
    } else {
        1.0
    };
    let sy = if from.height > 0.0 {
        to.height / from.height
    } else {
        1.0
    };
    Rect::new(
        to.x + (r.x - from.x) * sx,
        to.y + (r.y - from.y) * sy,
        r.width * sx,
        r.height * sy,
    )
}

/// The subtitle bar's slot, kept off the text it translates: the default
/// bottom slot, unless it would cover one of `avoid` (the source region),
/// then just above it, or just below it when there is no room above.
pub fn subtitle_rect_avoiding(output: &Rect, panel_height: f32, avoid: &[Rect]) -> Rect {
    let slot = subtitle_rect(output, panel_height);
    let gap = 12.0;
    let Some(hit) = avoid
        .iter()
        .filter(|a| intersects(a, &slot))
        .min_by(|a, b| a.y.total_cmp(&b.y))
    else {
        return slot;
    };
    let above = hit.y - gap - panel_height;
    if above >= output.y {
        return Rect::new(slot.x, above, slot.width, panel_height);
    }
    let below = hit.bottom() + gap;
    if below + panel_height <= output.bottom() {
        return Rect::new(slot.x, below, slot.width, panel_height);
    }
    slot
}

/// The overlap of two rectangles, if they overlap.
pub fn intersection(a: &Rect, b: &Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = (a.right().min(b.right()), a.bottom().min(b.bottom()));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// Whether two rectangles overlap (touching edges do not count).
pub fn intersects(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// Where the translated copy of `area` opens: on another monitor when there
/// is one (the largest), filling 90% of it; otherwise in a corner of the
/// area's own monitor at 40% of its width: the first of top-right, top-left,
/// bottom-right, bottom-left that covers neither the area nor any rect in
/// `avoid` (detected text), else top-right. The area's aspect ratio is kept.
pub fn copy_panel_rect(area: &Rect, outputs: &[Output], avoid: &[Rect]) -> Rect {
    let centre = Point::new(area.x + area.width / 2.0, area.y + area.height / 2.0);
    let home = output_at(outputs, centre).or(outputs.first());
    let other = outputs
        .iter()
        .filter(|o| Some(o.name.as_str()) != home.map(|h| h.name.as_str()))
        .max_by(|a, b| (a.rect.width * a.rect.height).total_cmp(&(b.rect.width * b.rect.height)));
    let aspect = Size::new(area.width.max(1.0), area.height.max(1.0));
    match (other, home) {
        (Some(o), _) => {
            let r = &o.rect;
            let inner = Rect::new(
                r.x + r.width * 0.05,
                r.y + r.height * 0.05,
                r.width * 0.9,
                r.height * 0.9,
            );
            fit_aspect(aspect, &inner)
        }
        (None, Some(h)) => {
            let r = &h.rect;
            let margin = r.width.min(r.height) * 0.04;
            let w = r.width * 0.4;
            let f = fit_aspect(aspect, &Rect::new(0.0, 0.0, w, r.height * 0.5));
            let (left, right) = (r.x + margin, r.right() - margin - f.width);
            let (top, bottom) = (r.y + margin, r.bottom() - margin - f.height);
            let corners = [(right, top), (left, top), (right, bottom), (left, bottom)]
                .map(|(x, y)| Rect::new(x, y, f.width, f.height));
            corners
                .iter()
                .find(|c| !intersects(c, area) && !avoid.iter().any(|t| intersects(c, t)))
                .copied()
                .unwrap_or(corners[0])
        }
        (None, None) => *area,
    }
}

/// Like [`attach_bar`], but a side that would cover one of `avoid` (the
/// game's source text) is skipped when the other side is free.
pub fn attach_bar_avoiding(
    anchor: &Rect,
    size: Size,
    bounds: &Rect,
    gap: f32,
    avoid: &[Rect],
) -> Rect {
    let default = attach_bar(anchor, size, bounds, gap);
    let free = |r: &Rect| !avoid.iter().any(|a| intersects(a, r));
    if free(&default) {
        return default;
    }
    let max_x = (bounds.right() - size.width).max(bounds.x);
    let x = clamp_f32(anchor.x, bounds.x, max_x);
    let below = Rect::new(x, anchor.bottom() + gap, size.width, size.height);
    let above = Rect::new(x, anchor.y - gap - size.height, size.width, size.height);
    let fits = |r: &Rect| r.y >= bounds.y && r.bottom() <= bounds.bottom();
    [below, above]
        .into_iter()
        .find(|r| fits(r) && free(r))
        .unwrap_or(default)
}

/// A bar of `size` attached under `anchor` (gap `gap`), or above it when it
/// does not fit below, or inside its bottom edge when it fits neither way;
/// kept horizontally inside `bounds`.
pub fn attach_bar(anchor: &Rect, size: Size, bounds: &Rect, gap: f32) -> Rect {
    let below = anchor.bottom() + gap;
    let above = anchor.y - gap - size.height;
    let y = if below + size.height <= bounds.bottom() {
        below
    } else if above >= bounds.y {
        above
    } else {
        (anchor.bottom() - gap - size.height).max(bounds.y)
    };
    let max_x = (bounds.right() - size.width).max(bounds.x);
    let x = clamp_f32(anchor.x, bounds.x, max_x);
    Rect::new(x, y, size.width, size.height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_keeps_the_frame_aspect_inside_the_output() {
        // A 1080p console picture on the user's 4K monitor at 200% (1920x1080 logical, at 1707,0).
        let o = Rect::new(1707.0, 0.0, 1920.0, 1080.0);
        let m = mirror_panel_rect(Size::new(1920.0, 1080.0), &o);
        assert!((m.width / m.height - 16.0 / 9.0).abs() < 1e-3);
        assert!((m.width - 1536.0).abs() < 0.5);
        assert!(m.x >= o.x && m.right() <= o.right() && m.y >= o.y && m.bottom() <= o.bottom());
        // A 4:3 picture on a 16:10 monitor: height-bound, centred.
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let m = mirror_panel_rect(Size::new(640.0, 480.0), &o);
        assert!((m.height - 640.0).abs() < 0.5);
        assert!((m.x + m.width / 2.0 - 640.0).abs() < 0.5);
    }

    fn out(name: &str, x: f32, y: f32, w: f32, h: f32) -> Output {
        Output::new(name, Rect::new(x, y, w, h))
    }

    #[test]
    fn text_size_scales_and_floors() {
        assert_eq!(text_size_for_output(1080.0), 46.0);
        assert_eq!(text_size_for_output(2160.0), 92.0);
        assert_eq!(text_size_for_output(800.0), 34.0);
        assert_eq!(text_size_for_output(300.0), 18.0);
    }

    #[test]
    fn subtitle_bar_is_bottom_centre() {
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let r = subtitle_rect(&o, 120.0);
        assert_eq!(r.width, 896.0);
        assert_eq!(r.x, 192.0);
        assert_eq!(r.bottom(), 800.0 - 64.0);
    }

    #[test]
    fn grid_corners_and_centre() {
        let o = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let p = Size::new(200.0, 100.0);
        assert_eq!(grid_rect(&o, 0, 0, p), Rect::new(40.0, 40.0, 200.0, 100.0));
        assert_eq!(
            grid_rect(&o, 1, 1, p),
            Rect::new(400.0, 450.0, 200.0, 100.0)
        );
        assert_eq!(
            grid_rect(&o, 2, 2, p),
            Rect::new(760.0, 860.0, 200.0, 100.0)
        );
    }

    #[test]
    fn snaps_onto_dialogue_region_and_reports_guides() {
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let dialogue = Rect::new(64.0, 560.0, 1152.0, 200.0);
        // Panel just above the dialogue box, 6 px off its top edge.
        let panel = Rect::new(300.0, 560.0 - 120.0 + 6.0, 600.0, 120.0);
        let (s, guides) = snap(panel, &o, &[dialogue], 10.0);
        assert_eq!(s.y, 440.0);
        assert!(guides.contains(&Guide::Horizontal(560.0)));
    }

    #[test]
    fn leaves_free_positions_alone() {
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let panel = Rect::new(150.0, 333.0, 700.0, 150.0);
        let (s, guides) = snap(panel, &o, &[], 10.0);
        assert_eq!(s, panel);
        assert!(guides.is_empty());
    }

    #[test]
    fn panel_moves_to_the_output_under_its_centre() {
        let outs = [
            out("A", 0.0, 0.0, 1280.0, 800.0),
            out("B", 1280.0, 0.0, 1920.0, 1080.0),
        ];
        let p = Rect::new(1100.0, 100.0, 400.0, 100.0); // centre x = 1300 -> B
        assert_eq!(output_for_panel(&outs, &p).unwrap().name, "B");
    }

    #[test]
    fn clamp_after_unplug_brings_panel_back() {
        let outs = [out("A", 0.0, 0.0, 1280.0, 800.0)];
        let lost = Rect::new(2000.0, 900.0, 400.0, 100.0); // was on a removed output
        let r = clamp_to_outputs(lost, &outs);
        assert!(r.x >= 0.0 && r.right() <= 1280.0 && r.y >= 0.0 && r.bottom() <= 800.0);
    }

    #[test]
    fn resize_keeps_opposite_corner_and_minimum() {
        let p = Rect::new(100.0, 100.0, 400.0, 200.0);
        let min = Size::new(200.0, 80.0);
        let r = resize(p, Handle::BottomRight, 50.0, 20.0, min);
        assert_eq!(r, Rect::new(100.0, 100.0, 450.0, 220.0));
        let r = resize(p, Handle::TopLeft, 1000.0, 1000.0, min);
        assert_eq!((r.right(), r.bottom()), (500.0, 300.0));
        assert_eq!((r.width, r.height), (200.0, 80.0));
    }

    #[test]
    fn selection_normalises_and_stays_on_its_output() {
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let s = selection(Point::new(900.0, 700.0), Point::new(100.0, 500.0), &o);
        assert_eq!(s, Rect::new(100.0, 500.0, 800.0, 200.0));
        let s = selection(Point::new(1200.0, 10.0), Point::new(1500.0, -40.0), &o);
        assert_eq!(s, Rect::new(1200.0, 0.0, 80.0, 10.0));
    }

    #[test]
    fn click_picks_the_smallest_box_under_the_pointer() {
        let big = Rect::new(0.0, 500.0, 1280.0, 300.0);
        let line = Rect::new(80.0, 600.0, 600.0, 40.0);
        assert_eq!(
            candidate_at(&[big, line], Point::new(100.0, 610.0)),
            Some(line)
        );
        assert_eq!(
            candidate_at(&[big, line], Point::new(1000.0, 700.0)),
            Some(big)
        );
        assert_eq!(candidate_at(&[big, line], Point::new(10.0, 10.0)), None);
    }

    #[test]
    fn letterbox_keeps_aspect_and_centres() {
        let r = fit_aspect(Size::new(1600.0, 400.0), &Rect::new(0.0, 0.0, 800.0, 400.0));
        assert_eq!(r, Rect::new(0.0, 100.0, 800.0, 200.0));
    }

    #[test]
    fn map_rect_scales_into_the_copy() {
        let area = Rect::new(100.0, 100.0, 1000.0, 500.0);
        let view = Rect::new(2000.0, 0.0, 500.0, 250.0);
        let b = map_rect(&Rect::new(300.0, 200.0, 400.0, 100.0), &area, &view);
        assert_eq!(b, Rect::new(2100.0, 50.0, 200.0, 50.0));
    }

    #[test]
    fn copy_opens_on_the_other_monitor_when_there_is_one() {
        let outs = [
            out("A", 0.0, 0.0, 1280.0, 800.0),
            out("B", 1280.0, 0.0, 1920.0, 1080.0),
        ];
        let area = Rect::new(64.0, 560.0, 1152.0, 200.0);
        let r = copy_panel_rect(&area, &outs, &[]);
        assert!(r.x >= 1280.0 && r.right() <= 3200.0 + 1e-3);
        assert!((r.width / r.height - area.width / area.height).abs() < 1e-3);
        assert!((r.width - 1920.0 * 0.9).abs() < 1e-3);
        // One monitor: the top-right corner of the same one, 40% wide.
        let r = copy_panel_rect(&area, &outs[..1], &[]);
        assert!((r.width - 512.0).abs() < 1e-3);
        assert!(r.right() <= 1280.0 && r.y < 100.0);
    }

    #[test]
    fn toolbar_takes_the_side_without_source_text() {
        let bounds = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let bar = Size::new(600.0, 44.0);
        let panel = Rect::new(400.0, 300.0, 500.0, 80.0);
        let text = Rect::new(64.0, 400.0, 1152.0, 60.0);
        // Below would cover the text line, so it goes above.
        let r = attach_bar_avoiding(&panel, bar, &bounds, 6.0, &[text]);
        assert_eq!(r.bottom(), 294.0);
        // Nothing to avoid: the usual place below.
        let r = attach_bar_avoiding(&panel, bar, &bounds, 6.0, &[]);
        assert_eq!(r.y, 386.0);
    }

    #[test]
    fn subtitle_slot_moves_off_the_source_text() {
        let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
        // No source: the default bottom slot.
        assert_eq!(
            subtitle_rect_avoiding(&o, 60.0, &[]),
            subtitle_rect(&o, 60.0)
        );
        // A dialogue box at the bottom: the bar goes just above it.
        let dialogue = Rect::new(64.0, 560.0, 1152.0, 200.0);
        let r = subtitle_rect_avoiding(&o, 60.0, &[dialogue]);
        assert_eq!(r.bottom(), 560.0 - 12.0);
        assert!(!intersects(&r, &dialogue));
        // A source filling the screen from the top: no room above, so below.
        let tall = Rect::new(0.0, 0.0, 1280.0, 700.0);
        let r = subtitle_rect_avoiding(&o, 60.0, &[tall]);
        assert_eq!(r.y, 712.0);
    }

    #[test]
    fn rounded_region_stays_inside_the_rounded_rect() {
        let r = Rect::new(100.0, 50.0, 300.0, 80.0);
        let parts = rounded_region(&r, 10.0, 4);
        assert_eq!(parts.len(), 9);
        // Every strip is inside the rect, and the corners are cut.
        for p in &parts {
            assert!(p.x >= r.x && p.right() <= r.right() + 1e-3);
            assert!(p.y >= r.y - 1e-3 && p.bottom() <= r.bottom() + 1e-3);
        }
        let covers = |x: f32, y: f32| parts.iter().any(|p| p.contains(Point::new(x, y)));
        assert!(!covers(100.5, 50.5)); // the very corner is outside the circle
        assert!(covers(250.0, 50.5)); // the middle of the top edge is covered
        assert!(covers(100.5, 90.0)); // the middle of the left edge is covered
        // Area within 2% of the true rounded rect's.
        let area: f32 = parts.iter().map(|p| p.width * p.height).sum();
        let exact = 300.0 * 80.0 - (4.0 - std::f32::consts::PI) * 100.0;
        assert!((area - exact).abs() / exact < 0.02, "{area} vs {exact}");
        assert_eq!(rounded_region(&r, 0.0, 4), vec![r]);
    }

    #[test]
    fn dropped_panel_fits_its_new_monitor() {
        let small = Rect::new(0.0, 0.0, 1280.0, 800.0);
        // A 1728x278 copy dropped half off the left edge of a 1280-wide monitor.
        let r = fit_to_output(Rect::new(-244.0, 501.0, 1728.0, 278.0), &small, true);
        assert!(r.x >= 0.0 && r.right() <= 1280.0 && r.bottom() <= 800.0);
        assert!((r.width - 1280.0 * 0.96).abs() < 1e-3);
        assert!((r.width / r.height - 1728.0 / 278.0).abs() < 1e-3);
        // A panel that already fits only moves inside.
        let r = fit_to_output(Rect::new(1200.0, 100.0, 400.0, 100.0), &small, true);
        assert_eq!(r, Rect::new(880.0, 100.0, 400.0, 100.0));
        // Without aspect: only the oversized side shrinks.
        let r = fit_to_output(Rect::new(0.0, 0.0, 2000.0, 100.0), &small, false);
        assert!((r.width - 1228.8).abs() < 1e-3 && r.height == 100.0);
    }

    #[test]
    fn single_monitor_copy_avoids_detected_text() {
        let outs = [out("A", 0.0, 0.0, 1280.0, 800.0)];
        let area = Rect::new(141.0, 582.0, 1007.0, 162.0);
        let score = Rect::new(896.0, 32.0, 346.0, 56.0);
        let title = Rect::new(38.0, 32.0, 384.0, 56.0);
        // Score top-right: go top-left. Both taken: the bottom corners hit the
        // area, so fall back to top-right.
        let r = copy_panel_rect(&area, &outs, &[score]);
        assert!(r.x < 100.0 && r.y < 100.0);
        assert!(!intersects(&r, &score) && !intersects(&r, &area));
        let r = copy_panel_rect(&area, &outs, &[score, title]);
        assert!(r.right() > 1200.0 && r.y < 100.0);
    }

    #[test]
    fn bar_goes_below_then_above_then_inside() {
        let bounds = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let bar = Size::new(500.0, 44.0);
        let low = Rect::new(900.0, 100.0, 300.0, 100.0);
        assert_eq!(
            attach_bar(&low, bar, &bounds, 6.0),
            Rect::new(780.0, 206.0, 500.0, 44.0)
        );
        let bottom = Rect::new(10.0, 700.0, 300.0, 100.0);
        assert_eq!(attach_bar(&bottom, bar, &bounds, 6.0).y, 650.0);
        let full = Rect::new(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(attach_bar(&full, bar, &bounds, 6.0).y, 750.0);
    }

    proptest::proptest! {
        #[test]
        fn selection_is_inside_its_output(
            ax in -500f32..2000.0, ay in -500f32..1500.0, bx in -500f32..2000.0, by in -500f32..1500.0,
        ) {
            let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
            let s = selection(Point::new(ax, ay), Point::new(bx, by), &o);
            proptest::prop_assert!(s.width >= 0.0 && s.height >= 0.0);
            proptest::prop_assert!(s.x >= 0.0 && s.y >= 0.0 && s.right() <= 1280.0 && s.bottom() <= 800.0);
        }

        #[test]
        fn mapped_blocks_stay_inside_the_view(
            x in 0f32..900.0, y in 0f32..400.0, w in 1f32..100.0, h in 1f32..100.0,
            vw in 50f32..3000.0, vh in 50f32..2000.0,
        ) {
            let area = Rect::new(100.0, 100.0, 1000.0, 500.0);
            let view = fit_aspect(Size::new(area.width, area.height), &Rect::new(0.0, 0.0, vw, vh));
            let b = Rect::new(area.x + x, area.y + y, w, h);
            let m = map_rect(&b, &area, &view);
            proptest::prop_assert!(m.x >= view.x - 1e-2 && m.y >= view.y - 1e-2);
            proptest::prop_assert!(m.right() <= view.right() + 1e-2 && m.bottom() <= view.bottom() + 1e-2);
        }

        #[test]
        fn snapping_never_moves_more_than_the_threshold(
            x in -200f32..1500.0, y in -200f32..1000.0, w in 50f32..900.0, h in 30f32..400.0,
        ) {
            let o = Rect::new(0.0, 0.0, 1280.0, 800.0);
            let t = Rect::new(64.0, 560.0, 1152.0, 200.0);
            let p = Rect::new(x, y, w, h);
            let (s, _) = snap(p, &o, &[t], 10.0);
            proptest::prop_assert!((s.x - p.x).abs() <= 10.0 + 1e-3);
            proptest::prop_assert!((s.y - p.y).abs() <= 10.0 + 1e-3);
            proptest::prop_assert_eq!((s.width, s.height), (w, h));
        }

        #[test]
        fn clamped_panel_is_inside_an_output(
            x in -3000f32..5000.0, y in -3000f32..5000.0, w in 50f32..900.0, h in 30f32..400.0,
        ) {
            let outs = [out("A", 0.0, 0.0, 1280.0, 800.0), out("B", 1280.0, -200.0, 1920.0, 1080.0)];
            let r = clamp_to_outputs(Rect::new(x, y, w, h), &outs);
            let inside = outs.iter().any(|o| {
                r.x >= o.rect.x - 1e-3 && r.y >= o.rect.y - 1e-3
                    && r.right() <= o.rect.right() + 1e-3 && r.bottom() <= o.rect.bottom() + 1e-3
            });
            proptest::prop_assert!(inside);
        }
    }
}
