//! Windows.Graphics.Capture of one window (`CreateForWindow`) or one monitor
//! (`CreateForMonitor`), the way spike S7's `iwr-s7-capture` first grabbed
//! frames: a free-threaded frame pool of two BGRA8 buffers, no cursor, no
//! yellow border where Windows allows dropping it.
//!
//! - `FrameArrived` only signals a channel; frames are read on the caller's
//!   thread in [`next_frame`](CaptureSource::next_frame), so nothing is copied
//!   that the caller never asks for: the latest frame replaces older ones.
//! - Window frames show the window's visible bounds, title bar included.
//!   The client area is cut out on the GPU (`CopySubresourceRegion` of just
//!   that box into a staging texture), so frames are content-only, as with
//!   ext-image-copy-capture on Linux, and only the crop crosses to the CPU.
//! - Damage is exact: each frame is compared with the previous one
//!   (`maths::changed_rect`), so a game redrawing the same picture 60 times a
//!   second yields no frames, only the idle repeats.
//! - A move changes no pixels and brings no frame, so the session looks at
//!   where the window is every 50 ms while it waits, and returns an idle
//!   frame with the new geometry when it moved, was resized, minimised or
//!   changed monitor (and with it, scale).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use iwr_core::Rect;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::Interface;

use crate::clock::{self, ClockSource};
use crate::pacing::Pacer;
use crate::windows::d3d::{Staging, device, err};
use crate::windows::maths::{
    PlaceWatch, client_in_frame, held_part, idle_geometry, parse_handle, part_geometry, region_in,
    system_relative_time, take_reading, usable_picture,
};
use crate::windows::win32::{self, GEOMETRY_POLL, Monitor, PROVIDER_ID};
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameData,
    FrameGeometry, FramePool, Pacing, PixelFormat, PixelRect, SourceKind, WindowInfo,
};

