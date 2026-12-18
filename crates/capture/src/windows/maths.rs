//! The platform-free half of the Windows backends: monitor layout, physical
//! to logical conversion, where a window's content lies in a
//! Windows.Graphics.Capture frame, the changed rectangle between two frames,
//! window handles as strings, DXGI rotations, and FP16 scRGB to 8-bit sRGB
//! for advanced-colour (HDR) desktops. Compiled on every platform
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

use crate::{FrameGeometry, PixelRect, Transform};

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

/// A half-precision float (IEEE 754 binary16, as in
/// `DXGI_FORMAT_R16G16B16A16_FLOAT`) from its bits.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let man = f32::from(h & 0x3ff);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 if man == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

/// sRGB's transfer function (IEC 61966-2-1): linear light 0..1 to 0..255,
/// clamped (NaN reads as 0).
pub fn srgb_encode(linear: f32) -> u8 {
    let l = if linear.is_nan() {
        0.0
    } else {
        linear.clamp(0.0, 1.0)
    };
    let v = if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round().clamp(0.0, 255.0) as u8
}

/// sRGB 0..255 to linear light 0..1 (the tests' encoder side).
#[cfg(test)]
pub fn srgb_decode(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// An advanced-colour (HDR) desktop's FP16 scRGB pixels as the 8-bit sRGB
/// the rest of the pipeline reads.
///
/// On such a desktop DWM composes in scRGB: linear light, BT.709 primaries,
/// 1.0 = 80 nits, and SDR content's white at the monitor's SDR white level
/// (`DISPLAYCONFIG_SDR_WHITE_LEVEL::SDRWhiteLevel / 1000`, the multiplier of
/// 80 nits). Dividing by that level gives back the SDR content's linear
/// values, so a game's (40,120,200) is (40,120,200) again. Light above SDR
/// white (an HDR game's highlights) and colours outside BT.709 clip. One
/// table entry per half-float bit pattern, so a pixel costs three lookups.
pub struct ScrgbToSrgb {
    lut: Vec<u8>,
}

impl ScrgbToSrgb {
    /// `white`: the SDR white level as a multiplier of 80 nits (1.0 when
    /// unknown or not positive).
    pub fn new(white: f32) -> Self {
        let white = if white.is_finite() && white > 0.0 {
            white
        } else {
            1.0
        };
        let lut = (0..=u16::MAX)
            .map(|h| srgb_encode(f16_to_f32(h) / white))
            .collect();
        Self { lut }
    }

    /// One row: `src` RGBA FP16 (8 bytes a pixel, little-endian), `dst`
    /// BGRX8 (4 bytes a pixel, X = 255). Stops at the shorter of the two.
    pub fn row(&self, src: &[u8], dst: &mut [u8]) {
        let at = |s: &[u8], i: usize| self.lut[usize::from(u16::from_le_bytes([s[i], s[i + 1]]))];
        for (s, d) in src
            .as_chunks::<8>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            d[0] = at(s, 4);
            d[1] = at(s, 2);
            d[2] = at(s, 0);
            d[3] = 255;
        }
    }
}

/// The part of a Windows.Graphics.Capture frame that holds the item's
/// picture: its `ContentSize`, when the frame's texture holds all of it.
/// `None` when the texture is smaller: after a `Recreate` the pool can still
/// hand out a frame in a buffer of an older size (a minimised window's
/// 256x45 after the restore), whose picture would be cut and whose geometry
/// would not match. Such a frame is dropped; the next one comes in a buffer
/// of the new size.
pub fn usable_picture(content: (u32, u32), texture: (u32, u32)) -> Option<(u32, u32)> {
    let fits = content.0 > 0 && content.1 > 0 && texture.0 >= content.0 && texture.1 >= content.1;
    fits.then_some(content)
}

