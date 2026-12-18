//! The platform-free half of the Windows backends: monitor layout, physical
//! to logical conversion, where a window's content lies in a
//! Windows.Graphics.Capture frame, the changed rectangle between two frames,
//! window handles as strings and DXGI rotations. Compiled on every platform
//! so its tests run on Linux and under Wine as well as on Windows.
//!
//! Coordinates: a Per-Monitor V2 aware thread sees every window and monitor
//! rectangle in **physical pixels** of the virtual screen. The app works in
//! **global logical coordinates** (docs/surface-api.md "Coordinates"). The
//! rule, the same as the X11 backend's: a monitor's logical origin is its
//! physical origin divided by the **smallest** scale of all monitors, its
//! logical size its physical size divided by its **own** scale. Monitors
//! never overlap in logical space that way (a 4K monitor at 175 % next to a
//! 1440p one at 100 % leaves a gap between them, which nothing can be in).

use iwr_core::Rect;

use crate::{PixelRect, Transform};

/// A rectangle in physical pixels: left, top, width, height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// From a Win32 `RECT`'s edges.
    pub fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

/// One monitor as a Per-Monitor V2 aware thread sees it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MonitorPx {
    /// The GDI device name (`\\.\DISPLAY1`): the output name frames carry.
    pub device: String,
    /// `rcMonitor`, physical pixels.
    pub rect: PxRect,
    /// `rcWork` (the monitor minus the taskbar), physical pixels.
    pub work: PxRect,
    /// Effective DPI / 96 (1.75 at 168 DPI).
    pub scale: f32,
    pub primary: bool,
}

/// Each monitor's rectangle in global logical coordinates, in the order
/// given (see the module docs for the rule).
pub fn logical_layout(monitors: &[MonitorPx]) -> Vec<Rect> {
    let min_scale = monitors
        .iter()
        .map(|m| sane_scale(m.scale))
        .fold(f32::INFINITY, f32::min);
    let min_scale = if min_scale.is_finite() {
        min_scale
    } else {
        1.0
    };
    monitors
        .iter()
        .map(|m| {
            let s = sane_scale(m.scale);
            Rect::new(
                m.rect.x as f32 / min_scale,
                m.rect.y as f32 / min_scale,
                m.rect.w as f32 / s,
                m.rect.h as f32 / s,
            )
        })
        .collect()
}