/// Windows.Graphics.Capture exists here (Windows 10 1903 and later, and a
/// session with a desktop: not session 0).
pub fn wgc_available() -> bool {
    join_mta();
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// Puts the calling thread in the multithreaded apartment, once per thread.
///
/// The session may be started on one thread and polled from another (the
/// pipeline's capture thread). Every WinRT object it keeps is agile: the
/// item, the session, the frame pool (`CreateFreeThreaded`) and its frames
/// (the windows crate marks only agile classes `Send`), and the Direct3D
/// device wrapper over a device made without `SINGLETHREADED`. So any
/// apartment may call them; what each thread needs is to be in one, and a
/// thread that never initialised COM is only in the implicit MTA while some
/// other thread keeps the MTA alive. `start` and `next_frame` call this.
///
/// The MTA itself is kept for the whole process (`CoIncrementMTAUsage`, once):
/// the windows crate caches WinRT factories (`IsSupported`,
/// `CreateFreeThreaded`) process-wide, and when the last thread in the MTA
/// ended (a pipeline restart ends its capture thread) COM tore the apartment
/// down and unloaded their DLLs, so the next capture thread read an unloaded
/// DLL: an access violation (test `the_capture_check_survives_the_threads_that_made_it`).
fn join_mta() {
    static KEPT: std::sync::Once = std::sync::Once::new();
    KEPT.call_once(|| {
        // SAFETY: no arguments; the cookie is never given back, so the MTA
        // lives as long as the process.
        if let Err(e) = unsafe { CoIncrementMTAUsage() } {
            tracing::warn!("CoIncrementMTAUsage: {e}");
        }
    });
    thread_local! {
        static JOINED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    JOINED.with(|j| {
        if !j.get() {
            // SAFETY: plain WinRT initialisation for this thread; a thread
            // already initialised another way keeps it (the error is ignored,
            // and the thread never uninitialises, so the count can't drop).
            let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            j.set(true);
        }
    });
}

/// Counters for tests and the probe.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct WgcStats {
    /// `FrameArrived` frames taken from the pool (older ones replaced by a
    /// newer one before a read count too).
    pub frames_arrived: u64,
    /// Frames read back to the CPU.
    pub frames_read: u64,
    /// Read frames identical to the previous one, so not delivered.
    pub unchanged: u64,
    pub frames_delivered: u64,
    pub idle_delivered: u64,
    /// Idle frames sent because the window moved, resized or changed monitor.
    pub geometry_changes: u64,
    /// Frame pool re-creations after a size change.
    pub pool_recreated: u64,
    /// Frames that came in a buffer smaller than their content (an older
    /// size, handed out after a `Recreate`): a window frame gives the part
    /// it holds, a monitor frame is dropped.
    pub stale_buffer: u64,
    /// Changes of a captured monitor's place or scale seen during the
    /// capture.
    pub monitor_changes: u64,
    pub cursor_off: bool,
    pub border_off: bool,
    /// From `StartCapture` to the first delivered frame.
    pub first_frame_ms: Option<f64>,
    /// Where that time goes: from `StartCapture` to the first `FrameArrived`
    /// event, to the first frame's present time (on the QPC clock; negative
    /// when the frame shows content presented before the capture started),
    /// and the longest GPU-to-CPU read of a frame.
    pub first_arrival_ms: Option<f64>,
    pub first_present_ms: Option<f64>,
    pub readback_ms_max: f64,
    /// [`clock::monotonic_now`] at `StartCapture`, in ms: frame timestamps
    /// are on this clock (QueryPerformanceCounter).
    pub start_timestamp_ms: f64,
    /// Frames whose present time was missing or not on that clock and
    /// became the arrival time instead.
    pub clock_arrival: u64,
    /// The last frame's `ContentSize`.
    pub content_size: (u32, u32),
}

enum Target {
    Window { hwnd: isize, region: Option<Rect> },
    Monitor(Monitor),
}

/// `IDirect3DDevice` is a WinRT wrapper of a free-threaded D3D11 device; the
/// windows crate does not mark it `Send`.
struct WinRtDevice(IDirect3DDevice);
// SAFETY: the object is agile (it wraps a D3D11 device created without
// D3D11_CREATE_DEVICE_SINGLETHREADED) and is only used through `&mut self`.
unsafe impl Send for WinRtDevice {}

struct Active {
    target: Target,
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    d3d: WinRtDevice,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    staging: Staging,
    pool_size: SizeInt32,
    arrived: Receiver<()>,
    closed: Arc<AtomicBool>,
    pending: Option<Direct3D11CaptureFrame>,
    pacer: Pacer,
    sequence: u64,
    last: Option<Frame>,
    frames: FramePool,
    /// The window's latest geometry for the last frame's size (window targets).
    geometry: Option<FrameGeometry>,
    next_geometry_poll: Instant,
    /// Monitor targets: when the monitor's place and scale are read again
    /// (each second, and on a new frame size).
    place: PlaceWatch,
    started: Instant,
    /// When the first `FrameArrived` event fired (set by the handler).
    first_arrival: Arc<OnceLock<Instant>>,
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Some(f) = self.pending.take() {
            let _ = f.Close();
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Windows.Graphics.Capture of a window or a monitor (see the module docs).
pub struct WgcCapture {
    pacing: Pacing,
    active: Option<Active>,
    stats: WgcStats,
}

impl Default for WgcCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl WgcCapture {
    pub fn new() -> Self {
        Self::with_pacing(Pacing::default())
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            active: None,
            stats: WgcStats::default(),
        }
    }

    pub fn stats(&self) -> &WgcStats {
        &self.stats
    }

    fn open(&mut self, target: &CaptureTarget) -> Result<(), CaptureError> {
        if !wgc_available() {
            return Err(CaptureError::Unsupported(
                "Windows.Graphics.Capture is not available in this session".into(),
            ));
        }
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| err("IGraphicsCaptureItemInterop", e))?;
        let (target, item) = match target {
            CaptureTarget::Window { handle } | CaptureTarget::WindowRegion { handle, .. } => {
                let hwnd = parse_handle(handle)
                    .filter(|&h| win32::window_alive(h))
                    .ok_or_else(|| CaptureError::TargetNotFound(handle.clone()))?;
                // SAFETY: a live top-level window handle.
                let item: GraphicsCaptureItem =
                    unsafe { interop.CreateForWindow(HWND(hwnd as *mut _)) }
                        .map_err(|e| err("CreateForWindow", e))?;
                let region = match target {
                    CaptureTarget::WindowRegion { region, .. } => Some(*region),
                    _ => None,
                };
                (Target::Window { hwnd, region }, item)
            }
            CaptureTarget::Output { name } => {
                let mon = win32::find_monitor(name)
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("monitor {name:?}")))?;
                // SAFETY: a live monitor handle from EnumDisplayMonitors.
                let item: GraphicsCaptureItem =
                    unsafe { interop.CreateForMonitor(HMONITOR(mon.handle as *mut _)) }
                        .map_err(|e| err("CreateForMonitor", e))?;
                (Target::Monitor(mon), item)
            }
            CaptureTarget::Picked { .. } | CaptureTarget::Device { .. } => {
                return Err(CaptureError::Unsupported(
                    "Windows.Graphics.Capture takes a window or a monitor".into(),
                ));
            }
        };
        let (dev, ctx) = device(None)?;
        let dxgi: IDXGIDevice = dev.cast().map_err(|e| err("IDXGIDevice", e))?;
        // SAFETY: a live DXGI device.
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|i| i.cast())
            .map_err(|e| err("CreateDirect3D11DeviceFromDXGIDevice", e))?;
        let size = item
            .Size()
            .map_err(|e| err("GraphicsCaptureItem::Size", e))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| err("CreateFreeThreaded", e))?;
        let (tx, arrived) = sync_channel(1);
        let first_arrival = Arc::new(OnceLock::new());
        let first = first_arrival.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = first.set(Instant::now());
            // Full means a wake-up is already waiting: nothing is lost.
            let _ = tx.try_send(());
            Ok(())
        }))
        .map_err(|e| err("FrameArrived", e))?;
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            Ok(())
        }))
        .map_err(|e| err("GraphicsCaptureItem::Closed", e))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| err("CreateCaptureSession", e))?;
        self.stats.cursor_off = session.SetIsCursorCaptureEnabled(false).is_ok();
        // Windows 11 lets an unpackaged program drop the yellow border; where
        // it refuses, the border shows around the captured window.
        self.stats.border_off = session.SetIsBorderRequired(false).is_ok();
        session.StartCapture().map_err(|e| err("StartCapture", e))?;
        let now = Instant::now();
        self.stats.start_timestamp_ms = clock::monotonic_now().as_secs_f64() * 1000.0;
        self.active = Some(Active {
            target,
            _item: item,
            pool,
            session,
            d3d: WinRtDevice(d3d),
            dev,
            ctx,
            staging: Staging::default(),
            pool_size: size,
            arrived,
            closed,
            pending: None,
            pacer: Pacer::new(self.pacing),
            sequence: 0,
            last: None,
            frames: FramePool::default(),
            geometry: None,
            next_geometry_poll: now,
            place: PlaceWatch::new(now),
            started: now,
            first_arrival,
        });
        Ok(())
    }
}