/// The part of `want` (a crop in frame pixels) that a frame texture of
/// `texture` pixels holds. A window frame can come in a buffer smaller than
/// its content: one remade for the new size after a resize or a DPI change,
/// while an older, smaller buffer was already filled with the new picture.
/// `None` when nothing of `want` is in it.
pub fn held_part(want: PixelRect, texture: (u32, u32)) -> Option<PixelRect> {
    let x1 = (want.x + want.width).min(texture.0);
    let y1 = (want.y + want.height).min(texture.1);
    (x1 > want.x && y1 > want.y).then(|| PixelRect {
        width: x1 - want.x,
        height: y1 - want.y,
        ..want
    })
}

/// The geometry of `held`, part of the crop `crop` whose geometry is `g`:
/// the logical rectangle of just those pixels, at the same scale. So a cut
/// frame maps its pixels to where they are, instead of being stretched over
/// the whole window.
pub fn part_geometry(g: &FrameGeometry, crop: PixelRect, held: PixelRect) -> FrameGeometry {
    if held == crop {
        return g.clone();
    }
    let r = Rect::new(
        held.x.saturating_sub(crop.x) as f32,
        held.y.saturating_sub(crop.y) as f32,
        held.width as f32,
        held.height as f32,
    );
    FrameGeometry {
        logical: g.frame_to_logical(&r),
        ..g.clone()
    }
}

/// The geometry an idle frame gets when the window moved or was resized
/// after the last frame: `now` is the window's geometry for a frame of its
/// new size, `last` the size of the frame being repeated and `last_scale`
/// that frame's scale.
///
/// - Same scale: the last frame's pixels are the top-left part of the
///   window's content at this scale (a cut frame, or the window grew), so
///   the geometry covers that part only.
/// - Another scale (the window moved to a monitor of another DPI and no
///   frame at the new size came yet): the old picture is stretched over the
///   new logical rectangle, the best that can be said of it.
pub fn idle_geometry(
    now: FrameGeometry,
    last: (u32, u32),
    last_scale: Option<(f32, f32)>,
) -> FrameGeometry {
    let same_scale = last_scale
        .is_some_and(|(sx, sy)| (sx - now.scale_x).abs() < 1e-3 && (sy - now.scale_y).abs() < 1e-3);
    let fits = last.0 as f32 <= now.logical.width * now.scale_x + 0.5
        && last.1 as f32 <= now.logical.height * now.scale_y + 0.5;
    if same_scale && fits {
        let logical = Rect::new(
            now.logical.x,
            now.logical.y,
            last.0 as f32 / now.scale_x,
            last.1 as f32 / now.scale_y,
        );
        return FrameGeometry { logical, ..now };
    }
    FrameGeometry {
        scale_x: last.0 as f32 / now.logical.width.max(1.0),
        scale_y: last.1 as f32 / now.logical.height.max(1.0),
        ..now
    }
}

/// When to read a captured monitor's place and scale again: a change of
/// scale or of the layout moves its logical rectangle without ending the
/// capture (a 3840x2160 monitor from 175 % to 150 % still sends 3840x2160
/// frames, but 2560 logical units wide instead of 2194).
pub struct PlaceWatch {
    next_check: std::time::Instant,
    size: Option<(u32, u32)>,
}

impl PlaceWatch {
    /// Once a second: display settings change by hand, and a reading is a
    /// monitor enumeration, too much for every frame.
    pub const INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

    pub fn new(now: std::time::Instant) -> Self {
        Self {
            next_check: now + Self::INTERVAL,
            size: None,
        }
    }

    /// Whether to read again at `now`: a second since the last reading, a
    /// frame of another size than the last one seen (`frame_size`, when a
    /// frame came), or after [`Self::force`]. Starts the next interval when
    /// it says yes.
    pub fn due(&mut self, now: std::time::Instant, frame_size: Option<(u32, u32)>) -> bool {
        let resized = matches!((frame_size, self.size), (Some(new), Some(old)) if new != old);
        if frame_size.is_some() {
            self.size = frame_size;
        }
        if resized || now >= self.next_check {
            self.next_check = now + Self::INTERVAL;
            return true;
        }
        false
    }

