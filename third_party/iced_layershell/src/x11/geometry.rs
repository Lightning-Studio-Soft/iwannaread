//! Pure helpers of the X11 backend (iwannaread patch 0004): where a
//! layer-shell surface goes on an output, scales and regions. No X calls, so
//! they are unit-tested.

use layershellev::reexport::Anchor;

/// A rectangle in some coordinate space (logical pixels or X root pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn contains_point(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x
            && o.y >= self.y
            && o.x + o.width <= self.x + self.width
            && o.y + o.height <= self.y + self.height
    }
}

/// The part of a monitor a managed window can cover: the monitor cut to the
/// work area rect (from `_GTK_WORKAREAS_D<n>`, one per monitor, or
/// `_NET_WORKAREA`) that overlaps it most. Mutter keeps undecorated managed
/// windows inside the work area, so a monitor-sized overlay would sit below
/// its top bar's strut, shifted from where the app draws. No overlap: the
/// whole monitor.
pub fn usable(monitor: Rect, workareas: &[Rect]) -> Rect {
    let cut = |w: &Rect| {
        let x0 = monitor.x.max(w.x);
        let y0 = monitor.y.max(w.y);
        let x1 = (monitor.x + monitor.width).min(w.x + w.width);
        let y1 = (monitor.y + monitor.height).min(w.y + w.height);
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    };
    workareas
        .iter()
        .filter_map(cut)
        .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .unwrap_or(monitor)
}

/// The window of a layer-shell surface on an output, in logical pixels:
/// what `zwlr_layer_surface_v1` would give it. A zero or missing size along
/// an axis anchored on both edges fills the output minus the margins; a
/// zero size along an axis anchored on one edge or none takes the whole
/// output's extent, as compositors do for such a surface.
pub fn place(
    output: Rect,
    anchor: Anchor,
    margin: (i32, i32, i32, i32),
    size: Option<(u32, u32)>,
) -> Rect {
    let (top, right, bottom, left) = (
        f64::from(margin.0),
        f64::from(margin.1),
        f64::from(margin.2),
        f64::from(margin.3),
    );
    let (sw, sh) = size.unwrap_or((0, 0));
    let axis = |start: bool, end: bool, want: u32, origin: f64, extent: f64, m0: f64, m1: f64| {
        let len = if want > 0 {
            f64::from(want)
        } else if start && end {
            extent - m0 - m1
        } else {
            extent
        }
        .max(1.0);
        let pos = match (start, end) {
            (true, false) => origin + m0,
            (false, true) => origin + extent - m1 - len,
            // Both or neither: centred between the margins.
            _ => origin + m0 + ((extent - m0 - m1) - len) / 2.0,
        };
        (pos, len)
    };
    let (x, width) = axis(
        anchor.contains(Anchor::Left),
        anchor.contains(Anchor::Right),
        sw,
        output.x,
        output.width,
        left,
        right,
    );
    let (y, height) = axis(
        anchor.contains(Anchor::Top),
        anchor.contains(Anchor::Bottom),
        sh,
        output.y,
        output.height,
        top,
        bottom,
    );
    Rect::new(x, y, width, height)
}

/// The scale an X11 client renders at: `Xft.dpi / 96` (S1: GNOME sets
/// `Xft.dpi` from its UI scale through gsd-xsettings). Missing, unparsable or
/// absurd values mean 1.
pub fn scale_from_dpi(dpi: Option<f64>) -> f64 {
    match dpi {
        Some(d) if d.is_finite() && (24.0..=960.0).contains(&d) => d / 96.0,
        _ => 1.0,
    }
}

/// Logical rectangles to X pixels: the smallest whole-pixel rectangles that
/// cover them, empty ones dropped.
pub fn to_pixels(rects: &[(i32, i32, i32, i32)], scale: f64) -> Vec<(i16, i16, u16, u16)> {
    rects
        .iter()
        .filter(|r| r.2 > 0 && r.3 > 0)
        .map(|&(x, y, w, h)| {
            let x0 = (f64::from(x) * scale).floor();
            let y0 = (f64::from(y) * scale).floor();
            let x1 = (f64::from(x + w) * scale).ceil();
            let y1 = (f64::from(y + h) * scale).ceil();
            (
                clamp_i16(x0),
                clamp_i16(y0),
                clamp_u16(x1 - x0),
                clamp_u16(y1 - y0),
            )
        })
        .collect()
}

fn clamp_i16(v: f64) -> i16 {
    v.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
}

fn clamp_u16(v: f64) -> u16 {
    v.clamp(0.0, f64::from(u16::MAX)) as u16
}

/// Whether `new` reaches outside `old`: some new rectangle is not inside any
/// old one. Mutter honours such a change of a mapped window's input shape
/// only 1–2 times in 10, so the backend withdraws and re-maps the window to
/// apply it (S1). Conservative: a rectangle covered only by several old ones
/// counts as grown.
pub fn grows(old: &[(i16, i16, u16, u16)], new: &[(i16, i16, u16, u16)]) -> bool {
    let r = |&(x, y, w, h): &(i16, i16, u16, u16)| {
        Rect::new(f64::from(x), f64::from(y), f64::from(w), f64::from(h))
    };
    new.iter()
        .map(r)
        .any(|n| !old.iter().map(r).any(|o| o.contains(&n)))
}