/// Two geometries put the frame in the same place.
fn same_place(a: &Option<FrameGeometry>, b: &Option<FrameGeometry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.logical == b.logical
                && a.content == b.content
                && a.output == b.output
                && a.fullscreen == b.fullscreen
        }
        _ => false,
    }
}

/// Where a window's frame of `w`×`h` pixels lies: the content area (or the
/// region in it), its monitor, the frame's pixels per logical unit. `None`
/// while it is minimised or gone. Also returns the crop in the WGC frame
/// for a frame of `content` pixels in a texture of `texture` pixels: when
/// the texture is smaller (an older buffer, after a resize), the crop is the
/// part it holds and the geometry that part's ([`part_geometry`]).
fn window_frame(
    hwnd: isize,
    region: Option<&Rect>,
    content: (u32, u32),
    texture: (u32, u32),
) -> Option<(FrameGeometry, PixelRect)> {
    let (wg, place) = win32::window_geometry(hwnd)?;
    let mut crop = client_in_frame(&place.bounds, &place.client, content)?;
    let content_logical = wg.global();
    let mut g = FrameGeometry::covering(
        content_logical,
        content_logical,
        crop.width,
        crop.height,
        PROVIDER_ID,
    );
    if let Some(r) = region {
        let inner = region_in(crop, r)?;
        let r_px = Rect::new(
            (inner.x - crop.x) as f32,
            (inner.y - crop.y) as f32,
            inner.width as f32,
            inner.height as f32,
        );
        let logical = g.frame_to_logical(&r_px);
        g = FrameGeometry::covering(
            logical,
            content_logical,
            inner.width,
            inner.height,
            PROVIDER_ID,
        );
        crop = inner;
    }
    let held = held_part(crop, texture)?;
    g = part_geometry(&g, crop, held);
    let crop = held;
    g.output = wg.output.clone();
    g.fullscreen = wg.fullscreen;
    Some((g, crop))
}

