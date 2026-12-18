//! DXGI desktop duplication of one monitor: the fallback where
//! Windows.Graphics.Capture is missing (Windows 10 before 1903, a session
//! that refuses it). `IDXGIOutput1::DuplicateOutput` on the adapter that owns
//! the monitor, as spike S7's `iwr-s7-capture dxgi`.
//!
//! - `AcquireNextFrame` waits on the caller's thread; updates accumulate in
//!   the duplication while nobody asks, so pacing loses nothing.
//! - Frames that only moved the pointer (`LastPresentTime` 0) are skipped.
//! - Damage is exact, by comparing with the previous frame, as for WGC.
//! - Access is lost on a mode change, a fullscreen switch or the secure
//!   desktop (UAC, the lock screen): the duplication is made again, and
//!   [`CaptureError::Stopped`] comes only when that keeps failing.
//! - Rotated monitors are turned upright with [`Transform`] (not tried on a
//!   rotated monitor yet).
//! - Advanced-colour (HDR) monitors: the desktop is FP16 scRGB there, and the
//!   8-bit `DuplicateOutput` hands back its values clipped to 0..1, SDR
//!   content about three times too bright in linear light (docs/phase3/
//!   capture.md "Run 5"). So the output's colour space is read
//!   (`IDXGIOutput6::GetDesc1`); on an advanced-colour output the
//!   duplication is made with `IDXGIOutput5::DuplicateOutput1` in FP16 and
//!   each frame divided by the monitor's SDR white level and encoded as sRGB
//!   ([`ScrgbToSrgb`]), giving the same 8-bit frames as an SDR monitor.

use std::time::{Duration, Instant};

use iwr_core::Rect;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5, IDXGIOutput6,
    IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use crate::clock::{self, ClockSource};
use crate::pacing::Pacer;
use crate::windows::d3d::{Staging, device, err};
use crate::windows::maths::{
    PlaceWatch, ScrgbToSrgb, WhiteLevelWatch, dxgi_rotation, take_reading,
};
use crate::windows::wgc::monitor_geometry;
use crate::windows::win32::{self, DpiAware, Monitor};
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameData, FramePool,
    Pacing, PixelFormat, PixelRect, SourceKind, Transform, WindowInfo,
};

/// Counters for tests and the probe.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DxgiStats {
    pub adapter: String,
    pub acquired: u64,
    pub pointer_only: u64,
    pub unchanged: u64,
    pub frames_delivered: u64,
    pub idle_delivered: u64,
    pub access_lost: u64,
    pub rotation: i32,
    pub first_frame_ms: Option<f64>,
    /// The longest read of a frame to the CPU, FP16 conversion included.
    pub readback_ms_max: f64,
    /// [`clock::monotonic_now`] when the duplication started, in ms: frame
    /// timestamps are on this clock (QueryPerformanceCounter).
    pub start_timestamp_ms: f64,
    /// Frames whose present time was not on that clock and became the
    /// arrival time instead.
    pub clock_arrival: u64,
    /// The output's colour space from `IDXGIOutput6::GetDesc1`
    /// (`DXGI_COLOR_SPACE_TYPE`; `None` where that interface is missing).
    pub color_space: Option<i32>,
    pub color_space_name: String,
    pub bits_per_color: u32,
    /// The monitor's peak luminance in nits, as Windows reports it.
    pub max_luminance: f32,
    /// An advanced-colour (HDR) output: the colour space is not sRGB.
    pub advanced_color: bool,
    /// The SDR white level as a multiplier of 80 nits, read when the
    /// duplication hands back FP16.
    pub sdr_white: Option<f32>,
    /// What duplication hands back (`DXGI_FORMAT`) and the call that made it.
    pub format: i32,
    pub format_name: String,
    pub duplicate_call: String,
    /// SDR white level changes seen during the capture (read each second).
    pub sdr_white_changes: u64,
    /// Changes of the monitor's place or scale seen during the capture
    /// (read each second).
    pub monitor_changes: u64,
}