/// The output that holds a point, else the primary one, else the first.
pub fn output_at<'a, O>(
    outputs: &'a [O],
    rect: impl Fn(&O) -> Rect,
    primary: impl Fn(&O) -> bool,
    point: Option<(f64, f64)>,
) -> Option<&'a O> {
    point
        .and_then(|(x, y)| outputs.iter().find(|o| rect(o).contains_point(x, y)))
        .or_else(|| outputs.iter().find(|o| primary(o)))
        .or_else(|| outputs.first())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: Rect = Rect::new(1920.0, 0.0, 1280.0, 800.0);

    #[test]
    fn usable_cuts_the_monitor_to_its_work_area() {
        // GNOME's top bar (32 px) on the left monitor of two.
        let left = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let areas = [Rect::new(0.0, 32.0, 1920.0, 1048.0), OUT];
        assert_eq!(usable(left, &areas), Rect::new(0.0, 32.0, 1920.0, 1048.0));
        assert_eq!(usable(OUT, &areas), OUT);
        // One screen-wide `_NET_WORKAREA` spanning both monitors.
        let screen = [Rect::new(0.0, 32.0, 3200.0, 1048.0)];
        assert_eq!(usable(OUT, &screen), Rect::new(1920.0, 32.0, 1280.0, 768.0));
        // Nothing overlapping: the whole monitor.
        assert_eq!(usable(left, &[OUT]), left);
        assert_eq!(usable(left, &[]), left);
    }

    #[test]
    fn all_four_anchors_fill_the_output() {
        let all = Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right;
        assert_eq!(place(OUT, all, (0, 0, 0, 0), None), OUT);
    }

    #[test]
    fn a_side_sheet_keeps_its_width_on_its_edge() {
        let a = Anchor::Top | Anchor::Bottom | Anchor::Right;
        let r = place(OUT, a, (0, 0, 0, 0), Some((420, 0)));
        assert_eq!(r, Rect::new(1920.0 + 1280.0 - 420.0, 0.0, 420.0, 800.0));
        let a = Anchor::Top | Anchor::Bottom | Anchor::Left;
        let r = place(OUT, a, (10, 0, 10, 5), Some((420, 0)));
        assert_eq!(r, Rect::new(1925.0, 10.0, 420.0, 780.0));
    }

    #[test]
    fn unanchored_sized_surfaces_are_centred() {
        let r = place(OUT, Anchor::empty(), (0, 0, 0, 0), Some((200, 100)));
        assert_eq!(r, Rect::new(1920.0 + 540.0, 350.0, 200.0, 100.0));
    }

    #[test]
    fn dpi_gives_the_scale() {
        assert_eq!(scale_from_dpi(Some(96.0)), 1.0);
        assert_eq!(scale_from_dpi(Some(120.0)), 1.25);
        assert_eq!(scale_from_dpi(Some(192.0)), 2.0);
        assert_eq!(scale_from_dpi(None), 1.0);
        assert_eq!(scale_from_dpi(Some(0.0)), 1.0);
        assert_eq!(scale_from_dpi(Some(f64::NAN)), 1.0);
    }

    #[test]
    fn regions_cover_whole_pixels() {
        assert_eq!(
            to_pixels(&[(10, 20, 30, 40), (0, 0, 0, 5)], 1.25),
            vec![(12, 25, 38, 50)]
        );
        assert_eq!(to_pixels(&[(1, 1, 1, 1)], 1.5), vec![(1, 1, 2, 2)]);
    }

    #[test]
    fn growing_is_reaching_outside_the_old_region() {
        let grip = (100, 100, 40, 10);
        let full = (0, 0, 1280, 800);
        assert!(grows(&[], &[grip]));
        assert!(grows(&[grip], &[full]));
        assert!(!grows(&[full], &[grip]));
        assert!(!grows(&[grip], &[]));
        assert!(!grows(&[grip], &[grip]));
        assert!(grows(&[grip], &[(101, 100, 40, 10)]));
    }

    #[test]
    fn the_output_under_the_pointer_wins() {
        let outs = [
            (Rect::new(0.0, 0.0, 100.0, 100.0), false),
            (Rect::new(100.0, 0.0, 100.0, 100.0), true),
        ];
        let at = |p| output_at(&outs, |o| o.0, |o| o.1, p).map(|o| o.0.x);
        assert_eq!(at(Some((50.0, 50.0))), Some(0.0));
        assert_eq!(at(Some((150.0, 50.0))), Some(100.0));
        assert_eq!(at(None), Some(100.0));
        assert_eq!(at(Some((500.0, 50.0))), Some(100.0));
    }
}