/// A whole monitor's frame: where the monitor is now and its scale. DXGI
/// duplication uses it too.
pub(super) fn monitor_geometry(m: &Monitor, w: u32, h: u32) -> FrameGeometry {
    let mut g = FrameGeometry::covering(m.logical, m.logical, w, h, "output");
    g.output = Some(m.px.device.clone());
    g.fullscreen = true;
    g
}

impl Active {
    fn kind(&self) -> SourceKind {
        match self.target {
            Target::Window { .. } => SourceKind::Window,
            Target::Monitor(_) => SourceKind::Output,
        }
    }

    fn deliver(&mut self, mut f: Frame, now: Instant, stats: &mut WgcStats) -> Frame {
        f.sequence = self.sequence;
        self.sequence += 1;
        self.pacer.on_deliver(now);
        stats.frames_delivered += 1;
        if f.damage.is_empty() {
            stats.idle_delivered += 1;
        }
        if stats.first_frame_ms.is_none() {
            stats.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
            stats.first_arrival_ms = self
                .first_arrival
                .get()
                .map(|t| t.saturating_duration_since(self.started).as_secs_f64() * 1000.0);
        }
        self.frames.keep_last(&mut self.last, &f);
        f
    }

    fn idle_frame(&mut self, now: Instant, stats: &mut WgcStats) -> Option<Frame> {
        let mut f = self.last.clone()?;
        f.damage.clear();
        match &self.target {
            Target::Window { .. } => f.geometry = self.geometry.clone(),
            Target::Monitor(m) => f.geometry = Some(monitor_geometry(m, f.width, f.height)),
        }
        Some(self.deliver(f, now, stats))
    }

    /// Monitor targets: read the monitor's place and scale again. True when
    /// they changed (a scale or layout change that didn't end the capture).
    fn refresh_monitor(&mut self, stats: &mut WgcStats) -> bool {
        let Target::Monitor(m) = &mut self.target else {
            return false;
        };
        let read = win32::find_monitor(&m.px.device);
        let changed = take_reading(m, read);
        if changed {
            stats.monitor_changes += 1;
        }
        changed
    }