fn color_space_name(cs: i32) -> &'static str {
    match cs {
        0 => "RGB_FULL_G22_NONE_P709 (sRGB)",
        1 => "RGB_FULL_G10_NONE_P709 (scRGB)",
        12 => "RGB_FULL_G2084_NONE_P2020 (HDR10)",
        _ => "other",
    }
}

fn format_name(f: DXGI_FORMAT) -> &'static str {
    match f {
        DXGI_FORMAT_B8G8R8A8_UNORM => "B8G8R8A8_UNORM",
        DXGI_FORMAT_R16G16B16A16_FLOAT => "R16G16B16A16_FLOAT",
        _ => "other",
    }
}

struct Active {
    monitor: Monitor,
    /// Kept alive with the device made on it.
    _adapter: IDXGIAdapter1,
    output: IDXGIOutput1,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: Option<IDXGIOutputDuplication>,
    rotation: Transform,
    /// FP16 desktops: scRGB to 8-bit sRGB at the monitor's SDR white level,
    /// and the watch that keeps that level current.
    convert: Option<ScrgbToSrgb>,
    white_watch: Option<WhiteLevelWatch>,
    /// When the monitor's place and scale are read again (each second: a
    /// DPI or layout change need not end the duplication).
    place: PlaceWatch,
    staging: Staging,
    pacer: Pacer,
    sequence: u64,
    last: Option<Frame>,
    frames: FramePool,
    lost_in_a_row: u32,
    started: Instant,
}

/// DXGI desktop duplication of a monitor (see the module docs).
pub struct DxgiCapture {
    pacing: Pacing,
    active: Option<Active>,
    stats: DxgiStats,
}

impl Default for DxgiCapture {
    fn default() -> Self {
        Self::new()
    }
}

fn wide(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// The adapter and output that show `device` (`\\.\DISPLAY1`).
fn find_output(device: &str) -> Result<(IDXGIAdapter1, IDXGIOutput1, String), CaptureError> {
    // SAFETY: plain factory creation.
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|e| err("CreateDXGIFactory1", e))?;
    let mut a = 0;
    // SAFETY: enumeration ends with DXGI_ERROR_NOT_FOUND.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(a) } {
        let mut o = 0;
        // SAFETY: as above.
        while let Ok(output) = unsafe { adapter.EnumOutputs(o) } {
            // SAFETY: a live output.
            if let Ok(desc) = unsafe { output.GetDesc() }
                && wide(&desc.DeviceName).eq_ignore_ascii_case(device)
            {
                // SAFETY: a live adapter.
                let name = unsafe { adapter.GetDesc1() }
                    .map(|d| wide(&d.Description))
                    .unwrap_or_default();
                let out1: IDXGIOutput1 = output.cast().map_err(|e| err("IDXGIOutput1", e))?;
                return Ok((adapter, out1, name));
            }
            o += 1;
        }
        a += 1;
    }
    Err(CaptureError::TargetNotFound(format!(
        "no DXGI output shows {device}"
    )))
}

/// The SDR white level of the monitor `device` (`\\.\DISPLAY1`) as a
/// multiplier of 80 nits: where an advanced-colour desktop puts SDR white in
/// scRGB. `None` when Windows doesn't say.
fn sdr_white(device: &str) -> Option<f32> {
    let (mut np, mut nm) = (0u32, 0u32);
    // SAFETY: valid out-pointers.
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) }.0 != 0 {
        return None;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
    // SAFETY: the arrays hold the counts passed with them.
    let got = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
    };
    if got.0 != 0 {
        return None;
    }
    for p in paths.iter().take(np as usize) {
        let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: the header's size and type match the struct it heads.
        if unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } != 0
            || !wide(&name.viewGdiDeviceName).eq_ignore_ascii_case(device)
        {
            continue;
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            },
            SDRWhiteLevel: 0,
        };
        // SAFETY: as above.
        if unsafe { DisplayConfigGetDeviceInfo(&mut white.header) } != 0 || white.SDRWhiteLevel == 0
        {
            return None;
        }
        return Some(white.SDRWhiteLevel as f32 / 1000.0);
    }
    None
}

impl DxgiCapture {
    pub fn new() -> Self {
        Self::with_pacing(Pacing::default())
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            active: None,
            stats: DxgiStats::default(),
        }
    }

    pub fn stats(&self) -> &DxgiStats {
        &self.stats
    }
}

