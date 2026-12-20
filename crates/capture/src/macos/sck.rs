//! ScreenCaptureKit: an `SCStream` of one window (a desktop-independent
//! window filter: only that window, never what covers it) or of a display
//! (this app's windows left out), delivering BGRA frames at the target's
//! real pixel size to a dispatch queue of its own.
//!
//! The stream's output handler copies each complete frame into the slot
//! [`Shared`] keeps (a newer frame replaces one nobody took), and
//! [`SckCapture::next_frame`] takes it from there: the same pull model as the
//! other backends. Damage is exact, from comparing each frame with the last
//! one returned; frames with nothing new become idle frames from the pacer.
//!
//! Window geometry is polled from the window list every 50 ms while
//! `next_frame` waits (`cg::window`, a few hundred microseconds): a move, a
//! resize, a minimise, a restore or a change of display gives an idle frame
//! with the new geometry at once, and a new pixel size updates the stream's
//! configuration. Displays are read again each second.

use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use iwr_core::Rect;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::CFArray;
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCRunningApplication, SCShareableContent, SCStream,
    SCStreamConfiguration, SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput,
    SCStreamOutputType, SCWindow,
};
use serde::Serialize;

use super::cg;
use super::maths::{self, DisplayInfo};
use crate::clock::monotonic_now;
use crate::pacing::Pacer;
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, FrameData,
    FrameGeometry, FramePool, Pacing, PixelFormat, SourceKind, WindowInfo,
};

/// `kCVPixelFormatType_32BGRA`.
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
/// `SCStreamErrorUserDeclined`: Screen Recording is not allowed.
const USER_DECLINED: isize = -3801;
/// `SCFrameStatus`: complete, started (the first frame), idle, blank,
/// suspended, stopped. Only the first two carry a new picture.
const STATUS_COMPLETE: i64 = 0;
const STATUS_STARTED: i64 = 4;
/// How often the window's place is read while waiting.
const GEOMETRY_POLL: Duration = Duration::from_millis(50);
/// How often a display's place and scale are read again.
const DISPLAY_POLL: Duration = Duration::from_secs(1);
/// How long the asynchronous ScreenCaptureKit calls may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// The sentence for a missing Screen Recording permission.
pub const NO_PERMISSION: &str = "iwannaread may not record the screen: allow it in System Settings, \
Privacy & Security, Screen Recording, then start iwannaread again";

/// Holds an Objective-C object that is only touched in ways ScreenCaptureKit
/// allows from any thread (its streams, filters and configurations are not
/// tied to a thread or queue).
struct AnyThread<T>(T);
// SAFETY: see the type's comment; nothing here is main-thread-only AppKit.
unsafe impl<T> Send for AnyThread<T> {}

/// Counters for the probe and logs.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SckStats {
    pub frames_arrived: u64,
    pub frames_read: u64,
    pub frames_delivered: u64,
    pub idle_delivered: u64,
    pub unchanged: u64,
    pub status_skipped: u64,
    pub geometry_changes: u64,
    pub config_updates: u64,
    /// Display filters rebuilt to leave a new window of this process out.
    pub filter_updates: u64,
    pub clock_arrival: u64,
    /// The first frame's presentation time after `startCapture`, ms.
    pub first_present_ms: Option<f64>,
    /// When `start` began, ms on the monotonic clock.
    pub start_timestamp_ms: f64,
    pub width: u32,
    pub height: u32,
}

/// A frame the output handler copied, waiting for `next_frame`.
struct Raw {
    width: u32,
    height: u32,
    data: Vec<u8>,
    pts: Option<Duration>,
    arrived: Duration,
}

#[derive(Default)]
struct Slot {
    frame: Option<Raw>,
    /// A buffer to copy the next frame into (the one a newer frame replaced).
    spare: Vec<Vec<u8>>,
    stopped: Option<String>,
    arrived: u64,
    status_skipped: u64,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

struct OutputIvars {
    shared: Arc<Shared>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the ivars are Send
    // and Sync, and the methods below match the protocols' signatures.
    #[unsafe(super(NSObject))]
    #[name = "IwrSckStreamOutput"]
    #[ivars = OutputIvars]
    struct StreamOutput;

    unsafe impl NSObjectProtocol for StreamOutput {}