    /// Read `frame` back (the crop only), compare it with the last one, and
    /// return it when it changed or an idle frame is due.
    fn process(
        &mut self,
        frame: Direct3D11CaptureFrame,
        now: Instant,
        stats: &mut WgcStats,
    ) -> Result<Option<Frame>, CaptureError> {
        let content = frame.ContentSize().map_err(|e| err("ContentSize", e))?;
        stats.content_size = (content.Width.max(0) as u32, content.Height.max(0) as u32);
        if content.Width != self.pool_size.Width || content.Height != self.pool_size.Height {
            // The item changed size: buffers of the new size from the next
            // frame on; this one still has the old buffer size.
            if content.Width > 0 && content.Height > 0 {
                self.pool
                    .Recreate(
                        &self.d3d.0,
                        DirectXPixelFormat::B8G8R8A8UIntNormalized,
                        2,
                        content,
                    )
                    .map_err(|e| err("Recreate", e))?;
                stats.pool_recreated += 1;
            }
        }
        self.pool_size = content;
        let surface = frame.Surface().map_err(|e| err("Surface", e))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|e| err("IDirect3DDxgiInterfaceAccess", e))?;
        // SAFETY: the surface is a live D3D11 texture.
        let tex: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(|e| err("GetInterface", e))?;
        let mut desc = Default::default();
        // SAFETY: a live texture; GetDesc only fills `desc`.
        unsafe { tex.GetDesc(&mut desc) };
        // After a Recreate the pool can still hand out frames in buffers of
        // an older size: the new picture, cut to the old buffer (a window
        // moved to a monitor of another DPI), or a minimised window's 256x45
        // after the restore. The pool is already being remade at the new
        // size above. A window frame gives the part it holds, with that
        // part's geometry: the window's next frame may be a long time coming
        // when it doesn't repaint. A monitor frame that doesn't fit is
        // dropped: a monitor's size changes only with its mode, and then
        // the whole desktop is drawn again.
        let content = (content.Width.max(0) as u32, content.Height.max(0) as u32);
        let texture = (desc.Width, desc.Height);
        if matches!(self.target, Target::Monitor(_)) && self.place.due(now, Some(content)) {
            self.refresh_monitor(stats);
        }
        if usable_picture(content, texture).is_none() {
            stats.stale_buffer += 1;
        }
        let (geometry, crop) = match &self.target {
            Target::Window { hwnd, region } => {
                match window_frame(*hwnd, region.as_ref(), content, texture) {
                    Some((g, c)) => (Some(g), c),
                    // Minimised, gone, or nothing of it in this buffer.
                    None => {
                        let _ = frame.Close();
                        return Ok(None);
                    }
                }
            }
            Target::Monitor(m) => match usable_picture(content, texture) {
                Some(usable) => (
                    Some(monitor_geometry(m, usable.0, usable.1)),
                    PixelRect::whole(usable.0, usable.1),
                ),
                None => {
                    let _ = frame.Close();
                    return Ok(None);
                }
            },
        };
        if crop.width == 0 || crop.height == 0 {
            let _ = frame.Close();
            return Ok(None);
        }
        let raw_time = frame
            .SystemRelativeTime()
            .ok()
            .and_then(|t| system_relative_time(t.Duration));
        let mut buf = self.frames.take(crop.byte_len());
        let read_from = Instant::now();
        let read = self
            .staging
            .read(&self.dev, &self.ctx, &tex, crop, &mut buf);
        let _ = frame.Close();
        read?;
        stats.readback_ms_max = stats
            .readback_ms_max
            .max(read_from.elapsed().as_secs_f64() * 1000.0);
        stats.frames_read += 1;
        let (w, h) = (crop.width, crop.height);
        let damage = match &self.last {
            Some(l) if l.width == w && l.height == h => {
                crate::windows::maths::changed_rect(&l.data, &buf, w, h, w * 4)
                    .into_iter()
                    .collect()
            }
            _ => vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
        };
        if matches!(self.target, Target::Window { .. }) {
            self.geometry = geometry.clone();
        }
        if damage.is_empty() && !self.pacer.should_deliver(now, false) {
            stats.unchanged += 1;
            self.frames.give_vec(buf);
            return Ok(None);
        }
        let (timestamp, clock_source) =
            clock::normalise(raw_time, clock::monotonic_now(), clock::realtime_now());
        if clock_source == ClockSource::Arrival {
            stats.clock_arrival += 1;
        }
        if stats.first_present_ms.is_none() {
            stats.first_present_ms =
                Some(timestamp.as_secs_f64() * 1000.0 - stats.start_timestamp_ms);
        }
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
            source: self.kind(),
            geometry,
        };
        Ok(Some(self.deliver(f, now, stats)))
    }

    /// Look at where the window is; `true` when its geometry changed.
    fn poll_geometry(&mut self) -> Result<bool, CaptureError> {
        let Target::Window { hwnd, region } = &self.target else {
            return Ok(false);
        };
        if !win32::window_alive(*hwnd) {
            return Err(CaptureError::Stopped("the window closed".into()));
        }
        let Some(last) = &self.last else {
            return Ok(false);
        };
        let size = (
            self.pool_size.Width.max(0) as u32,
            self.pool_size.Height.max(0) as u32,
        );
        let last_scale = last.geometry.as_ref().map(|g| (g.scale_x, g.scale_y));
        let now = window_frame(*hwnd, region.as_ref(), size, size).map(|(g, crop)| {
            // Until a frame of the new size comes, the repeated frame's
            // pixels are described as they are (maths::idle_geometry).
            if (crop.width, crop.height) != (last.width, last.height) {
                idle_geometry(g, (last.width, last.height), last_scale)
            } else {
                g
            }
        });
        if same_place(&self.geometry, &now) {
            return Ok(false);
        }
        self.geometry = now;
        Ok(true)
    }
}