impl Active {
    fn duplicate(&mut self, stats: &mut DxgiStats) -> Result<(), CaptureError> {
        self.dup = None;
        // DuplicateOutput wants a Per-Monitor aware caller, or it refuses or
        // scales the image.
        let _dpi = DpiAware::new();
        // SAFETY: a live output; GetDesc1 only fills a struct.
        let desc1 = self
            .output
            .cast::<IDXGIOutput6>()
            .ok()
            .and_then(|o| unsafe { o.GetDesc1() }.ok());
        if let Some(d) = &desc1 {
            stats.color_space = Some(d.ColorSpace.0);
            stats.color_space_name = color_space_name(d.ColorSpace.0).into();
            stats.bits_per_color = d.BitsPerColor;
            stats.max_luminance = d.MaxLuminance;
        }
        let advanced = desc1
            .as_ref()
            .is_some_and(|d| d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        stats.advanced_color = advanced;
        // An advanced-colour desktop only in FP16 (8 bits would clip it); an
        // SDR one in its own BGRA8, FP16 accepted should the desktop be that.
        let formats: &[DXGI_FORMAT] = if advanced {
            &[DXGI_FORMAT_R16G16B16A16_FLOAT]
        } else {
            &[DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT]
        };
        let dup1 = self
            .output
            .cast::<IDXGIOutput5>()
            // SAFETY: a device on the adapter that owns this output.
            .and_then(|o| unsafe { o.DuplicateOutput1(&self.dev, 0, formats) });
        let dup = match dup1 {
            Ok(d) => {
                stats.duplicate_call = "DuplicateOutput1".into();
                d
            }
            Err(e) if advanced => {
                return Err(err(
                    "DuplicateOutput1 in FP16 (an HDR monitor, whose colours 8-bit duplication would clip)",
                    e,
                ));
            }
            Err(_) => {
                stats.duplicate_call = "DuplicateOutput".into();
                // SAFETY: as above.
                unsafe { self.output.DuplicateOutput(&self.dev) }
                    .map_err(|e| err("DuplicateOutput", e))?
            }
        };
        // SAFETY: a live duplication.
        let desc = unsafe { dup.GetDesc() };
        let format = desc.ModeDesc.Format;
        stats.format = format.0;
        stats.format_name = format_name(format).into();
        self.convert = None;
        self.white_watch = None;
        stats.sdr_white = None;
        if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            // An SDR desktop in FP16 has its white at 1.0.
            let white = match sdr_white(&self.monitor.px.device) {
                Some(w) => w,
                None if !advanced => 1.0,
                None => {
                    return Err(CaptureError::Unsupported(
                        "an HDR monitor whose SDR white level Windows does not report".into(),
                    ));
                }
            };
            stats.sdr_white = Some(white);
            self.convert = Some(ScrgbToSrgb::new(white));
            self.white_watch = Some(WhiteLevelWatch::new(white, Instant::now()));
        } else if format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(CaptureError::Unsupported(format!(
                "desktop duplication in DXGI format {}",
                format.0
            )));
        }
        stats.rotation = desc.Rotation.0;
        self.rotation = dxgi_rotation(desc.Rotation.0);
        self.dup = Some(dup);
        Ok(())
    }

    /// Each second: read the SDR white level again (FP16 desktops) and the
    /// monitor's place and scale, so a moved slider or a DPI change takes
    /// effect without the duplication being made again. True when the
    /// monitor's place or scale changed.
    fn refresh(&mut self, now: Instant, stats: &mut DxgiStats) -> bool {
        if let Some(watch) = &mut self.white_watch
            && watch.due(now)
            && let Some(conv) = watch.update(now, sdr_white(&self.monitor.px.device))
        {
            self.convert = Some(conv);
            stats.sdr_white = Some(watch.white());
            stats.sdr_white_changes += 1;
        }
        if self.place.due(now, None) {
            let read = win32::find_monitor(&self.monitor.px.device);
            if take_reading(&mut self.monitor, read) {
                stats.monitor_changes += 1;
                return true;
            }
        }
        false
    }

    fn deliver(&mut self, mut f: Frame, now: Instant, stats: &mut DxgiStats) -> Frame {
        f.sequence = self.sequence;
        self.sequence += 1;
        self.pacer.on_deliver(now);
        stats.frames_delivered += 1;
        if f.damage.is_empty() {
            stats.idle_delivered += 1;
        }
        if stats.first_frame_ms.is_none() {
            stats.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
        }
        self.frames.keep_last(&mut self.last, &f);
        f
    }

    /// The last picture again with no damage, placed where the monitor is now:
    /// after a scale or layout change a desktop that doesn't redraw still
    /// gets frames with the right geometry.
    fn idle_frame(&mut self, now: Instant, stats: &mut DxgiStats) -> Option<Frame> {
        let mut f = self.last.clone()?;
        f.damage.clear();
        f.geometry = Some(monitor_geometry(&self.monitor, f.width, f.height));
        Some(self.deliver(f, now, stats))
    }

    /// Read the acquired desktop image, upright, into a pooled buffer.
    fn read(&mut self, res: &IDXGIResource) -> Result<(Vec<u8>, u32, u32), CaptureError> {
        let tex: ID3D11Texture2D = res.cast().map_err(|e| err("ID3D11Texture2D", e))?;
        let mut d = Default::default();
        // SAFETY: a live texture.
        unsafe { tex.GetDesc(&mut d) };
        let (w, h) = (d.Width, d.Height);
        let mut buf = self.frames.take(w as usize * h as usize * 4);
        let whole = PixelRect::whole(w, h);
        if d.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            let Some(conv) = &self.convert else {
                return Err(CaptureError::Backend(
                    "an FP16 frame from a BGRA8 duplication".into(),
                ));
            };
            let row = w as usize * 4;
            self.staging
                .read_rows(&self.dev, &self.ctx, &tex, whole, 8, |y, r| {
                    conv.row(r, &mut buf[y * row..(y + 1) * row]);
                })?;
        } else {
            self.staging
                .read(&self.dev, &self.ctx, &tex, whole, &mut buf)?;
        }
        if self.rotation == Transform::Normal {
            return Ok((buf, w, h));
        }
        let (up, uw, uh) = self.rotation.apply(&buf, w, h, w * 4);
        self.frames.give_vec(buf);
        Ok((up, uw, uh))
    }
}

