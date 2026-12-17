//! `ext-image-copy-capture-v1` of one toplevel (window) or one output, with
//! `ext-foreign-toplevel-list-v1` for window handles. No portal, no dialog,
//! and a window capture never contains other surfaces, so the overlay is
//! excluded by construction. Offered by COSMIC, sway (wlroots) and Hyprland;
//! not by KWin 6.7 or niri 26.04, which use the portal.
//!
//! Frames are copied into one reused `wl_shm` buffer (a memfd) and read out
//! with `pread`. What the backend normalises:
//! - **pacing** ([`crate::Pacing`]): COSMIC answers every capture at once,
//!   sway waits for damage; the caller sees changed frames plus idle frames;
//! - **timestamps** ([`crate::clock::normalise`]): COSMIC stamps undamaged
//!   frames with the wall clock;
//! - **transform**: nested COSMIC output captures arrive vertically flipped
//!   (`flipped_180`); frames and damage are returned upright.

use std::time::{Duration, Instant};

use iwr_core::Rect;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as eh, ext_foreign_toplevel_list_v1 as el,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1 as tsm,
    ext_image_capture_source_v1 as src, ext_output_image_capture_source_manager_v1 as osm,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1 as fr, ext_image_copy_capture_manager_v1 as cm,
    ext_image_copy_capture_session_v1 as cs,
};

use super::geometry::OutputTracker;
use super::wl::{SHM_PREFERENCE, ShmBuffer, dispatch_until, dispatch_while};
use crate::clock::{self, ClockSource};
use crate::frame::{FrameData, FramePool, PixelRect, Transform};
use crate::geometry::{
    FrameGeometryTracker, GeometryError, GeometryProvider, OutputInfo, WindowQuery,
};
use crate::pacing::Pacer;
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameGeometry, Pacing,
    SourceKind, WindowInfo,
};

/// How long to wait for the compositor's answer to setup requests.
const SETUP_TIMEOUT: Duration = Duration::from_secs(3);

/// How many captures may fail in a row before the session gives up.
const MAX_CONSECUTIVE_FAILURES: u32 = 50;

/// Counts failed captures in a row: one completed frame ends the streak, so
/// scattered failures over a long session never add up.
#[derive(Debug, Default)]
struct FailureStreak(u32);

impl FailureStreak {
    /// A capture failed. True when there have been too many in a row.
    fn fail(&mut self) -> bool {
        self.0 += 1;
        self.0 > MAX_CONSECUTIVE_FAILURES
    }

    /// A capture completed.
    fn completed(&mut self) {
        self.0 = 0;
    }
}

/// How long `start` waits for a window's first geometry (on the setup path;
/// frames never wait).
const FIRST_GEOMETRY_WAIT: Duration = Duration::from_secs(1);

/// `output` as the compositor reports it now, if `name` is still there.
fn reread_output(name: &str, outputs: &[super::geometry::OutputInfo]) -> Option<Rect> {
    outputs.iter().find(|o| o.name == name).map(|o| o.logical)
}

/// Where an output capture's outputs come from: an [`OutputTracker`] that
/// lives as long as the session (a fake in tests).
trait OutputWatch: Send {
    /// The outputs with every change already received. Must never wait.
    fn poll(&mut self) -> Result<Vec<OutputInfo>, GeometryError>;
}

impl OutputWatch for OutputTracker {
    fn poll(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
        OutputTracker::poll(self)
    }
}

/// An output capture's output: its global logical rectangle, kept current
/// (the output may move, rescale or change mode mid-session).
struct WatchedOutput {
    name: String,
    rect: Rect,
    /// When `rect` was last confirmed (monotonic): frames carry it as
    /// `measured_at`, so a stale rectangle never looks fresh.
    read_at: Duration,
    watch: Option<Box<dyn OutputWatch>>,
}

impl WatchedOutput {
    /// Apply the output changes the compositor has sent. Cheap and never
    /// waits, so it runs on every frame. A failed poll means the tracker's
    /// connection is gone: it is dropped for the rest of the session, never
    /// reconnected on the frame path, and the rectangle keeps its old stamp.
    fn refresh(&mut self, now: Duration) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        match w.poll() {
            Ok(outputs) => {
                if let Some(r) = reread_output(&self.name, &outputs) {
                    self.rect = r;
                    self.read_at = now;
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, output = %self.name, "output tracking lost");
                self.watch = None;
            }
        }
    }
}

#[derive(Debug, Default)]
struct Toplevel {
    handle: Option<eh::ExtForeignToplevelHandleV1>,
    identifier: String,
    title: String,
    app_id: String,
    done: bool,
    closed: bool,
}