    unsafe impl SCStreamOutput for StreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(
            &self,
            _stream: &SCStream,
            sample: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind == SCStreamOutputType::Screen {
                take_sample(&self.ivars().shared, sample);
            }
        }
    }

    unsafe impl SCStreamDelegate for StreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            let shared = &self.ivars().shared;
            shared.lock().stopped = Some(describe(error));
            shared.ready.notify_all();
        }
    }
);

impl StreamOutput {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars { shared });
        // SAFETY: NSObject's init on a freshly allocated object.
        unsafe { msg_send![super(this), init] }
    }
}

fn describe(e: &NSError) -> String {
    format!("{} (code {})", e.localizedDescription(), e.code())
}

/// The frame's `SCFrameStatus`, when the sample says.
fn frame_status(sample: &CMSampleBuffer) -> Option<i64> {
    // SAFETY: reading the attachments array without creating it.
    let list = unsafe { sample.sample_attachments_array(false) }?;
    // SAFETY: CFArray and NSArray are toll-free bridged; the attachments are
    // CFDictionaries with CFString keys. `list` outlives the borrow.
    let list: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(std::ptr::from_ref::<CFArray>(&list).cast()) };
    let first = list.firstObject()?;
    // SAFETY: an extern static string constant of ScreenCaptureKit.
    let key = unsafe { SCStreamFrameInfoStatus };
    let n = first.objectForKey(key)?.downcast::<NSNumber>().ok()?;
    Some(n.as_i64())
}

/// Copy a complete BGRA frame into the slot. Runs on the stream's queue.
fn take_sample(shared: &Shared, sample: &CMSampleBuffer) {
    let arrived = monotonic_now();
    let status = frame_status(sample);
    if status.is_some_and(|s| s != STATUS_COMPLETE && s != STATUS_STARTED) {
        let mut slot = shared.lock();
        slot.arrived += 1;
        slot.status_skipped += 1;
        return;
    }
    // SAFETY: a valid sample buffer handed to the output handler.
    let Some(image) = (unsafe { sample.image_buffer() }) else {
        return;
    };
    // SAFETY: as above.
    let pts = unsafe { sample.presentation_time_stamp() };
    let pts = maths::cmtime(
        pts.value,
        pts.timescale,
        pts.flags.contains(CMTimeFlags::Valid),
    );
    if CVPixelBufferGetPixelFormatType(&image) != BGRA {
        return;
    }
    // SAFETY: lock for reading, read inside the lock, unlock with the same flags.
    unsafe {
        if CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return;
        }
    }
    let (w, h) = (
        CVPixelBufferGetWidth(&image),
        CVPixelBufferGetHeight(&image),
    );
    let stride = CVPixelBufferGetBytesPerRow(&image);
    let base = CVPixelBufferGetBaseAddress(&image)
        .cast::<u8>()
        .cast_const();
    let row = w * 4;
    let mut data = shared.lock().spare.pop().unwrap_or_default();
    data.clear();
    if !base.is_null() && stride >= row {
        data.reserve(row * h);
        for y in 0..h {
            // SAFETY: the locked buffer holds `h` rows of `stride` bytes.
            let src = unsafe { std::slice::from_raw_parts(base.add(y * stride), row) };
            data.extend_from_slice(src);
        }
    }
    // SAFETY: the lock taken above.
    unsafe { CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) };
    let mut slot = shared.lock();
    slot.arrived += 1;
    if data.len() != row * h || w == 0 || h == 0 {
        slot.spare.push(data);
        return;
    }
    let raw = Raw {
        width: w as u32,
        height: h as u32,
        data,
        pts,
        arrived,
    };
    if let Some(old) = slot.frame.replace(raw)
        && slot.spare.len() < 2
    {
        slot.spare.push(old.data);
    }
    drop(slot);
    shared.ready.notify_all();
}

/// The error for a missing Screen Recording permission: the plain sentence.
fn not_allowed() -> CaptureError {
    CaptureError::NotAllowed(NO_PERMISSION.into())
}

/// How a display capture leaves this process's windows (the overlay,
/// Settings) out. `sharingType = .none` is not a promise:
/// ScreenCaptureKit is reported to record such windows on macOS 15 and later
/// (macOS 26.6 did not in our run).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Exclusion {
    /// The filter excludes this app, so its later windows too.
    App,
    /// This app is not in the shareable content's applications: the filter
    /// excludes these windows of it (sorted window numbers), rebuilt when the
    /// app has another. Best effort, never claimed: a short-lived window of
    /// ours can be in a frame before the rebuild.
    Windows(Vec<u32>),
    /// A window capture: one window, nothing of ours.
    OneWindow,
}