    /// Read again on the next [`Self::due`] (after a mode change).
    pub fn force(&mut self, now: std::time::Instant) {
        self.next_check = now;
    }

    /// When the next reading is due without a frame.
    pub fn next_check(&self) -> std::time::Instant {
        self.next_check
    }
}

/// Takes a fresh reading: `current` becomes it and the result is true when
/// it differs. `None` (the monitor was not found this time) keeps `current`.
pub fn take_reading<T: PartialEq>(current: &mut T, read: Option<T>) -> bool {
    match read {
        Some(r) if r != *current => {
            *current = r;
            true
        }
        _ => false,
    }
}

/// Keeps an HDR monitor's SDR white level current during a capture: the
/// level is read again every [`Self::INTERVAL`], and the converter rebuilt
/// only when it changed. Windows' SDR brightness slider changes it without
/// a mode change, so DXGI duplication goes on without `ACCESS_LOST`.
pub struct WhiteLevelWatch {
    white: f32,
    next_check: std::time::Instant,
}

impl WhiteLevelWatch {
    /// Once a second: the slider is moved by hand, reading the level costs a
    /// display-configuration query, and rebuilding the table under 3 ms.
    pub const INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

    pub fn new(white: f32, now: std::time::Instant) -> Self {
        Self {
            white,
            next_check: now + Self::INTERVAL,
        }
    }

    pub fn white(&self) -> f32 {
        self.white
    }

    /// Whether the level should be read again at `now`.
    pub fn due(&self, now: std::time::Instant) -> bool {
        now >= self.next_check
    }

    /// Takes a fresh reading (`None`: Windows did not say, so the last level
    /// stays) and returns a new converter when the level changed.
    pub fn update(&mut self, now: std::time::Instant, read: Option<f32>) -> Option<ScrgbToSrgb> {
        self.next_check = now + Self::INTERVAL;
        let w = read.filter(|w| w.is_finite() && *w > 0.0)?;
        if (w - self.white).abs() < 1e-3 {
            return None;
        }
        self.white = w;
        Some(ScrgbToSrgb::new(w))
    }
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

    /// binary16 bits of `v` (round to nearest; normal range only), the
    /// encoder side of what DWM writes.
    fn f32_to_f16(v: f32) -> u16 {
        if v == 0.0 {
            return 0;
        }
        let sign = if v < 0.0 { 0x8000 } else { 0 };
        let a = v.abs();
        let e = a.log2().floor() as i32;
        let man = ((a / 2f32.powi(e) - 1.0) * 1024.0).round() as u16;
        let (e, man) = if man == 1024 { (e + 1, 0) } else { (e, man) };
        sign | (((e + 15) as u16) << 10) | man
    }