#[derive(Debug, Default)]
struct SessionState {
    buffer_size: Option<(u32, u32)>,
    shm_formats: Vec<wl_shm::Format>,
    dmabuf_formats: usize,
    /// Constraints complete (a `done` arrived after the last constraint event).
    done: bool,
    /// Bumped on every `done`: a new set of constraints.
    generation: u64,
    stopped: bool,
}

#[derive(Debug, Default)]
struct FrameState {
    damage: Vec<[i32; 4]>,
    present: Option<Duration>,
    transform: u32,
    ready: bool,
    failed: Option<WEnum<fr::FailureReason>>,
}

#[derive(Default)]
struct State {
    toplevels: Vec<Toplevel>,
    outputs: Vec<(wl_output::WlOutput, String)>,
    session: SessionState,
    frame: FrameState,
}

/// Counters for logs and tests.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ExtCaptureStats {
    /// Frames the compositor completed (`ready`), delivered or not.
    pub frames_captured: u64,
    /// Of those, frames with no damage.
    pub frames_without_damage: u64,
    /// Frames returned to the caller.
    pub frames_delivered: u64,
    /// Of those, idle frames (no damage).
    pub idle_delivered: u64,
    /// Presentation-time clocks seen on completed frames.
    pub clock_monotonic: u64,
    pub clock_realtime: u64,
    pub clock_arrival: u64,
    /// Frames that failed (and were retried), by reason.
    pub failed_buffer_constraints: u64,
    pub failed_other: u64,
    /// Buffer (re)allocations.
    pub buffers_allocated: u64,
    /// The transform of the last completed frame (`wl_output.transform`).
    pub last_transform: u32,
    pub shm_formats_offered: usize,
    pub dmabuf_formats_offered: usize,
}

struct Active {
    region: Option<Rect>,
    kind: SourceKind,
    /// For output captures: the output and its rectangle.
    output: Option<WatchedOutput>,
    /// Failed captures since the last completed frame.
    failures: FailureStreak,
    source: src::ExtImageCaptureSourceV1,
    session: cs::ExtImageCopyCaptureSessionV1,
    buffer: Option<ShmBuffer>,
    buffer_generation: u64,
    /// The capture in flight and when it was requested.
    pending: Option<(fr::ExtImageCopyCaptureFrameV1, Instant)>,
    /// The next capture must tell the compositor the whole buffer is stale
    /// and report full damage (new buffer).
    full_damage: bool,
    pacer: Pacer,
    /// The last delivered frame, for idle repeats: shares its pixels with the
    /// frame the consumer got.
    last: Option<Frame>,
    /// Buffers for the next reads, taken back from frames nobody holds.
    pool: FramePool,
    /// Normalised presentation time of the newest completed frame.
    last_present: Option<Duration>,
    sequence: u64,
}

impl Active {
    fn destroy(mut self) {
        if let Some((f, _)) = self.pending.take() {
            f.destroy();
        }
        self.session.destroy();
        self.source.destroy();
        // ShmBuffer's Drop destroys the buffer and its pool.
    }
}

struct Wayland {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    shm: wl_shm::WlShm,
    manager: cm::ExtImageCopyCaptureManagerV1,
    toplevel_sources: Option<tsm::ExtForeignToplevelImageCaptureSourceManagerV1>,
    output_sources: Option<osm::ExtOutputImageCaptureSourceManagerV1>,
    _list: Option<el::ExtForeignToplevelListV1>,
}

/// Which capture globals the compositor offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ExtCaptureGlobals {
    pub image_copy_capture_manager: bool,
    pub toplevel_source_manager: bool,
    pub output_source_manager: bool,
    pub foreign_toplevel_list: bool,
}

fn globals_of(list: &GlobalList) -> ExtCaptureGlobals {
    let names: Vec<String> = list
        .contents()
        .clone_list()
        .into_iter()
        .map(|g| g.interface)
        .collect();
    let has = |n: &str| names.iter().any(|g| g == n);
    ExtCaptureGlobals {
        image_copy_capture_manager: has("ext_image_copy_capture_manager_v1"),
        toplevel_source_manager: has("ext_foreign_toplevel_image_capture_source_manager_v1"),
        output_source_manager: has("ext_output_image_capture_source_manager_v1"),
        foreign_toplevel_list: has("ext_foreign_toplevel_list_v1"),
    }
}