/// A display filter leaving this process out: the app when ScreenCaptureKit
/// lists it, else each of its windows.
fn display_filter(
    content: &SCShareableContent,
    display: &SCDisplay,
    own_pid: i32,
) -> (Retained<SCContentFilter>, Exclusion) {
    let alloc = SCContentFilter::alloc();
    // SAFETY: plain getters on the content ScreenCaptureKit returned.
    let own: Vec<Retained<SCRunningApplication>> = unsafe {
        content
            .applications()
            .iter()
            .filter(|a| a.processID() == own_pid)
            .collect()
    };
    if !own.is_empty() {
        let apps = NSArray::from_retained_slice(&own);
        let none = NSArray::<SCWindow>::new();
        // SAFETY: a display and applications from the shareable content.
        let f = unsafe {
            SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                alloc, display, &apps, &none,
            )
        };
        return (f, Exclusion::App);
    }
    // SAFETY: plain getters on the content ScreenCaptureKit returned.
    let windows: Vec<Retained<SCWindow>> = unsafe {
        content
            .windows()
            .iter()
            .filter(|w| {
                w.owningApplication()
                    .is_some_and(|a| a.processID() == own_pid)
            })
            .collect()
    };
    // SAFETY: getters on the windows above.
    let mut numbers: Vec<u32> = windows.iter().map(|w| unsafe { w.windowID() }).collect();
    numbers.sort_unstable();
    let list = NSArray::from_retained_slice(&windows);
    // SAFETY: a display and windows from the shareable content.
    let f = unsafe { SCContentFilter::initWithDisplay_excludingWindows(alloc, display, &list) };
    (f, Exclusion::Windows(numbers))
}

/// This process's windows on screen now (any layer), sorted.
fn own_windows(own_pid: i32) -> Vec<u32> {
    let mut v: Vec<u32> = cg::on_screen_windows()
        .into_iter()
        .filter(|w| w.pid == own_pid)
        .map(|w| w.number)
        .collect();
    v.sort_unstable();
    v
}

/// What ScreenCaptureKit can capture now (windows on screen or not, desktop
/// elements left out). Fails with [`CaptureError::NotAllowed`] when
/// Screen Recording is not allowed.
fn shareable_content() -> Result<Retained<SCShareableContent>, CaptureError> {
    let (tx, rx) =
        mpsc::channel::<Result<AnyThread<Retained<SCShareableContent>>, (isize, String)>>();
    let block = block2::RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: the completion handler's arguments, either may be nil.
            let answer = match unsafe { (Retained::retain(content), Retained::retain(error)) } {
                (Some(c), _) => Ok(AnyThread(c)),
                (None, Some(e)) => Err((e.code(), describe(&e))),
                (None, None) => Err((0, "no content and no error".into())),
            };
            let _ = tx.send(answer);
        },
    );
    // SAFETY: a valid completion block that outlives the call (it is copied).
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &block,
        );
    }
    match rx.recv_timeout(CALL_TIMEOUT) {
        Ok(Ok(c)) => Ok(c.0),
        Ok(Err((code, e))) if code == USER_DECLINED || !cg::screen_recording_allowed() => {
            tracing::warn!(code, error = %e, "{NO_PERMISSION}");
            Err(not_allowed())
        }
        Ok(Err((_, e))) => Err(CaptureError::Backend(format!("ScreenCaptureKit: {e}"))),
        Err(_) => Err(CaptureError::Backend(
            "ScreenCaptureKit did not list the shareable content in time".into(),
        )),
    }
}

/// Run an asynchronous stream call and wait for its completion handler.
fn wait_for(call: impl FnOnce(&block2::DynBlock<dyn Fn(*mut NSError)>)) -> Result<(), String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let block = block2::RcBlock::new(move |error: *mut NSError| {
        // SAFETY: the completion handler's error, nil on success.
        let r = match unsafe { Retained::retain(error) } {
            None => Ok(()),
            Some(e) => Err(describe(&e)),
        };
        let _ = tx.send(r);
    });
    call(&block);
    rx.recv_timeout(CALL_TIMEOUT)
        .unwrap_or_else(|_| Err("ScreenCaptureKit did not answer in time".into()))
}