impl CaptureSource for WgcCapture {
    fn id(&self) -> &'static str {
        "wgc"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            needs_user_consent_dialog: false,
            reports_damage: true,
            // WDA_EXCLUDEFROMCAPTURE on the overlay keeps it out of window
            // and monitor captures alike (spike S7).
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
        self.stats = WgcStats::default();
        self.open(&target)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        join_mta();
        let deadline = Instant::now() + timeout;
        let stats = &mut self.stats;
        let a = self
            .active
            .as_mut()
            .ok_or_else(|| CaptureError::Backend("next_frame before start".into()))?;
        loop {
            let now = Instant::now();
            if a.closed.load(Ordering::Acquire) {
                return Err(CaptureError::Stopped(match a.target {
                    Target::Window { .. } => "the window closed".into(),
                    Target::Monitor(_) => "the monitor went away".into(),
                }));
            }
            if matches!(a.target, Target::Window { .. }) && now >= a.next_geometry_poll {
                a.next_geometry_poll = now + GEOMETRY_POLL;
                if a.poll_geometry()? {
                    stats.geometry_changes += 1;
                    if let Some(f) = a.idle_frame(now, stats) {
                        return Ok(Some(f));
                    }
                }
            }
            if matches!(a.target, Target::Monitor(_))
                && a.place.due(now, None)
                && a.refresh_monitor(stats)
                && let Some(f) = a.idle_frame(now, stats)
            {
                // The monitor moved or changed scale: say so with the last
                // picture, whose geometry idle_frame computes afresh.
                return Ok(Some(f));
            }
            while let Ok(f) = a.pool.TryGetNextFrame() {
                stats.frames_arrived += 1;
                if let Some(old) = a.pending.replace(f) {
                    let _ = old.Close();
                }
            }
            if a.pending.is_some() && now >= a.pacer.next_request_at(now) {
                a.pacer.on_request(now);
                if let Some(f) = a.pending.take()
                    && let Some(frame) = a.process(f, now, stats)?
                {
                    return Ok(Some(frame));
                }
                continue;
            }
            if a.pacer.idle_due(now)
                && let Some(f) = a.idle_frame(now, stats)
            {
                return Ok(Some(f));
            }
            if now >= deadline {
                return Ok(None);
            }
            let mut wake = deadline;
            match a.target {
                Target::Window { .. } => wake = wake.min(a.next_geometry_poll),
                Target::Monitor(_) => wake = wake.min(a.place.next_check()),
            }
            if a.pending.is_some() {
                wake = wake.min(a.pacer.next_request_at(now));
            }
            if let Some(t) = a.pacer.idle_due_at() {
                wake = wake.min(t);
            }
            match a.arrived.recv_timeout(wake.saturating_duration_since(now)) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // The handler is gone with the pool: wait by time only.
                    std::thread::sleep(wake.saturating_duration_since(now));
                }
            }
        }
    }

    fn stop(&mut self) {
        self.active = None;
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(Active::kind)
    }

    /// True for windows and monitors alike: the overlay sets
    /// `WDA_EXCLUDEFROMCAPTURE`, which keeps it out of Windows.Graphics.Capture
    /// monitor frames (spike S7, "PresentMon and capture exclusion"), and a
    /// window item never shows other windows.
    fn excludes_overlays(&self) -> bool {
        self.active.is_some()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    /// The windows crate caches `IsSupported`'s WinRT factory for the whole
    /// process. Each pipeline start runs capture on a new thread: when the
    /// only thread in the multithreaded apartment ended, COM tore the
    /// apartment down and unloaded the factory's DLL, and the next capture
    /// thread's check read the unloaded DLL. On a Windows PC that was an
    /// access violation that ended the app when Local AI restarted the
    /// pipeline (docs/phase3/app-windows.md "Bugs found and fixed").
    #[test]
    fn the_capture_check_survives_the_threads_that_made_it() {
        for _ in 0..3 {
            std::thread::spawn(|| {
                let _ = super::wgc_available();
            })
            .join()
            .unwrap();
        }
    }
}