/// Look at `$WAYLAND_DISPLAY`'s globals.
pub fn probe_ext_capture() -> Result<ExtCaptureGlobals, CaptureError> {
    let conn = Connection::connect_to_env()
        .map_err(|e| CaptureError::Unsupported(format!("no Wayland display: {e}")))?;
    let (list, _q) = registry_queue_init::<State>(&conn)
        .map_err(|e| CaptureError::Backend(format!("wayland registry: {e}")))?;
    Ok(globals_of(&list))
}

/// Can [`ExtImageCopyCapture`] capture windows here?
pub fn ext_capture_available() -> bool {
    probe_ext_capture().is_ok_and(|g| {
        g.image_copy_capture_manager && g.toplevel_source_manager && g.foreign_toplevel_list
    })
}

impl Wayland {
    fn connect() -> Result<Self, CaptureError> {
        let conn = Connection::connect_to_env()
            .map_err(|e| CaptureError::Unsupported(format!("no Wayland display: {e}")))?;
        let (globals, queue) = registry_queue_init::<State>(&conn)
            .map_err(|e| CaptureError::Backend(format!("wayland registry: {e}")))?;
        let qh = queue.handle();
        let shm: wl_shm::WlShm = globals
            .bind(&qh, 1..=1, ())
            .map_err(|e| CaptureError::Unsupported(format!("wl_shm: {e}")))?;
        let manager: cm::ExtImageCopyCaptureManagerV1 =
            globals.bind(&qh, 1..=1, ()).map_err(|_| {
                CaptureError::Unsupported(
                    "the compositor offers no ext_image_copy_capture_manager_v1".into(),
                )
            })?;
        let toplevel_sources = globals.bind(&qh, 1..=1, ()).ok();
        let output_sources = globals.bind(&qh, 1..=1, ()).ok();
        let list: Option<el::ExtForeignToplevelListV1> = globals.bind(&qh, 1..=1, ()).ok();
        let mut state = State::default();
        for g in globals.contents().clone_list() {
            if g.interface == wl_output::WlOutput::interface().name {
                let o: wl_output::WlOutput =
                    globals.registry().bind(g.name, g.version.min(4), &qh, ());
                state.outputs.push((o, String::new()));
            }
        }
        let mut wl = Self {
            conn,
            queue,
            qh,
            state,
            shm,
            manager,
            toplevel_sources,
            output_sources,
            _list: list,
        };
        // Two roundtrips: the toplevel list, then each toplevel's properties.
        for _ in 0..2 {
            wl.queue
                .roundtrip(&mut wl.state)
                .map_err(|e| CaptureError::Backend(format!("wayland roundtrip: {e}")))?;
        }
        Ok(wl)
    }

    fn roundtrip(&mut self) -> Result<(), CaptureError> {
        self.queue
            .roundtrip(&mut self.state)
            .map(|_| ())
            .map_err(|e| CaptureError::Backend(format!("wayland roundtrip: {e}")))
    }

    fn wait(&mut self, until: Instant) -> Result<(), CaptureError> {
        dispatch_until(&self.conn, &mut self.queue, &mut self.state, until)
            .map(|_| ())
            .map_err(CaptureError::Backend)
    }
}

/// Window and output capture through ext-image-copy-capture. See the module
/// docs. Connects to `$WAYLAND_DISPLAY` lazily, on the first call that needs
/// it.
pub struct ExtImageCopyCapture {
    pacing: Pacing,
    wl: Option<Wayland>,
    active: Option<Active>,
    stats: ExtCaptureStats,
    geometry: FrameGeometryTracker,
}