/// What is captured.
#[derive(Debug, Clone)]
enum Target {
    Window {
        number: u32,
        /// Global points; `None` while minimised or off screen.
        rect: Option<Rect>,
        scale: f32,
        display: Option<DisplayInfo>,
    },
    Display(DisplayInfo),
}

struct Active {
    stream: AnyThread<Retained<SCStream>>,
    config: AnyThread<Retained<SCStreamConfiguration>>,
    _output: AnyThread<Retained<StreamOutput>>,
    _queue: AnyThread<dispatch2::DispatchRetained<dispatch2::DispatchQueue>>,
    shared: Arc<Shared>,
    target: Target,
    /// The size the stream was last asked for, pixels.
    size: (u32, u32),
    started: Duration,
    next_poll: Instant,
    /// How a display capture leaves this process out.
    exclusion: Exclusion,
    /// Paces filter rebuilds on the per-window fallback.
    limiter: maths::RebuildLimiter,
    /// Frames presented before this (the last filter change) are dropped.
    fresh_after: Duration,
}

/// The ScreenCaptureKit capture backend (see the module docs).
pub struct SckCapture {
    pacing: Pacing,
    active: Option<Active>,
    pacer: Pacer,
    last: Option<Frame>,
    frames: FramePool,
    sequence: u64,
    stats: SckStats,
}

impl Default for SckCapture {
    fn default() -> Self {
        Self::with_pacing(Pacing::default())
    }
}

/// The window's place and its display, read now (no place while it is off
/// screen); `None` once it is closed.
fn read_window(number: u32) -> Option<(Option<Rect>, f32, Option<DisplayInfo>)> {
    let w = match cg::window(number) {
        maths::WindowState::OnScreen(w) => w,
        maths::WindowState::Away => return Some((None, 1.0, None)),
        maths::WindowState::Closed => return None,
    };
    let displays = cg::displays();
    let d = maths::display_for(&displays, &w.bounds).cloned();
    let scale = d.as_ref().map_or(1.0, DisplayInfo::scale);
    Some((Some(w.bounds), scale, d))
}

impl SckCapture {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_pacing(pacing: Pacing) -> Self {
        Self {
            pacing,
            active: None,
            pacer: Pacer::new(pacing),
            last: None,
            frames: FramePool::default(),
            sequence: 0,
            stats: SckStats::default(),
        }
    }

    pub fn stats(&self) -> SckStats {
        let mut s = self.stats.clone();
        if let Some(a) = &self.active {
            let slot = a.shared.lock();
            s.frames_arrived = slot.arrived;
            s.status_skipped = slot.status_skipped;
        }
        s
    }