fn sane_scale(s: f32) -> f32 {
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// A physical rectangle on `monitor` (whose logical rectangle is
/// `monitor_logical`) in global logical coordinates: the same conversion as
/// `iwr_surface::output::physical_to_logical`.
pub fn to_logical(r: PxRect, monitor: &MonitorPx, monitor_logical: Rect) -> Rect {
    let s = sane_scale(monitor.scale);
    Rect::new(
        monitor_logical.x + (r.x - monitor.rect.x) as f32 / s,
        monitor_logical.y + (r.y - monitor.rect.y) as f32 / s,
        r.w as f32 / s,
        r.h as f32 / s,
    )
}

/// A global logical point back in physical pixels, on the monitor whose
/// logical rectangle holds it.
pub fn point_to_physical(monitors: &[MonitorPx], x: f32, y: f32) -> Option<(i32, i32)> {
    let layout = logical_layout(monitors);
    let i = layout
        .iter()
        .position(|r| x >= r.x && y >= r.y && x < r.right() && y < r.bottom())?;
    let (m, l) = (&monitors[i], layout[i]);
    let s = sane_scale(m.scale);
    Some((
        m.rect.x + ((x - l.x) * s).floor() as i32,
        m.rect.y + ((y - l.y) * s).floor() as i32,
    ))
}

/// The window's client area covers its whole monitor (borderless
/// fullscreen, the way most games do it).
pub fn is_fullscreen(client: &PxRect, monitor: &PxRect) -> bool {
    client == monitor
}

/// Where the client area lies in a Windows.Graphics.Capture frame of the
/// window. A window item's frames show the window's visible bounds
/// (`DWMWA_EXTENDED_FRAME_BOUNDS`: title bar and borders, no drop shadow)
/// from pixel (0, 0); `content` is the frame's own `ContentSize`. Clamped to
/// the frame; `None` when nothing of the client area is in it.
pub fn client_in_frame(bounds: &PxRect, client: &PxRect, content: (u32, u32)) -> Option<PixelRect> {
    let x0 = (client.x - bounds.x).max(0);
    let y0 = (client.y - bounds.y).max(0);
    let x1 = (client.right() - bounds.x).min(content.0 as i32);
    let y1 = (client.bottom() - bounds.y).min(content.1 as i32);
    (x1 > x0 && y1 > y0).then(|| PixelRect {
        x: x0 as u32,
        y: y0 as u32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

/// A region of a window (in content pixels, as `CaptureTarget::WindowRegion`
/// gives it) inside the content's own crop of the frame.
pub fn region_in(content: PixelRect, region: &Rect) -> Option<PixelRect> {
    let r = PixelRect::clamp(*region, content.width, content.height);
    (r.width > 0 && r.height > 0).then(|| PixelRect {
        x: content.x + r.x,
        y: content.y + r.y,
        width: r.width,
        height: r.height,
    })
}

/// The smallest rectangle holding every pixel that differs between two
/// frames of the same size (BGRA, `stride` bytes a row), or `None` when they
/// are the same. Rows compare as slices; only the differing rows are
/// scanned for columns.
pub fn changed_rect(prev: &[u8], cur: &[u8], width: u32, height: u32, stride: u32) -> Option<Rect> {
    let (w, h, stride) = (width as usize, height as usize, stride as usize);
    fn row(buf: &[u8], y: usize, stride: usize, w: usize) -> Option<&[u8]> {
        buf.get(y * stride..y * stride + w * 4)
    }
    let row = |buf, y| row(buf, y, stride, w);
    let differs = |y: usize| row(prev, y) != row(cur, y);
    let top = (0..h).find(|&y| differs(y))?;
    let bottom = (top..h).rev().find(|&y| differs(y)).unwrap_or(top);
    let (mut left, mut right) = (w, 0usize);
    for y in top..=bottom {
        let (Some(a), Some(b)) = (row(prev, y), row(cur, y)) else {
            // A short buffer: call the whole row changed.
            left = 0;
            right = w;
            continue;
        };
        if a == b {
            continue;
        }
        let px = |i: usize| (&a[i * 4..i * 4 + 4], &b[i * 4..i * 4 + 4]);
        if let Some(l) = (0..left.min(w)).find(|&i| px(i).0 != px(i).1) {
            left = l;
        }
        if let Some(r) = (right..w).rev().find(|&i| px(i).0 != px(i).1) {
            right = right.max(r + 1);
        }
    }
    if right <= left {
        // Equal rows only (a short-buffer row set both ends).
        left = 0;
        right = w;
    }
    Some(Rect::new(
        left as f32,
        top as f32,
        (right - left) as f32,
        (bottom + 1 - top) as f32,
    ))
}

/// A window handle as the picker lists it: `0x` and the HWND in hex.
pub fn handle_string(hwnd: isize) -> String {
    format!("{:#x}", hwnd as usize)
}

/// [`handle_string`]'s inverse; also takes plain decimal.
pub fn parse_handle(s: &str) -> Option<isize> {
    let s = s.trim();
    let v = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => usize::from_str_radix(hex, 16).ok()?,
        None => s.parse::<usize>().ok()?,
    };
    (v != 0).then_some(v as isize)
}

/// A desktop duplication image's orientation, from
/// `DXGI_OUTDUPL_DESC::Rotation` (`DXGI_MODE_ROTATION`: 1 identity, 2 90°,
/// 3 180°, 4 270°), as the [`Transform`] that turns it upright. The image
/// comes in the monitor's scan-out orientation; ROTATE90 means the desktop is
/// shown turned 90° clockwise, so the image is turned back 90°
/// counter-clockwise, which is `wl_output` transform 90 (counter-clockwise
/// in that protocol).
pub fn dxgi_rotation(rotation: i32) -> Transform {
    match rotation {
        2 => Transform::Rot90,
        3 => Transform::Rot180,
        4 => Transform::Rot270,
        _ => Transform::Normal,
    }
}

/// A WinRT `TimeSpan` from `Direct3D11CaptureFrame::SystemRelativeTime`
/// (100 ns units of the QueryPerformanceCounter clock) as a duration on
/// [`crate::clock::monotonic_now`]'s clock.
pub fn system_relative_time(ticks_100ns: i64) -> Option<std::time::Duration> {
    (ticks_100ns > 0).then(|| std::time::Duration::from_nanos(ticks_100ns.unsigned_abs() * 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test PC's layout: a 4K monitor at 175 % (primary, at 0,0) and a
    /// 1440p monitor at 100 % to its right.
    fn two() -> Vec<MonitorPx> {
        vec![
            MonitorPx {
                device: r"\\.\DISPLAY2".into(),
                rect: PxRect::new(0, 0, 3840, 2160),
                work: PxRect::new(0, 0, 3840, 2076),
                scale: 1.75,
                primary: true,
            },
            MonitorPx {
                device: r"\\.\DISPLAY1".into(),
                rect: PxRect::new(3840, 0, 2560, 1440),
                work: PxRect::new(3840, 0, 2560, 1392),
                scale: 1.0,
                primary: false,
            },
        ]
    }

    #[test]
    fn layout_divides_origins_by_the_smallest_scale_and_sizes_by_their_own() {
        let l = logical_layout(&two());
        assert_eq!(l[0], Rect::new(0.0, 0.0, 3840.0 / 1.75, 2160.0 / 1.75));
        assert_eq!(l[1], Rect::new(3840.0, 0.0, 2560.0, 1440.0));
        // No overlap: the 4K's logical right edge is left of the 1440p.
        assert!(l[0].right() <= l[1].x);
    }

    #[test]
    fn layout_at_one_scale_is_the_physical_layout_scaled() {
        let mut m = two();
        m[0].scale = 1.5;
        m[1].scale = 1.5;
        let l = logical_layout(&m);
        assert_eq!(l[1], Rect::new(2560.0, 0.0, 2560.0 / 1.5, 960.0));
        // A monitor left of the primary has a negative origin.
        m[1].rect.x = -2560;
        assert_eq!(logical_layout(&m)[1].x, -2560.0 / 1.5);
        assert!(logical_layout(&[]).is_empty());
    }

    #[test]
    fn a_window_converts_with_its_own_monitors_scale() {
        let m = two();
        let l = logical_layout(&m);
        // 1750×1050 physical at 175,350 on the 4K: 1000×600 logical at 100,200.
        let r = to_logical(PxRect::new(175, 350, 1750, 1050), &m[0], l[0]);
        assert_eq!(r, Rect::new(100.0, 200.0, 1000.0, 600.0));
        // On the 1440p at 100 %: one to one, offset by its logical origin.
        let r = to_logical(PxRect::new(3940, 50, 800, 600), &m[1], l[1]);
        assert_eq!(r, Rect::new(3940.0, 50.0, 800.0, 600.0));
    }

    #[test]
    fn logical_points_go_back_to_physical_pixels() {
        let m = two();
        assert_eq!(point_to_physical(&m, 100.0, 200.0), Some((175, 350)));
        assert_eq!(point_to_physical(&m, 3941.0, 51.0), Some((3941, 51)));
        // In the gap between the monitors' logical rectangles: nowhere.
        assert_eq!(point_to_physical(&m, 3000.0, 10.0), None);
    }

    #[test]
    fn fullscreen_is_the_client_area_equal_to_the_monitor() {
        let m = two();
        assert!(is_fullscreen(&m[1].rect, &m[1].rect));
        // A window at the monitor's size under a title bar is not.
        assert!(!is_fullscreen(
            &PxRect::new(3840, 31, 2560, 1440),
            &m[1].rect
        ));
    }

    #[test]
    fn the_client_area_is_cut_out_of_a_decorated_window_frame() {
        // Visible bounds 816×639 at 100,100; client 800×600 at 108,131.
        let bounds = PxRect::new(100, 100, 816, 639);
        let client = PxRect::new(108, 131, 800, 600);
        assert_eq!(
            client_in_frame(&bounds, &client, (816, 639)),
            Some(PixelRect {
                x: 8,
                y: 31,
                width: 800,
                height: 600
            })
        );
        // Borderless: the whole frame.
        assert_eq!(
            client_in_frame(&client, &client, (800, 600)),
            Some(PixelRect::whole(800, 600))
        );
        // A frame still at the old, smaller size after a resize: clamped.
        assert_eq!(
            client_in_frame(&bounds, &client, (500, 400)),
            Some(PixelRect {
                x: 8,
                y: 31,
                width: 492,
                height: 369
            })
        );
        assert_eq!(client_in_frame(&bounds, &client, (4, 4)), None);
    }

    #[test]
    fn a_region_is_offset_into_the_content_crop() {
        let content = PixelRect {
            x: 8,
            y: 31,
            width: 800,
            height: 600,
        };
        assert_eq!(
            region_in(content, &Rect::new(0.0, 400.0, 800.0, 300.0)),
            Some(PixelRect {
                x: 8,
                y: 431,
                width: 800,
                height: 200
            })
        );
        assert_eq!(region_in(content, &Rect::new(900.0, 0.0, 10.0, 10.0)), None);
    }

    fn img(h: u32, stride: u32) -> Vec<u8> {
        vec![7u8; (stride * h) as usize]
    }

    #[test]
    fn changed_rect_bounds_exactly_the_changed_pixels() {
        let (w, h, stride) = (64, 48, 64 * 4 + 16);
        let a = img(h, stride);
        assert_eq!(changed_rect(&a, &a, w, h, stride), None);
        let mut b = a.clone();
        // Pixels (10,5) and (20,9) change one channel each.
        b[(5 * stride + 10 * 4) as usize] = 0;
        b[(9 * stride + 20 * 4 + 2) as usize] = 0;
        assert_eq!(
            changed_rect(&a, &b, w, h, stride),
            Some(Rect::new(10.0, 5.0, 11.0, 5.0))
        );
        // Row padding past the width is not picture: ignored.
        let mut c = a.clone();
        c[(3 * stride + w * 4 + 1) as usize] = 0;
        assert_eq!(changed_rect(&a, &c, w, h, stride), None);
        // The last pixel of the last row.
        let mut d = a.clone();
        d[((h - 1) * stride + (w - 1) * 4) as usize] = 1;
        assert_eq!(
            changed_rect(&a, &d, w, h, stride),
            Some(Rect::new(63.0, 47.0, 1.0, 1.0))
        );
    }

    #[test]
    fn handles_round_trip() {
        assert_eq!(handle_string(0x1a2b3c), "0x1a2b3c");
        assert_eq!(parse_handle("0x1a2b3c"), Some(0x1a2b3c));
        assert_eq!(parse_handle("1715004"), Some(1_715_004));
        assert_eq!(parse_handle("0"), None);
        assert_eq!(parse_handle("game"), None);
    }

    #[test]
    fn dxgi_rotations_map_to_transforms() {
        assert_eq!(dxgi_rotation(1), Transform::Normal);
        assert_eq!(dxgi_rotation(0), Transform::Normal);
        assert_eq!(dxgi_rotation(2), Transform::Rot90);
        assert_eq!(dxgi_rotation(4), Transform::Rot270);
    }

    #[test]
    fn capture_times_are_100ns_ticks() {
        assert_eq!(
            system_relative_time(10_000_000),
            Some(std::time::Duration::from_secs(1))
        );
        assert_eq!(system_relative_time(0), None);
    }
}