impl Default for ExtImageCopyCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtImageCopyCapture {
    pub fn new() -> Self {
        Self::with_pacing(Pacing::default())
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            wl: None,
            active: None,
            stats: ExtCaptureStats::default(),
            geometry: FrameGeometryTracker::new(Duration::from_millis(250)),
        }
    }

    pub fn stats(&self) -> &ExtCaptureStats {
        &self.stats
    }

    /// Use this geometry provider for window frames instead of
    /// [`detect_provider`](crate::geometry::detect_provider); `None` turns
    /// [`Frame::geometry`] off for window captures.
    pub fn set_geometry_provider(&mut self, provider: Option<Box<dyn GeometryProvider>>) {
        self.geometry.set_provider(provider);
    }

    /// How often a window's geometry is re-read while its size stays the
    /// same (default 250 ms).
    pub fn set_geometry_interval(&mut self, interval: Duration) {
        self.geometry.set_interval(interval);
    }

    /// The last geometry provider error, if any.
    pub fn geometry_error(&self) -> Option<&str> {
        self.geometry.last_error.as_deref()
    }

    /// Geometry queries made so far.
    pub fn geometry_queries(&self) -> u64 {
        self.geometry.queries
    }

    /// The globals of the connected compositor.
    pub fn globals(&mut self) -> Result<ExtCaptureGlobals, CaptureError> {
        let wl = self.wayland()?;
        Ok(ExtCaptureGlobals {
            image_copy_capture_manager: true,
            toplevel_source_manager: wl.toplevel_sources.is_some(),
            output_source_manager: wl.output_sources.is_some(),
            foreign_toplevel_list: wl._list.is_some(),
        })
    }

    /// Output names (`wl_output.name`), in registry order.
    pub fn list_outputs(&mut self) -> Result<Vec<String>, CaptureError> {
        let wl = self.wayland()?;
        wl.roundtrip()?;
        Ok(wl.state.outputs.iter().map(|(_, n)| n.clone()).collect())
    }

    fn wayland(&mut self) -> Result<&mut Wayland, CaptureError> {
        if self.wl.is_none() {
            self.wl = Some(Wayland::connect()?);
        }
        self.wl
            .as_mut()
            .ok_or_else(|| CaptureError::Backend("no Wayland connection".into()))
    }

    fn open_session(&mut self, target: &CaptureTarget) -> Result<(), CaptureError> {
        let wl = self.wayland()?;
        wl.roundtrip()?;
        let mut query = None;
        let (source, region, kind, out_name) = match target {
            CaptureTarget::Window { handle } | CaptureTarget::WindowRegion { handle, .. } => {
                let mgr = wl.toplevel_sources.as_ref().ok_or_else(|| {
                    CaptureError::Unsupported(
                        "the compositor offers no ext_foreign_toplevel_image_capture_source_manager_v1"
                            .into(),
                    )
                })?;
                let t = wl
                    .state
                    .toplevels
                    .iter()
                    .find(|t| !t.closed && t.identifier == *handle)
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("window {handle:?}")))?;
                query = Some(WindowQuery {
                    handle: Some(t.identifier.clone()),
                    title: Some(t.title.clone()).filter(|s| !s.is_empty()),
                    app_id: Some(t.app_id.clone()).filter(|s| !s.is_empty()),
                    pid: None,
                    frame_size: None,
                    picked: false,
                });
                let top = t
                    .handle
                    .as_ref()
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("window {handle:?}")))?;
                let region = match target {
                    CaptureTarget::WindowRegion { region, .. } => Some(*region),
                    _ => None,
                };
                (
                    mgr.create_source(top, &wl.qh, ()),
                    region,
                    SourceKind::Window,
                    None,
                )
            }
            CaptureTarget::Output { name } => {
                let mgr = wl.output_sources.as_ref().ok_or_else(|| {
                    CaptureError::Unsupported(
                        "the compositor offers no ext_output_image_capture_source_manager_v1"
                            .into(),
                    )
                })?;
                let (out, n) = wl
                    .state
                    .outputs
                    .iter()
                    .find(|(_, n)| name.is_empty() || n == name)
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("output {name:?}")))?;
                (
                    mgr.create_source(out, &wl.qh, ()),
                    None,
                    SourceKind::Output,
                    Some(n.clone()),
                )
            }
            CaptureTarget::Picked { .. } => {
                return Err(CaptureError::Unsupported(
                    "ext-image-copy-capture has no picker; use the portal backend".into(),
                ));
            }
            CaptureTarget::Device { .. } => {
                return Err(CaptureError::Unsupported(
                    "ext-image-copy-capture captures windows and outputs; use V4l2Source for capture devices".into(),
                ));
            }
        };
        wl.state.session = SessionState::default();
        wl.state.frame = FrameState::default();
        let session = wl
            .manager
            .create_session(&source, cm::Options::empty(), &wl.qh, ());
        let ok = dispatch_while(&wl.conn, &mut wl.queue, &mut wl.state, SETUP_TIMEOUT, |s| {
            s.session.done || s.session.stopped
        })
        .map_err(CaptureError::Backend)?;
        if wl.state.session.stopped || !ok {
            session.destroy();
            source.destroy();
            return Err(CaptureError::Stopped(if ok {
                "the compositor stopped the capture session at once".into()
            } else {
                "no buffer constraints from the compositor".into()
            }));
        }
        let offered = (
            wl.state.session.shm_formats.len(),
            wl.state.session.dmabuf_formats,
            wl.state.session.buffer_size,
        );
        self.stats.shm_formats_offered = offered.0;
        self.stats.dmabuf_formats_offered = offered.1;
        // Where the frames lie: an output's rectangle, or the window's from
        // the geometry providers (queried as frames arrive).
        // The tracker is made here, on the setup path, and kept for the
        // session: frames only poll it.
        let output = out_name.and_then(|name| {
            let mut tracker = OutputTracker::new()
                .inspect_err(|e| tracing::debug!(error = %e, "no output tracker"))
                .ok()?;
            let rect = reread_output(&name, &tracker.outputs().ok()?)?;
            Some(WatchedOutput {
                name,
                rect,
                read_at: clock::monotonic_now(),
                watch: Some(Box::new(tracker)),
            })
        });
        self.geometry.reset(query);
        // The geometry thread starts here and measures for the buffer size;
        // the setup path (never a frame) waits a little for its first answer.
        self.geometry.prime_with(offered.2, FIRST_GEOMETRY_WAIT);
        self.active = Some(Active {
            region,
            kind,
            output,
            failures: FailureStreak::default(),
            source,
            session,
            buffer: None,
            buffer_generation: 0,
            pending: None,
            full_damage: true,
            pacer: Pacer::new(self.pacing),
            last: None,
            pool: FramePool::default(),
            last_present: None,
            sequence: 0,
        });
        Ok(())
    }

    /// (Re)allocate the buffer when the constraints changed.
    fn ensure_buffer(&mut self) -> Result<(), CaptureError> {
        let (Some(wl), Some(a)) = (self.wl.as_mut(), self.active.as_mut()) else {
            return Ok(());
        };
        let s = &wl.state.session;
        if a.buffer.is_some() && a.buffer_generation == s.generation {
            return Ok(());
        }
        let (w, h) = s
            .buffer_size
            .ok_or_else(|| CaptureError::Backend("no buffer_size from the compositor".into()))?;
        let format = SHM_PREFERENCE
            .iter()
            .copied()
            .find(|f| s.shm_formats.contains(f))
            .ok_or_else(|| {
                CaptureError::Unsupported(format!(
                    "no readable shm format offered (got {:?})",
                    s.shm_formats
                ))
            })?;
        a.buffer = None;
        a.buffer = Some(
            ShmBuffer::new(&wl.shm, &wl.qh, w, h, format)
                .map_err(|e| CaptureError::Backend(format!("shm buffer: {e}")))?,
        );
        a.buffer_generation = s.generation;
        a.full_damage = true;
        self.stats.buffers_allocated += 1;
        Ok(())
    }

    fn request_capture(&mut self, now: Instant) -> Result<(), CaptureError> {
        self.ensure_buffer()?;
        let (Some(wl), Some(a)) = (self.wl.as_mut(), self.active.as_mut()) else {
            return Ok(());
        };
        let Some(buf) = a.buffer.as_ref() else {
            return Ok(());
        };
        wl.state.frame = FrameState::default();
        let frame = a.session.create_frame(&wl.qh, ());
        frame.attach_buffer(&buf.buffer);
        if a.full_damage {
            frame.damage_buffer(0, 0, buf.width as i32, buf.height as i32);
        }
        frame.capture();
        a.pacer.on_request(now);
        a.pending = Some((frame, now));
        wl.conn
            .flush()
            .map_err(|e| CaptureError::Backend(format!("wayland flush: {e}")))?;
        Ok(())
    }

    /// Handle a completed (ready or failed) capture. Returns a frame to
    /// deliver, if any.
    fn complete(&mut self) -> Result<Option<Frame>, CaptureError> {
        let (Some(wl), Some(a)) = (self.wl.as_mut(), self.active.as_mut()) else {
            return Ok(None);
        };
        let Some((frame_obj, _requested)) = a.pending.take() else {
            return Ok(None);
        };
        frame_obj.destroy();
        let fs = std::mem::take(&mut wl.state.frame);
        if let Some(reason) = fs.failed {
            return match reason {
                WEnum::Value(fr::FailureReason::BufferConstraints) => {
                    // New constraints follow (resize); ensure_buffer reallocates
                    // once the session's `done` arrives.
                    self.stats.failed_buffer_constraints += 1;
                    Ok(None)
                }
                WEnum::Value(fr::FailureReason::Stopped) => Err(CaptureError::Stopped(
                    "the capture source went away (window closed?)".into(),
                )),
                other => {
                    self.stats.failed_other += 1;
                    if a.failures.fail() {
                        Err(CaptureError::Backend(format!(
                            "captures keep failing ({other:?})"
                        )))
                    } else {
                        Ok(None)
                    }
                }
            };
        }
        a.failures.completed();
        let mono_now = clock::monotonic_now();
        let (timestamp, clock_src) = clock::normalise(fs.present, mono_now, clock::realtime_now());
        match clock_src {
            ClockSource::Monotonic => self.stats.clock_monotonic += 1,
            ClockSource::Realtime => self.stats.clock_realtime += 1,
            ClockSource::Arrival => self.stats.clock_arrival += 1,
        }
        self.stats.frames_captured += 1;
        self.stats.last_transform = fs.transform;
        a.last_present = Some(timestamp);
        let full = std::mem::take(&mut a.full_damage);
        if let Some(o) = a.output.as_mut() {
            o.refresh(mono_now);
        }
        let has_damage = full || !fs.damage.is_empty();
        if !has_damage {
            self.stats.frames_without_damage += 1;
        }
        let now = Instant::now();
        if !a.pacer.should_deliver(now, has_damage) {
            return Ok(None);
        }
        let Some(buf) = a.buffer.as_ref() else {
            return Ok(None);
        };
        let (bw, bh, stride) = (buf.width, buf.height, buf.stride);
        let inverse = Transform::from_wl(fs.transform).inverse();
        let (w, h) = inverse.output_size(bw, bh);
        let damage = if full {
            vec![Rect::new(0.0, 0.0, w as f32, h as f32)]
        } else {
            fs.damage
                .iter()
                .map(|d| {
                    inverse.map_rect(
                        &Rect::new(d[0] as f32, d[1] as f32, d[2] as f32, d[3] as f32),
                        bw,
                        bh,
                    )
                })
                .collect()
        };
        // The frame's fields first, its pixels last: a region whose part of
        // the window did not change is not read at all.
        let mut frame = Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: buf.format,
            data: FrameData::default(),
            damage,
            damage_exact: true,
            timestamp,
            sequence: a.sequence,
            source: a.kind,
            geometry: match (&a.kind, &a.output) {
                (SourceKind::Output, Some(o)) => {
                    let mut g = FrameGeometry::covering(o.rect, o.rect, w, h, "output");
                    g.measured_at = o.read_at;
                    g.output = Some(o.name.clone());
                    g.fullscreen = true;
                    Some(g)
                }
                (SourceKind::Output, None) => None,
                (SourceKind::Window, _) => self.geometry.geometry_for(w, h),
                // Never produced here (only V4l2Source captures external pictures).
                (SourceKind::External, _) => None,
            },
        };
        let mut crop = PixelRect::whole(w, h);
        if let Some(region) = a.region {
            crop = PixelRect::clamp(region, w, h);
            frame = frame.cropped(crop, FrameData::default());
            if full {
                frame.damage = vec![Rect::new(0.0, 0.0, frame.width as f32, frame.height as f32)];
            }
            if frame.damage.is_empty() && !a.pacer.idle_due(now) && a.last.is_some() {
                // Damage elsewhere in the window: nothing changed in the region.
                return Ok(None);
            }
        }
        // The one read out of the shm buffer, into a pooled buffer: the
        // output's transform undone and only the region read, in one pass.
        frame.data = inverse
            .read_region(buf.bytes(), bw, bh, stride, crop, &mut a.pool)
            .into();
        a.sequence += 1;
        a.pacer.on_deliver(now);
        self.stats.frames_delivered += 1;
        if frame.damage.is_empty() {
            self.stats.idle_delivered += 1;
        }
        a.pool.keep_last(&mut a.last, &frame);
        Ok(Some(frame))
    }

    /// An idle frame from the last pixels (the compositor is waiting for
    /// damage, so nothing changed).
    fn idle_frame(&mut self, now: Instant) -> Option<Frame> {
        let a = self.active.as_mut()?;
        let mut f = a.last.clone()?;
        f.damage.clear();
        f.timestamp = a.last_present.unwrap_or(f.timestamp);
        if a.kind == SourceKind::Window && a.region.is_none() {
            f.geometry = self.geometry.geometry_for(f.width, f.height).or(f.geometry);
        }
        f.sequence = a.sequence;
        a.sequence += 1;
        a.pacer.on_deliver(now);
        self.stats.frames_delivered += 1;
        self.stats.idle_delivered += 1;
        a.pool.keep_last(&mut a.last, &f);
        Some(f)
    }
}