    fn open(&mut self, target: &CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        let content = shareable_content()?;
        let own_pid = std::process::id() as i32;
        let alloc = SCContentFilter::alloc();
        // A window capture shows one window, so nothing of ours.
        let mut excludes = Exclusion::OneWindow;
        let (filter, target) = match target {
            CaptureTarget::Window { handle } | CaptureTarget::WindowRegion { handle, .. } => {
                let number = maths::parse_handle(handle)
                    .ok_or_else(|| CaptureError::TargetNotFound(handle.clone()))?;
                // SAFETY: plain getters on the content ScreenCaptureKit returned.
                let window: Option<Retained<SCWindow>> =
                    unsafe { content.windows().iter().find(|w| w.windowID() == number) };
                let window = window.ok_or_else(|| CaptureError::TargetNotFound(handle.clone()))?;
                let (rect, scale, display) = read_window(number)
                    .ok_or_else(|| CaptureError::TargetNotFound(handle.clone()))?;
                // SAFETY: a window from the shareable content.
                let f =
                    unsafe { SCContentFilter::initWithDesktopIndependentWindow(alloc, &window) };
                (
                    f,
                    Target::Window {
                        number,
                        rect,
                        scale,
                        display,
                    },
                )
            }
            CaptureTarget::Output { name } => {
                let displays = cg::displays();
                let info = maths::find_display(&displays, name)
                    .cloned()
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("display {name:?}")))?;
                // SAFETY: plain getters on the content ScreenCaptureKit returned.
                let display: Option<Retained<SCDisplay>> =
                    unsafe { content.displays().iter().find(|d| d.displayID() == info.id) };
                let display = display
                    .ok_or_else(|| CaptureError::TargetNotFound(format!("display {name:?}")))?;
                let (f, exclusion) = display_filter(&content, &display, own_pid);
                if matches!(exclusion, Exclusion::Windows(_)) {
                    tracing::warn!(
                        "ScreenCaptureKit does not list iwannaread, so this display capture leaves \
                         out only the windows it knows of: the overlay may be read"
                    );
                }
                excludes = exclusion;
                (f, Target::Display(info))
            }
            CaptureTarget::Picked { .. } | CaptureTarget::Device { .. } => {
                return Err(CaptureError::Unsupported(
                    "ScreenCaptureKit captures a window or a display".into(),
                ));
            }
        };
        let size = match &target {
            Target::Window { rect, scale, .. } => {
                maths::pixel_size(&rect.unwrap_or(Rect::new(0.0, 0.0, 64.0, 64.0)), *scale)
            }
            Target::Display(d) => (d.pixel_width.max(1), d.pixel_height.max(1)),
        };
        // SAFETY: a new configuration, set before the stream starts.
        let config = unsafe {
            let c = SCStreamConfiguration::new();
            c.setWidth(size.0 as usize);
            c.setHeight(size.1 as usize);
            c.setPixelFormat(BGRA);
            c.setShowsCursor(false);
            c.setScalesToFit(false);
            c.setQueueDepth(3);
            c.setColorSpaceName(kCGColorSpaceSRGB);
            c.setIgnoreShadowsSingleWindow(true);
            let (value, timescale) = maths::frame_interval(max_fps);
            c.setMinimumFrameInterval(CMTime {
                value,
                timescale,
                flags: CMTimeFlags::Valid,
                epoch: 0,
            });
            c
        };
        let shared = Arc::new(Shared::default());
        let output = StreamOutput::new(shared.clone());
        let queue = dispatch2::DispatchQueue::new("iwannaread.capture", None);
        // SAFETY: filter, configuration and delegate are valid; the stream
        // keeps the delegate weakly, and `Active` keeps it alive.
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            )
        };
        // SAFETY: the output and its queue live as long as the stream (`Active`).
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
        }
        .map_err(|e| CaptureError::Backend(format!("ScreenCaptureKit: {}", describe(&e))))?;
        let started = monotonic_now();
        // SAFETY: a configured stream; the block outlives the call.
        wait_for(|b| unsafe { stream.startCaptureWithCompletionHandler(Some(b)) }).map_err(
            |e| {
                if cg::screen_recording_allowed() {
                    CaptureError::Backend(format!("ScreenCaptureKit did not start: {e}"))
                } else {
                    tracing::warn!(error = %e, "{NO_PERMISSION}");
                    not_allowed()
                }
            },
        )?;
        self.stats = SckStats {
            start_timestamp_ms: started.as_secs_f64() * 1000.0,
            width: size.0,
            height: size.1,
            ..SckStats::default()
        };
        self.pacer = Pacer::new(self.pacing);
        self.last = None;
        self.sequence = 0;
        self.active = Some(Active {
            stream: AnyThread(stream),
            config: AnyThread(config),
            _output: AnyThread(output),
            _queue: AnyThread(queue),
            shared,
            target,
            size,
            started,
            next_poll: Instant::now() + GEOMETRY_POLL,
            exclusion: excludes,
            fresh_after: Duration::ZERO,
            limiter: maths::RebuildLimiter::new(maths::REBUILD_GAP),
        });
        Ok(())
    }

    fn kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(|a| match a.target {
            Target::Window { .. } => SourceKind::Window,
            Target::Display(_) => SourceKind::Output,
        })
    }

    /// The geometry of a frame of `w`x`h` pixels, now.
    fn geometry(target: &Target, w: u32, h: u32) -> Option<FrameGeometry> {
        match target {
            Target::Window {
                rect: Some(r),
                scale,
                display,
                ..
            } => Some(maths::window_frame_geometry(
                r,
                *scale,
                w,
                h,
                display.as_ref(),
                "quartz",
            )),
            Target::Window { rect: None, .. } => None,
            Target::Display(d) => Some(maths::display_frame_geometry(d, w, h)),
        }
    }

    /// Read where the target is now. True when its geometry changed; asks
    /// the stream for a new pixel size when that changed.
    fn poll(&mut self) -> Result<bool, CaptureError> {
        let Some(a) = self.active.as_mut() else {
            return Ok(false);
        };
        let (changed, want) = match &mut a.target {
            Target::Window {
                number,
                rect,
                scale,
                display,
            } => {
                let (r, s, d) = read_window(*number)
                    .ok_or_else(|| CaptureError::Stopped("the window closed".into()))?;
                let changed = r != *rect || s != *scale || d != *display;
                (*rect, *scale, *display) = (r, s, d);
                (changed, r.map(|r| maths::pixel_size(&r, s)))
            }
            Target::Display(info) => {
                let displays = cg::displays();
                let now = maths::find_display(&displays, &info.name())
                    .cloned()
                    .ok_or_else(|| CaptureError::Stopped("the display went away".into()))?;
                let changed = now != *info;
                *info = now;
                (
                    changed,
                    Some((info.pixel_width.max(1), info.pixel_height.max(1))),
                )
            }
        };
        if let Some(size) = want
            && size != a.size
        {
            a.size = size;
            let config = &a.config.0;
            let stream = &a.stream.0;
            // SAFETY: setters on the stream's own configuration, then the
            // documented way to apply it to a running stream.
            unsafe {
                config.setWidth(size.0 as usize);
                config.setHeight(size.1 as usize);
                stream.updateConfiguration_completionHandler(config, None);
            }
            self.stats.config_updates += 1;
        }
        if changed {
            self.stats.geometry_changes += 1;
        }
        Ok(changed)
    }

    /// On the per-window fallback, before a display frame is handed on: when
    /// this process has a window the filter doesn't leave out, rebuild the
    /// filter (at most once per `maths::REBUILD_GAP`) and drop the frames
    /// presented before it. Best effort only: the window list is read when the
    /// frame is taken, not when it was drawn, so a short-lived window of ours
    /// can still be in a frame, and `excludes_overlays()` stays false on this
    /// path. `true` when the filter was rebuilt.
    fn keep_own_windows_out(a: &mut Active) -> bool {
        let Exclusion::Windows(excluded) = &a.exclusion else {
            return false;
        };
        let Target::Display(info) = &a.target else {
            return false;
        };
        let own_pid = std::process::id() as i32;
        let now = own_windows(own_pid);
        if now.iter().all(|w| excluded.binary_search(w).is_ok())
            || !a.limiter.allow(monotonic_now())
        {
            return false;
        }
        let rebuilt = shareable_content().ok().and_then(|content| {
            // SAFETY: plain getters on the content ScreenCaptureKit returned.
            let display: Option<Retained<SCDisplay>> =
                unsafe { content.displays().iter().find(|d| d.displayID() == info.id) };
            let display = display?;
            let (filter, exclusion) = display_filter(&content, &display, own_pid);
            let stream = &a.stream.0;
            // SAFETY: a filter for the stream's own display; the block
            // outlives the call.
            wait_for(|b| unsafe { stream.updateContentFilter_completionHandler(&filter, Some(b)) })
                .map_err(|e| tracing::debug!(error = %e, "ScreenCaptureKit filter update"))
                .ok()
                .map(|()| exclusion)
        });
        let Some(e) = rebuilt else {
            return false;
        };
        a.fresh_after = monotonic_now();
        a.exclusion = e;
        true
    }

    fn deliver(&mut self, mut f: Frame, now: Instant) -> Frame {
        f.sequence = self.sequence;
        self.sequence += 1;
        self.pacer.on_deliver(now);
        self.stats.frames_delivered += 1;
        if f.damage.is_empty() {
            self.stats.idle_delivered += 1;
        }
        self.frames.keep_last(&mut self.last, &f);
        f
    }

    /// The last picture again, with nothing changed and today's geometry.
    fn idle_frame(&mut self, now: Instant) -> Option<Frame> {
        let target = self.active.as_ref()?.target.clone();
        let mut f = self.last.clone()?;
        f.damage.clear();
        f.geometry = Self::geometry(&target, f.width, f.height);
        Some(self.deliver(f, now))
    }

    fn process(&mut self, raw: Raw, now: Instant) -> Option<Frame> {
        let a = self.active.as_ref()?;
        let (w, h) = (raw.width, raw.height);
        self.stats.frames_read += 1;
        let damage: Vec<Rect> = match &self.last {
            Some(l) if l.width == w && l.height == h => {
                crate::windows_maths::changed_rect(&l.data, &raw.data, w, h, w * 4)
                    .into_iter()
                    .collect()
            }
            _ => vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
        };
        if !self.pacer.should_deliver(now, !damage.is_empty()) {
            self.stats.unchanged += 1;
            self.frames.give_vec(raw.data);
            return None;
        }
        let timestamp = maths::frame_time(raw.pts, a.started, raw.arrived);
        if raw.pts != Some(timestamp) {
            self.stats.clock_arrival += 1;
        }
        if self.stats.first_present_ms.is_none() {
            self.stats.first_present_ms =
                Some(timestamp.as_secs_f64() * 1000.0 - self.stats.start_timestamp_ms);
        }
        let f = Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgrx8,
            data: FrameData::from(raw.data),
            damage,
            damage_exact: true,
            timestamp,
            sequence: 0,
            source: self.kind().unwrap_or(SourceKind::Window),
            geometry: Self::geometry(&a.target, w, h),
        };
        Some(self.deliver(f, now))
    }
}