impl CaptureSource for DxgiCapture {
    fn id(&self) -> &'static str {
        "dxgi"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: false,
            needs_user_consent_dialog: false,
            reports_damage: true,
            // WDA_EXCLUDEFROMCAPTURE hides the overlay from duplication too (S7).
            excludes_overlay: true,
            lists_windows: true,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(win32::list_windows())
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        if max_fps > 0 {
            self.pacing.max_fps = max_fps;
        }
        self.stats = DxgiStats::default();
        let CaptureTarget::Output { name } = &target else {
            return Err(CaptureError::Unsupported(
                "desktop duplication captures monitors only".into(),
            ));
        };
        let monitor = win32::find_monitor(name)
            .ok_or_else(|| CaptureError::TargetNotFound(format!("monitor {name:?}")))?;
        let (adapter, output, adapter_name) = find_output(&monitor.px.device)?;
        let base: IDXGIAdapter = adapter.cast().map_err(|e| err("IDXGIAdapter", e))?;
        let (dev, ctx) = device(Some(&base))?;
        self.stats.adapter = adapter_name;
        let mut a = Active {
            monitor,
            _adapter: adapter,
            output,
            dev,
            ctx,
            dup: None,
            rotation: Transform::Normal,
            convert: None,
            white_watch: None,
            place: PlaceWatch::new(Instant::now()),
            staging: Staging::default(),
            pacer: Pacer::new(self.pacing),
            sequence: 0,
            last: None,
            frames: FramePool::default(),
            lost_in_a_row: 0,
            started: Instant::now(),
        };
        a.duplicate(&mut self.stats)?;
        self.stats.start_timestamp_ms = clock::monotonic_now().as_secs_f64() * 1000.0;
        self.active = Some(a);
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        let deadline = Instant::now() + timeout;
        let stats = &mut self.stats;
        let a = self
            .active
            .as_mut()
            .ok_or_else(|| CaptureError::Backend("next_frame before start".into()))?;
        loop {
            let now = Instant::now();
            // A monitor that moved or was rescaled gets the last picture again
            // at once, with the new geometry, as WGC does.
            let moved = a.refresh(now, stats);
            if (moved || a.pacer.idle_due(now))
                && let Some(f) = a.idle_frame(now, stats)
            {
                return Ok(Some(f));
            }
            if now >= deadline {
                return Ok(None);
            }
            let next_req = a.pacer.next_request_at(now);
            if next_req > now {
                std::thread::sleep(next_req.min(deadline) - now);
                continue;
            }
            if a.dup.is_none() {
                match a.duplicate(stats) {
                    Ok(()) => {}
                    Err(e) if a.lost_in_a_row > 20 => {
                        return Err(CaptureError::Stopped(format!(
                            "desktop duplication keeps failing: {e}"
                        )));
                    }
                    Err(_) => {
                        a.lost_in_a_row += 1;
                        std::thread::sleep(Duration::from_millis(100).min(deadline - now));
                        continue;
                    }
                }
            }
            let Some(dup) = a.dup.clone() else {
                continue;
            };
            let mut wait = deadline.saturating_duration_since(now);
            if let Some(t) = a.pacer.idle_due_at() {
                wait = wait.min(t.saturating_duration_since(now));
            }
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            // SAFETY: valid out-pointers on a live duplication.
            let got = unsafe {
                dup.AcquireNextFrame(wait.as_millis().min(1000) as u32, &mut info, &mut res)
            };
            match got {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    stats.access_lost += 1;
                    a.lost_in_a_row += 1;
                    a.dup = None;
                    // A mode change: read the monitor's place and scale again
                    // on the next pass, not a second later.
                    a.place.force(now);
                    continue;
                }
                Err(e) => return Err(err("AcquireNextFrame", e)),
            }
            a.lost_in_a_row = 0;
            stats.acquired += 1;
            a.pacer.on_request(now);
            let read = match (&res, info.LastPresentTime) {
                (_, 0) => {
                    stats.pointer_only += 1;
                    None
                }
                (Some(r), _) => {
                    let from = Instant::now();
                    let read = a.read(r);
                    stats.readback_ms_max = stats
                        .readback_ms_max
                        .max(from.elapsed().as_secs_f64() * 1000.0);
                    Some(read)
                }
                (None, _) => None,
            };
            // SAFETY: a frame was acquired above.
            let _ = unsafe { dup.ReleaseFrame() };
            let Some(read) = read else {
                continue;
            };
            let (buf, w, h) = read?;
            let damage: Vec<Rect> = match &a.last {
                Some(l) if l.width == w && l.height == h => {
                    crate::windows::maths::changed_rect(&l.data, &buf, w, h, w * 4)
                        .into_iter()
                        .collect()
                }
                _ => vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
            };
            if damage.is_empty() && !a.pacer.should_deliver(now, false) {
                stats.unchanged += 1;
                a.frames.give_vec(buf);
                continue;
            }
            let (timestamp, clock_source) = clock::normalise(
                clock::qpc_ticks(info.LastPresentTime),
                clock::monotonic_now(),
                clock::realtime_now(),
            );
            if clock_source == ClockSource::Arrival {
                stats.clock_arrival += 1;
            }
            let g = monitor_geometry(&a.monitor, w, h);
            let f = Frame {
                width: w,
                height: h,
                stride: w * 4,
                format: PixelFormat::Bgrx8,
                data: FrameData::from(buf),
                damage,
                damage_exact: true,
                timestamp,
                sequence: 0,
                source: SourceKind::Output,
                geometry: Some(g),
            };
            return Ok(Some(a.deliver(f, now, stats)));
        }
    }

    fn stop(&mut self) {
        self.active = None;
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(|_| SourceKind::Output)
    }

    /// True: the overlay sets `WDA_EXCLUDEFROMCAPTURE`, which DXGI desktop
    /// duplication honours (spike S7, "PresentMon and capture exclusion").
    fn excludes_overlays(&self) -> bool {
        self.active.is_some()
    }
}