impl CaptureSource for ExtImageCopyCapture {
    fn id(&self) -> &'static str {
        "ext-image-copy-capture"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            needs_user_consent_dialog: false,
            reports_damage: true,
            excludes_overlay: self
                .active
                .as_ref()
                .is_none_or(|a| a.kind == SourceKind::Window),
            lists_windows: true,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        let wl = self.wayland()?;
        if wl._list.is_none() {
            return Err(CaptureError::Unsupported(
                "the compositor offers no ext_foreign_toplevel_list_v1".into(),
            ));
        }
        wl.roundtrip()?;
        Ok(wl
            .state
            .toplevels
            .iter()
            .filter(|t| t.done && !t.closed && !t.identifier.is_empty())
            .map(|t| WindowInfo {
                handle: t.identifier.clone(),
                title: t.title.clone(),
                app_id: t.app_id.clone(),
            })
            .collect())
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        if max_fps > 0 {
            self.pacing.max_fps = max_fps;
        }
        self.stats = ExtCaptureStats::default();
        self.open_session(&target)?;
        self.ensure_buffer()
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        if self.active.is_none() {
            return Err(CaptureError::Backend("next_frame before start".into()));
        }
        let deadline = Instant::now() + timeout;
        loop {
            // Completed capture?
            let (stopped, completed) = {
                let wl = self.wl.as_ref();
                let st = wl.map(|w| &w.state);
                (
                    st.is_some_and(|s| s.session.stopped),
                    st.is_some_and(|s| s.frame.ready || s.frame.failed.is_some()),
                )
            };
            let pending = self.active.as_ref().is_some_and(|a| a.pending.is_some());
            if pending && completed {
                if let Some(f) = self.complete()? {
                    return Ok(Some(f));
                }
                continue;
            }
            if stopped {
                return Err(CaptureError::Stopped(
                    "the compositor stopped the capture session (window closed?)".into(),
                ));
            }
            let now = Instant::now();
            let (next_req, idle_at, constraints_ready) = {
                let a = self
                    .active
                    .as_ref()
                    .ok_or_else(|| CaptureError::Backend("capture stopped".into()))?;
                let ready = self.wl.as_ref().is_some_and(|w| w.state.session.done);
                (a.pacer.next_request_at(now), a.pacer.idle_due_at(), ready)
            };
            if pending {
                // The compositor is holding the capture until something
                // changes (sway). Hand out an idle frame when one is due.
                if idle_at.is_some_and(|t| now >= t)
                    && let Some(f) = self.idle_frame(now)
                {
                    return Ok(Some(f));
                }
            } else if constraints_ready && now >= next_req {
                self.request_capture(now)?;
                continue;
            }
            if now >= deadline {
                return Ok(None);
            }
            let mut wake = deadline;
            if !pending && constraints_ready {
                wake = wake.min(next_req);
            }
            if pending && let Some(t) = idle_at {
                wake = wake.min(t.max(now));
            }
            if let Some(wl) = self.wl.as_mut() {
                wl.wait(wake)?;
            }
        }
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(|a| a.kind)
    }

    fn stop(&mut self) {
        // No frames, no measuring: the geometry thread idles until the next start.
        self.geometry.pause();
        if let Some(a) = self.active.take() {
            a.destroy();
            if let Some(wl) = self.wl.as_mut() {
                let _ = wl.conn.flush();
                wl.state.frame = FrameState::default();
                wl.state.session = SessionState::default();
            }
        }
    }
}