impl CaptureSource for SckCapture {
    fn id(&self) -> &'static str {
        "screencapturekit"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: true,
            // macOS asks once for Screen Recording, then remembers.
            needs_user_consent_dialog: false,
            reports_damage: true,
            // A window capture shows one window; a display capture leaves this
            // process out of its filter (`excludes_overlays` says when it can't).
            excludes_overlay: true,
            lists_windows: true,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Ok(super::list_windows())
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        if max_fps > 0 {
            self.pacing.max_fps = max_fps;
        }
        self.open(&target, self.pacing.max_fps)
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            let a = self
                .active
                .as_mut()
                .ok_or_else(|| CaptureError::Backend("next_frame before start".into()))?;
            if now >= a.next_poll {
                a.next_poll = now
                    + match a.target {
                        Target::Window { .. } => GEOMETRY_POLL,
                        Target::Display(_) => DISPLAY_POLL,
                    };
                if self.poll()?
                    && let Some(f) = self.idle_frame(now)
                {
                    return Ok(Some(f));
                }
            }
            let Some(a) = self.active.as_ref() else {
                return Ok(None);
            };
            let shared = a.shared.clone();
            let wake = a
                .next_poll
                .min(deadline)
                .min(self.pacer.idle_due_at().unwrap_or(deadline));
            let mut slot = shared.lock();
            if slot.frame.is_none() && slot.stopped.is_none() {
                let wait = wake.saturating_duration_since(Instant::now());
                slot = shared
                    .ready
                    .wait_timeout(slot, wait)
                    .map(|(g, _)| g)
                    .unwrap_or_else(|p| p.into_inner().0);
            }
            if let Some(e) = slot.stopped.clone() {
                return Err(CaptureError::Stopped(e));
            }
            let raw = slot.frame.take();
            drop(slot);
            let now = Instant::now();
            if let Some(raw) = raw {
                if let Some(a) = self.active.as_mut()
                    && Self::keep_own_windows_out(a)
                {
                    self.stats.filter_updates += 1;
                }
                // Composed before the current filter: it may show our windows.
                if let Some(a) = self.active.as_ref()
                    && raw.pts.unwrap_or(raw.arrived) < a.fresh_after
                {
                    drop(raw);
                    continue;
                }
                if let Some(f) = self.process(raw, now) {
                    return Ok(Some(f));
                }
                continue;
            }
            if self.pacer.idle_due(now)
                && let Some(f) = self.idle_frame(now)
            {
                return Ok(Some(f));
            }
            if now >= deadline {
                return Ok(None);
            }
        }
    }

    fn stop(&mut self) {
        if let Some(a) = self.active.take() {
            let stream = &a.stream.0;
            // SAFETY: stopping a started stream; the wait keeps the output
            // alive until ScreenCaptureKit has let go of it.
            let r = wait_for(|b| unsafe { stream.stopCaptureWithCompletionHandler(Some(b)) });
            if let Err(e) = r {
                tracing::debug!(error = %e, "ScreenCaptureKit stop");
            }
        }
        if let Some(l) = self.last.take() {
            self.frames.recycle(l.data);
        }
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.kind()
    }

    fn excludes_overlays(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| matches!(a.exclusion, Exclusion::OneWindow | Exclusion::App))
    }
}

impl Drop for SckCapture {
    fn drop(&mut self) {
        self.stop();
    }
}
