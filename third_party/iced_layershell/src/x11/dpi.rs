//! Per-monitor scale on X11 (iwannaread patch 0004). Plain `std`, no X
//! calls: iwr-capture includes this file too (`#[path]`), so the overlay and
//! capture map X root pixels to the same global logical coordinates, and its
//! unit tests run there (this vendored crate's tests do not build).

/// The scale one monitor renders at.
///
/// - `Xft.dpi` from `RESOURCE_MANAGER`, when set, wins for every monitor: it
///   is the scale the desktop chose for all X clients (GNOME sets it from its
///   UI scale through gsd-xsettings, S1; KDE and Xfce set it too).
///   Overriding it with a measured DPI would draw the overlay at another
///   size than every other window.
/// - Without it, the monitor's own DPI from its RandR size in millimetres,
///   over 96 and rounded to a quarter (a 27" 4K monitor, 163 dpi, is 1.75),
///   never below 1. Sizes under 100 mm or DPIs outside 48–480 are what
///   virtual and broken EDIDs report, and mean 1.
pub fn monitor_scale(xft_dpi: Option<f64>, width_px: f64, width_mm: f64) -> f64 {
    if let Some(d) = xft_dpi.filter(|d| d.is_finite() && (24.0..=960.0).contains(d)) {
        return d / 96.0;
    }
    if !(width_mm.is_finite() && width_px.is_finite()) || width_mm < 100.0 || width_px <= 0.0 {
        return 1.0;
    }
    let dpi = width_px * 25.4 / width_mm;
    if !(48.0..=480.0).contains(&dpi) {
        return 1.0;
    }
    ((dpi / 96.0 * 4.0).round() / 4.0).max(1.0)
}

/// Global logical rectangles `[x, y, width, height]` of monitors given in
/// root pixels with their scales: each size over its own monitor's scale,
/// each origin over the smallest scale. With one scale for all this is root
/// pixels over the scale. With several, monitors that touch in root pixels
/// never overlap in logical ones: a monitor of a higher scale leaves a gap
/// after it instead. A point maps through the monitor that holds it.
pub fn logical_rects(monitors: &[([f64; 4], f64)]) -> Vec<[f64; 4]> {
    let base = monitors
        .iter()
        .map(|m| valid(m.1))
        .fold(f64::INFINITY, f64::min);
    monitors
        .iter()
        .map(|&([x, y, w, h], s)| {
            let s = valid(s);
            [x / base, y / base, w / s, h / s]
        })
        .collect()
}

fn valid(s: f64) -> f64 {
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}