    #[test]
    fn f16_decodes_normals_subnormals_and_specials() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        assert_eq!(f16_to_f32(0x7c00), f32::INFINITY);
        assert!(f16_to_f32(0x7e00).is_nan());
        for v in [0.0212f32, 0.188, 0.578, 3.0, 0.001] {
            assert!((f16_to_f32(f32_to_f16(v)) - v).abs() < v * 1e-3);
        }
    }

    /// How long a 4K FP16 frame's conversion takes (a measurement, not a
    /// check): `cargo test --release -p iwr-capture --lib scrgb_4k --
    /// --ignored --nocapture` (docs/phase3/capture.md "HDR monitors").
    #[test]
    #[ignore]
    fn scrgb_4k_conversion_time() {
        let (w, h) = (3840usize, 2160usize);
        let src: Vec<u8> = (0..w * h * 4)
            .flat_map(|i| f32_to_f16((i % 997) as f32 / 300.0).to_le_bytes())
            .collect();
        let mut dst = vec![0u8; w * h * 4];
        let t = std::time::Instant::now();
        let conv = ScrgbToSrgb::new(3.0);
        let table_ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut best = f64::MAX;
        for _ in 0..10 {
            let t = std::time::Instant::now();
            for y in 0..h {
                conv.row(
                    &src[y * w * 8..(y + 1) * w * 8],
                    &mut dst[y * w * 4..(y + 1) * w * 4],
                );
            }
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("table {table_ms:.1} ms; 3840x2160 frame, best of 10: {best:.1} ms");
        assert!(dst.iter().any(|&b| b != 0));
    }

    fn px(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_cut_window_frame_gets_the_geometry_of_the_part_it_holds() {
        // Run 10: the restored window's client crop against the minimised
        // window's 256x45 buffer: the client starts below it, nothing held.
        assert_eq!(held_part(px(2, 52, 776, 436), (256, 45)), None);
        // A whole crop is held whole.
        assert_eq!(
            held_part(px(2, 52, 776, 436), (780, 490)),
            Some(px(2, 52, 776, 436))
        );
        // Moved to a 1.0 monitor, the client grew to 784x461 but the frame
        // came in the 778x488 buffer of the 1.75 one: 776x436 of it is held.
        let crop = px(0, 0, 784, 461);
        let held = held_part(crop, (776, 436)).unwrap();
        assert_eq!(held, px(0, 0, 776, 436));
        let g = FrameGeometry::covering(
            Rect::new(3968.0, 151.0, 784.0, 461.0),
            Rect::new(3968.0, 151.0, 784.0, 461.0),
            784,
            461,
            "t",
        );
        let part = part_geometry(&g, crop, held);
        assert_eq!(part.logical, Rect::new(3968.0, 151.0, 776.0, 436.0));
        assert_eq!((part.scale_x, part.scale_y), (1.0, 1.0));
        assert_eq!(part.content, g.content);
        // At 1.75, a cut on the right and the bottom of a 2,52 crop.
        let crop = px(2, 52, 175, 70);
        let g = FrameGeometry::covering(
            Rect::new(10.0, 20.0, 100.0, 40.0),
            Rect::new(10.0, 20.0, 100.0, 40.0),
            175,
            70,
            "t",
        );
        let held = held_part(crop, (2 + 105, 52 + 35)).unwrap();
        let part = part_geometry(&g, crop, held);
        assert!((part.logical.width - 60.0).abs() < 1e-3);
        assert!((part.logical.height - 20.0).abs() < 1e-3);
        assert_eq!((part.logical.x, part.logical.y), (10.0, 20.0));
        assert!((part.scale_x - 1.75).abs() < 1e-4);
        assert_eq!(part_geometry(&g, crop, crop), g);
    }

    #[test]
    fn an_idle_frame_keeps_its_scale_on_the_same_monitor_and_stretches_across_dpi() {
        let now = FrameGeometry::covering(
            Rect::new(3968.0, 151.0, 784.0, 461.0),
            Rect::new(3968.0, 151.0, 784.0, 461.0),
            784,
            461,
            "t",
        );
        // Run 14: a 776x436 frame at scale 1.0 repeated after the window took
        // 784x461 there: it is the window's top-left 776x436, still at 1.0.
        let g = idle_geometry(now.clone(), (776, 436), Some((1.0, 1.0)));
        assert_eq!((g.scale_x, g.scale_y), (1.0, 1.0));
        assert_eq!(g.logical, Rect::new(3968.0, 151.0, 776.0, 436.0));
        // A frame from the 1.75 monitor (no frame at the new size yet): the
        // old picture is stretched over the new place.
        let g = idle_geometry(now.clone(), (776, 436), Some((1.75, 1.75)));
        assert!((g.scale_x - 776.0 / 784.0).abs() < 1e-4);
        assert_eq!(g.logical, now.logical);
        // Same size: unchanged.
        assert_eq!(
            idle_geometry(now.clone(), (784, 461), Some((1.0, 1.0))),
            now
        );
    }

    #[test]
    fn a_monitors_place_is_read_again_each_second_and_on_a_new_frame_size() {
        let t0 = std::time::Instant::now();
        let mut w = PlaceWatch::new(t0);
        let ms = |n| t0 + std::time::Duration::from_millis(n);
        // The first frame's size is only remembered.
        assert!(!w.due(ms(10), Some((3840, 2160))));
        assert!(!w.due(ms(500), Some((3840, 2160))));
        assert!(!w.due(ms(999), None));
        assert!(w.due(ms(1000), None));
        assert!(!w.due(ms(1001), None));
        assert_eq!(w.next_check(), ms(2000));
        // A frame of another size: read at once.
        assert!(w.due(ms(1200), Some((2560, 1440))));
        assert!(!w.due(ms(1300), Some((2560, 1440))));
        // After ACCESS_LOST.
        w.force(ms(1400));
        assert!(w.due(ms(1400), None));
    }

    #[test]
    fn a_scale_change_without_a_mode_change_gives_the_new_geometry() {
        // A 3840x2160 monitor at 175 %, then at 150 %: same frames, new place.
        let at = |scale: f32| Rect::new(0.0, 0.0, 3840.0 / scale, 2160.0 / scale);
        let mut mon = (at(1.75), 1.75f32);
        let before = FrameGeometry::covering(mon.0, mon.0, 3840, 2160, "output");
        assert!((before.logical.width - 2194.2856).abs() < 1e-2);
        assert!(!take_reading(&mut mon, Some((at(1.75), 1.75))));
        assert!(!take_reading(&mut mon, None));
        assert!(take_reading(&mut mon, Some((at(1.5), 1.5))));
        let after = FrameGeometry::covering(mon.0, mon.0, 3840, 2160, "output");
        assert_eq!(after.logical.width, 2560.0);
        assert!((after.scale_x - 1.5).abs() < 1e-6 && (after.scale_y - 1.5).abs() < 1e-6);
        // A layout change on another monitor moves this one's origin.
        let moved = Rect::new(-2560.0, 0.0, 2560.0, 1440.0);
        assert!(take_reading(&mut mon, Some((moved, 1.5))));
        assert_eq!(mon.0.x, -2560.0);
    }

    #[test]
    fn a_frame_in_a_smaller_older_buffer_is_not_used() {
        // Run 10: the restored window's content in the minimised one's buffer.
        assert_eq!(usable_picture((778, 488), (256, 45)), None);
        assert_eq!(usable_picture((778, 488), (778, 45)), None);
        assert_eq!(usable_picture((778, 488), (256, 488)), None);
        // A grown window's first frame in the old buffer is dropped too.
        assert_eq!(usable_picture((800, 500), (778, 488)), None);
        // A shrunk window's picture sits in the top-left of a bigger buffer.
        assert_eq!(usable_picture((776, 436), (778, 488)), Some((776, 436)));
        assert_eq!(usable_picture((936, 536), (936, 536)), Some((936, 536)));
        assert_eq!(usable_picture((0, 0), (256, 45)), None);
    }

    #[test]
    fn the_white_level_is_read_again_each_second_and_a_change_rebuilds_the_table() {
        let t0 = std::time::Instant::now();
        let mut w = WhiteLevelWatch::new(3.0, t0);
        assert!(!w.due(t0));
        assert!(!w.due(t0 + std::time::Duration::from_millis(999)));
        let t1 = t0 + WhiteLevelWatch::INTERVAL;
        assert!(w.due(t1));
        // Unchanged, or not reported: no new table, the old level stays.
        assert!(w.update(t1, Some(3.0)).is_none());
        assert!(!w.due(t1));
        assert!(w.update(t1, None).is_none());
        assert!(w.update(t1, Some(0.0)).is_none());
        assert_eq!(w.white(), 3.0);
        // The slider moved from 240 to 400 nits: the game's colour, composed at
        // the new level, converts back to itself with the new table only.
        let src: Vec<u8> = [40u8, 120, 200]
            .iter()
            .map(|&c| srgb_decode(c) * 5.0)
            .chain([1.0])
            .flat_map(|v| f32_to_f16(v).to_le_bytes())
            .collect();
        let mut stale = [0u8; 4];
        ScrgbToSrgb::new(3.0).row(&src, &mut stale);
        assert_ne!([stale[2], stale[1], stale[0]], [40, 120, 200]);
        let t2 = t1 + WhiteLevelWatch::INTERVAL;
        let conv = w
            .update(t2, Some(5.0))
            .expect("a changed level rebuilds the table");
        assert_eq!(w.white(), 5.0);
        let mut dst = [0u8; 4];
        conv.row(&src, &mut dst);
        for (got, want) in [dst[2], dst[1], dst[0]].into_iter().zip([40u8, 120, 200]) {
            assert!(got.abs_diff(want) <= 1, "{dst:?}");
        }
    }

    #[test]
    fn srgb_round_trips_every_byte() {
        for v in 0..=255u8 {
            assert_eq!(srgb_encode(srgb_decode(v)), v);
        }
        assert_eq!(srgb_encode(-1.0), 0);
        assert_eq!(srgb_encode(7.0), 255);
        assert_eq!(srgb_encode(f32::NAN), 0);
    }

    /// The PC's HDR monitor gave (71,198,255) for the game's (40,120,200)
    /// through the legacy 8-bit duplication: the scRGB values at an SDR
    /// white of about 3 (240 nits), clipped. Through FP16 and this
    /// conversion the game's colour comes back within 1 for SDR white
    /// levels Windows' slider allows (80 to 480 nits).
    #[test]
    fn scrgb_at_the_sdr_white_level_gives_back_the_srgb_colour() {
        for white in [1.0f32, 2.5, 3.0, 6.0] {
            let conv = ScrgbToSrgb::new(white);
            let mut worst = 0i32;
            for rgb in [
                [40u8, 120, 200],
                [10, 20, 40],
                [255, 255, 255],
                [0, 0, 0],
                [234, 138, 20],
            ] {
                let mut src = Vec::new();
                for c in [rgb[0], rgb[1], rgb[2]] {
                    src.extend_from_slice(&f32_to_f16(srgb_decode(c) * white).to_le_bytes());
                }
                src.extend_from_slice(&f32_to_f16(1.0).to_le_bytes());
                let mut dst = [0u8; 4];
                conv.row(&src, &mut dst);
                assert_eq!(dst[3], 255);
                for (got, want) in [dst[2], dst[1], dst[0]].into_iter().zip(rgb) {
                    worst = worst.max((i32::from(got) - i32::from(want)).abs());
                }
            }
            assert!(worst <= 1, "white {white}: off by {worst}");
        }
        // Brighter than SDR white and negative (out of BT.709) values clip.
        let conv = ScrgbToSrgb::new(3.0);
        let mut src = Vec::new();
        for v in [10.0f32, -0.5, 0.0, 1.0] {
            src.extend_from_slice(&f32_to_f16(v).to_le_bytes());
        }
        let mut dst = [0u8; 4];
        conv.row(&src, &mut dst);
        assert_eq!(dst, [0, 0, 255, 255]);
        // An unknown (zero) white level converts as 80 nits.
        let mut src = Vec::new();
        for v in [1.0f32, 0.5, 0.0, 1.0] {
            src.extend_from_slice(&f32_to_f16(v).to_le_bytes());
        }
        let (mut a, mut b) = ([0u8; 4], [0u8; 4]);
        ScrgbToSrgb::new(0.0).row(&src, &mut a);
        ScrgbToSrgb::new(1.0).row(&src, &mut b);
        assert_eq!(a, b);
        assert_eq!(a, [0, 188, 255, 255]);
    }
}