impl Drop for ExtImageCopyCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---- event handling ----

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_buffer::WlBuffer,
    tsm::ExtForeignToplevelImageCaptureSourceManagerV1,
    osm::ExtOutputImageCaptureSourceManagerV1,
    src::ExtImageCaptureSourceV1,
    cm::ExtImageCopyCaptureManagerV1
);

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        s: &mut Self,
        o: &wl_output::WlOutput,
        e: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = e
            && let Some((_, n)) = s.outputs.iter_mut().find(|(x, _)| x == o)
        {
            *n = name;
        }
    }
}

impl Dispatch<el::ExtForeignToplevelListV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &el::ExtForeignToplevelListV1,
        e: el::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let el::Event::Toplevel { toplevel } = e {
            s.toplevels.push(Toplevel {
                handle: Some(toplevel),
                ..Toplevel::default()
            });
        }
    }
    event_created_child!(State, el::ExtForeignToplevelListV1, [
        el::EVT_TOPLEVEL_OPCODE => (eh::ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<eh::ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        s: &mut Self,
        h: &eh::ExtForeignToplevelHandleV1,
        e: eh::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(t) = s
            .toplevels
            .iter_mut()
            .find(|t| t.handle.as_ref() == Some(h))
        else {
            return;
        };
        match e {
            eh::Event::Identifier { identifier } => t.identifier = identifier,
            eh::Event::Title { title } => t.title = title,
            eh::Event::AppId { app_id } => t.app_id = app_id,
            eh::Event::Done => t.done = true,
            eh::Event::Closed => {
                t.closed = true;
                if let Some(h) = t.handle.take() {
                    h.destroy();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<cs::ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &cs::ExtImageCopyCaptureSessionV1,
        e: cs::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ss = &mut s.session;
        // A constraint event after `done` starts a new set.
        let mut constraint = || {
            if ss.done {
                ss.done = false;
                ss.shm_formats.clear();
                ss.dmabuf_formats = 0;
            }
        };
        match e {
            cs::Event::BufferSize { width, height } => {
                constraint();
                ss.buffer_size = Some((width, height));
            }
            cs::Event::ShmFormat { format } => {
                constraint();
                if let WEnum::Value(f) = format {
                    ss.shm_formats.push(f);
                }
            }
            cs::Event::DmabufDevice { .. } => constraint(),
            cs::Event::DmabufFormat { .. } => {
                constraint();
                ss.dmabuf_formats += 1;
            }
            cs::Event::Done => {
                ss.done = true;
                ss.generation += 1;
            }
            cs::Event::Stopped => ss.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<fr::ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &fr::ExtImageCopyCaptureFrameV1,
        e: fr::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let f = &mut s.frame;
        match e {
            fr::Event::Transform { transform } => f.transform = u32::from(transform),
            fr::Event::Damage {
                x,
                y,
                width,
                height,
            } => f.damage.push([x, y, width, height]),
            fr::Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let secs = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                f.present = Some(Duration::new(secs, tv_nsec.min(999_999_999)));
            }
            fr::Event::Ready => f.ready = true,
            fr::Event::Failed { reason } => f.failed = Some(reason),
            _ => {}
        }
    }
}

#[cfg(test)]
mod streak_tests {
    use super::*;
    use crate::linux::geometry::OutputInfo;

    #[test]
    fn scattered_failures_do_not_end_a_session() {
        let mut s = FailureStreak::default();
        // 200 failures, each followed by a completed frame.
        for _ in 0..200 {
            assert!(!s.fail());
            s.completed();
        }
    }

    #[test]
    fn failures_in_a_row_end_it() {
        let mut s = FailureStreak::default();
        for _ in 0..MAX_CONSECUTIVE_FAILURES {
            assert!(!s.fail());
        }
        assert!(s.fail());
    }

    #[test]
    fn a_moved_output_is_reread_and_a_vanished_one_is_not() {
        let out = |name: &str, x: f32| OutputInfo {
            name: name.into(),
            logical: Rect::new(x, 0.0, 1920.0, 1080.0),
            mode: (1920, 1080),
            scale: 1,
        };
        let outputs = [out("A", 0.0), out("B", 2560.0)];
        assert_eq!(
            reread_output("B", &outputs),
            Some(Rect::new(2560.0, 0.0, 1920.0, 1080.0))
        );
        assert_eq!(reread_output("C", &outputs), None);
    }

    /// Answers from a script, counting the polls.
    struct Script(
        Vec<Result<Vec<OutputInfo>, GeometryError>>,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    );
    impl OutputWatch for Script {
        fn poll(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0.remove(0)
        }
    }

    #[test]
    fn a_lost_output_tracker_is_dropped_not_retried_on_every_frame() {
        let moved = OutputInfo {
            name: "A".into(),
            logical: Rect::new(1920.0, 0.0, 1280.0, 720.0),
            mode: (2560, 1440),
            scale: 2,
        };
        let polls = std::sync::Arc::default();
        let script = Script(
            vec![
                Ok(vec![moved]),
                Err(GeometryError::Failed("wayland read: broken pipe".into())),
            ],
            std::sync::Arc::clone(&polls),
        );
        let mut o = WatchedOutput {
            name: "A".into(),
            rect: Rect::new(0.0, 0.0, 1920.0, 1080.0),
            read_at: Duration::from_secs(1),
            watch: Some(Box::new(script)),
        };
        // A change the compositor sent is applied and stamped.
        o.refresh(Duration::from_secs(2));
        assert_eq!(o.rect, Rect::new(1920.0, 0.0, 1280.0, 720.0));
        assert_eq!(o.read_at, Duration::from_secs(2));
        // A failure keeps the rectangle and its stamp, and drops the tracker:
        // later frames poll nothing (the script would panic if they did).
        for s in 3..100 {
            o.refresh(Duration::from_secs(s));
        }
        assert_eq!(o.rect, Rect::new(1920.0, 0.0, 1280.0, 720.0));
        assert_eq!(o.read_at, Duration::from_secs(2));
        assert_eq!(polls.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert!(o.watch.is_none());
    }
}
