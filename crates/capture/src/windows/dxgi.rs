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

use std::time::{Duration, Instant};

use iwr_core::Rect;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource,
};
use windows::core::Interface;

use crate::clock;
use crate::pacing::Pacer;
use crate::windows::d3d::{Staging, device, err};
use crate::windows::maths::dxgi_rotation;
use crate::windows::win32::{self, DpiAware, Monitor};
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameData,
    FrameGeometry, FramePool, Pacing, PixelFormat, PixelRect, SourceKind, Transform, WindowInfo,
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
        // SAFETY: a device on the adapter that owns this output.
        let dup = unsafe { self.output.DuplicateOutput(&self.dev) }
            .map_err(|e| err("DuplicateOutput", e))?;
        // SAFETY: a live duplication.
        let desc = unsafe { dup.GetDesc() };
        stats.rotation = desc.Rotation.0;
        self.rotation = dxgi_rotation(desc.Rotation.0);
        self.dup = Some(dup);
        Ok(())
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

    fn idle_frame(&mut self, now: Instant, stats: &mut DxgiStats) -> Option<Frame> {
        let mut f = self.last.clone()?;
        f.damage.clear();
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
        self.staging
            .read(&self.dev, &self.ctx, &tex, PixelRect::whole(w, h), &mut buf)?;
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
            staging: Staging::default(),
            pacer: Pacer::new(self.pacing),
            sequence: 0,
            last: None,
            frames: FramePool::default(),
            lost_in_a_row: 0,
            started: Instant::now(),
        };
        a.duplicate(&mut self.stats)?;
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
            if a.pacer.idle_due(now)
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
                (Some(r), _) => Some(a.read(r)),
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
            let (timestamp, _) = clock::normalise(
                clock::qpc_ticks(info.LastPresentTime),
                clock::monotonic_now(),
                clock::realtime_now(),
            );
            let mut g =
                FrameGeometry::covering(a.monitor.logical, a.monitor.logical, w, h, "output");
            g.output = Some(a.monitor.px.device.clone());
            g.fullscreen = true;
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
