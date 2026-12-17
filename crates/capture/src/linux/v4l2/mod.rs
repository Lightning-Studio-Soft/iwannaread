//! Capture cards and other V4L2 capture devices: a console's HDMI through a
//! USB capture card (UVC), read like any other [`CaptureSource`].
//!
//! - **Discovery** reads sysfs only ([`list_devices`]); nothing is opened
//!   until [`CaptureSource::start`], and then only the chosen node.
//! - **Format**: see [`negotiate`]; raw NV12/YUYV/UYVY at the best 1080p
//!   rate, else MJPEG. Colour: BT.709 (BT.601 below 720 lines or when the
//!   driver says so), limited range unless the driver reports full range
//!   (see [`crate::yuv`]). [`V4l2Options::color`] overrides both.
//! - **Streaming**: memory-mapped buffers, dequeued on a thread of their own
//!   as fast as the device delivers. The thread copies the newest buffer
//!   into a one-frame slot, so the caller always gets the latest picture
//!   and the driver never runs out of buffers.
//! - **Change and pacing**: capture cards report no damage, and MJPEG
//!   re-encodes every frame, so no two frames are equal. [`next_frame`]
//!   looks at the newest frame as soon as it arrives, at most `max_fps`
//!   times a second by the frames' own timestamps (frames closer than
//!   1/max_fps less half a device frame interval are skipped unseen),
//!   compares its [`Signature`] (cell means of the luma) with the last frame
//!   it returned, and returns it only when a cell moved by more than
//!   [`ChangeConfig::threshold`], with whole-frame damage and
//!   `damage_exact: false`. Idle frames follow [`Pacing`].
//! - **Time**: frames carry the V4L2 buffer timestamp (`CLOCK_MONOTONIC`
//!   for UVC and v4l2loopback), normalised like every backend's.
//!
//! [`next_frame`]: CaptureSource::next_frame

pub mod device;
pub mod negotiate;
pub mod sys;
pub mod sysfs;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use iwr_core::Rect;

use crate::change::{ChangeConfig, Signature};
use crate::clock::{self, ClockSource};
use crate::frame::FramePool;
use crate::pacing::Pacer;
use crate::yuv::{self, YuvMatrix, YuvRange, YuvToRgb};
use crate::{
    CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, Pacing, PixelFormat,
    SourceKind, WindowInfo,
};

pub use device::{Caps, Device, FormatDesc, FrameIntervals, FrameSizes, Interval, MmapCapture};
pub use negotiate::{FormatChoice, FormatOffer, Preferences, choose_format};
pub use sysfs::{
    UsbInfo, V4l2DeviceInfo, list_devices, list_devices_in, resolve_device, resolve_in,
};

/// The colour override lives with the YUV conversion, which every capture-card
/// backend shares; `V4l2Options` and `Negotiated` stay here: they carry V4L2's
/// own fields (driver colorimetry, buffer counts, fourcc negotiation).
pub use crate::yuv::ColorOverride;

/// Settings for a capture-card session.
#[derive(Debug, Clone, PartialEq)]
pub struct V4l2Options {
    /// How often the newest frame is examined (`max_fps`) and when idle
    /// frames are due.
    pub pacing: Pacing,
    /// Format preferences: size, device frame-rate cap, the raw-vs-MJPEG
    /// threshold, an optional forced format.
    pub prefs: Preferences,
    pub color: ColorOverride,
    pub change: ChangeConfig,
    /// Buffers to ask the driver for.
    pub buffers: u32,
    /// Deliver every new frame (up to the pacing's rate), not only those
    /// [`ChangeConfig`] calls changed: a live picture of the card. Frames
    /// whose MJPEG bytes are identical are still skipped. With the change
    /// check alone, a game's idle animation stayed under its threshold and
    /// the real-card PC's mirror got 4 frames a second.
    pub every_frame: bool,
}

impl Default for V4l2Options {
    fn default() -> Self {
        Self {
            pacing: Pacing::default(),
            prefs: Preferences::default(),
            color: ColorOverride::default(),
            change: ChangeConfig::default(),
            buffers: 4,
            every_frame: false,
        }
    }
}

/// The format in use, and how its colours are read.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Negotiated {
    pub fourcc: String,
    pub width: u32,
    pub height: u32,
    pub bytesperline: u32,
    pub sizeimage: u32,
    /// Frames per second the driver reports (`G_PARM`), when it does.
    pub fps: Option<f64>,
    pub interval: Option<Interval>,
    /// The driver's colorimetry fields (`v4l2_pix_format`).
    pub colorspace: u32,
    pub ycbcr_enc: u32,
    pub quantization: u32,
    pub xfer_func: u32,
    /// What the conversion uses (`None` for MJPEG: the JPEG decoder converts).
    pub matrix: Option<YuvMatrix>,
    pub range: Option<YuvRange>,
    pub choice: FormatChoice,
}

/// Everything a device offers, for probes and pickers (opens the device).
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceFormats {
    pub caps: Caps,
    pub capabilities: Vec<&'static str>,
    pub formats: Vec<FormatDesc>,
    pub offers: Vec<FormatOffer>,
    pub current: Option<CurrentFormat>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CurrentFormat {
    pub fourcc: String,
    pub width: u32,
    pub height: u32,
    pub colorspace: u32,
    pub ycbcr_enc: u32,
    pub quantization: u32,
}

/// Counters and timings, for logs, probes and tests.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct V4l2Stats {
    pub device: Option<String>,
    pub info: Option<V4l2DeviceInfo>,
    pub caps: Option<Caps>,
    pub negotiated: Option<Negotiated>,
    pub buffers: usize,
    /// Buffers dequeued by the capture thread.
    pub dequeued: u64,
    /// ... flagged `V4L2_BUF_FLAG_ERROR` or empty, and skipped.
    pub dequeued_bad: u64,
    /// Frames replaced in the slot before anyone looked at them.
    pub overwritten: u64,
    /// Gaps in the driver's sequence numbers (frames the driver dropped).
    pub sequence_gaps: u64,
    /// Frames skipped unseen by the rate cap (`max_fps` below the device rate).
    pub rate_skipped: u64,
    /// Frames `next_frame` looked at.
    pub examined: u64,
    /// ... judged unchanged and dropped.
    pub unchanged: u64,
    /// Frames returned (changed and idle).
    pub delivered: u64,
    pub idle_delivered: u64,
    pub decode_errors: u64,
    pub last_decode_error: Option<String>,
    /// Timestamp flags seen (`monotonic`, `copy`, `unknown`) and the clock
    /// they normalised to.
    pub timestamp_flags: Vec<String>,
    pub clock_monotonic: u64,
    pub clock_realtime: u64,
    pub clock_arrival: u64,
    /// Largest cell-mean delta of an examined frame judged unchanged (the
    /// noise floor seen), and the smallest of one judged changed.
    pub max_unchanged_delta: u8,
    pub min_changed_delta: Option<u8>,
    /// How many examined frames had each largest cell-mean delta (0–255),
    /// relative to the last returned frame.
    pub delta_histogram: Vec<u64>,
    /// Milliseconds per frame: luma signature, colour conversion (raw), JPEG
    /// decode (MJPEG, which includes the conversion). Last 4096 each.
    pub signature_ms: Vec<f32>,
    pub convert_ms: Vec<f32>,
    pub decode_ms: Vec<f32>,
    /// Frame arrival (dequeue) minus the buffer timestamp, ms (last 4096).
    pub dequeue_lag_ms: Vec<f32>,
    /// Time an examined frame waited in the slot after it was dequeued, ms
    /// (the caller was busy, or had not asked yet). Last 4096.
    pub wait_ms: Vec<f32>,
    pub error: Option<String>,
}

const KEEP: usize = 4096;

/// Per-frame timings in ms, the newest `KEEP` of each.
#[derive(Default)]
struct Timings {
    signature: VecDeque<f32>,
    convert: VecDeque<f32>,
    decode: VecDeque<f32>,
    wait: VecDeque<f32>,
}

fn push_capped(v: &mut VecDeque<f32>, x: f32) {
    if v.len() >= KEEP {
        v.pop_front();
    }
    v.push_back(x);
}

/// A buffer copied out of the device by the capture thread.
struct RawFrame {
    data: Vec<u8>,
    timestamp: Duration,
    clock: ClockSource,
    flags: u32,
    /// When the capture thread had it (for the slot-wait statistic).
    arrived: Instant,
}

#[derive(Default)]
struct Slot {
    frame: Option<RawFrame>,
    spare: Vec<Vec<u8>>,
    ended: Option<String>,
    dequeued: u64,
    bad: u64,
    overwritten: u64,
    gaps: u64,
    flags_seen: Vec<String>,
    lag_ms: VecDeque<f32>,
}

struct Shared {
    slot: Mutex<Slot>,
    cond: Condvar,
    quit: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn flag_name(flags: u32) -> String {
    let ts = match flags & sys::BUF_FLAG_TIMESTAMP_MASK {
        sys::BUF_FLAG_TIMESTAMP_MONOTONIC => "monotonic",
        sys::BUF_FLAG_TIMESTAMP_COPY => "copy",
        sys::BUF_FLAG_TIMESTAMP_UNKNOWN => "unknown",
        _ => "other",
    };
    let src = if flags & sys::BUF_FLAG_TSTAMP_SRC_MASK == sys::BUF_FLAG_TSTAMP_SRC_SOE {
        "soe"
    } else {
        "eof"
    };
    format!("{ts}/{src}")
}

/// Why the capture thread ended, for the user.
fn ended_message(e: &std::io::Error) -> String {
    if e.raw_os_error() == Some(libc::ENODEV) {
        format!("the capture device went away ({e})")
    } else {
        e.to_string()
    }
}

/// The capture thread: dequeue as fast as the device delivers, keep the
/// newest frame.
fn capture_thread(mut stream: MmapCapture, shared: Arc<Shared>) {
    let mut last_seq: Option<u32> = None;
    while !shared.quit.load(Ordering::Relaxed) {
        let r = stream.next(Duration::from_millis(100), |data, info| {
            let mono_now = clock::monotonic_now();
            let real_now = clock::realtime_now();
            let bad = info.flags & sys::BUF_FLAG_ERROR != 0 || data.is_empty();
            let raw = (!bad).then(|| {
                // A spare buffer only once a good frame is here: a timeout or a bad
                // buffer must not take one and drop it.
                let mut buf = shared.lock().spare.pop().unwrap_or_default();
                buf.clear();
                buf.extend_from_slice(data);
                let ts = (!info.timestamp.is_zero()).then_some(info.timestamp);
                let (timestamp, clock) = clock::normalise(ts, mono_now, real_now);
                RawFrame {
                    data: buf,
                    timestamp,
                    clock,
                    flags: info.flags,
                    arrived: Instant::now(),
                }
            });
            (raw, info.sequence, mono_now)
        });
        match r {
            Ok(Some((raw, seq, mono_now))) => {
                let mut s = shared.lock();
                s.dequeued += 1;
                if let Some(prev) = last_seq
                    && seq > prev.wrapping_add(1)
                {
                    s.gaps += u64::from(seq - prev - 1);
                }
                last_seq = Some(seq);
                let Some(raw) = raw else {
                    s.bad += 1;
                    continue;
                };
                let name = flag_name(raw.flags);
                if !s.flags_seen.contains(&name) {
                    s.flags_seen.push(name);
                }
                let lag = mono_now.saturating_sub(raw.timestamp).as_secs_f32() * 1000.0;
                push_capped(&mut s.lag_ms, lag);
                if let Some(old) = s.frame.replace(raw) {
                    s.overwritten += 1;
                    s.spare.push(old.data);
                }
                shared.cond.notify_all();
            }
            Ok(None) => {}
            Err(e) => {
                let mut s = shared.lock();
                s.ended = Some(ended_message(&e));
                shared.cond.notify_all();
                return;
            }
        }
    }
}

struct Active {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    neg: Negotiated,
    fourcc: u32,
    conv: Option<YuvToRgb>,
    /// Idle-frame timing (the rate cap uses frame timestamps, see `spacing`).
    pacer: Pacer,
    /// Least time between the timestamps of two examined frames: 1/max_fps
    /// less half a device frame interval, so a 60 fps device read at
    /// max_fps 60 has every frame examined as it arrives, and at 30 every
    /// second one, never waiting for a timer in between.
    spacing: Duration,
    last_examined: Option<Duration>,
    last: Option<Frame>,
    last_sig: Option<Signature>,
    /// The previous examined MJPEG frame's bytes (identical bytes need no decode).
    last_jpeg: Vec<u8>,
    sequence: u64,
    /// Decoded BGRA scratch, reused.
    scratch: Vec<u8>,
    /// Buffers of frames nobody holds any more (the consumer drops frames
    /// as it goes; `last` shares pixels with the frame it returned).
    pool: FramePool,
}

impl Active {
    /// A BGRA buffer for the next conversion: the scratch left by a skipped
    /// frame, else one from the pool.
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        if self.scratch.capacity() > 0 {
            std::mem::take(&mut self.scratch)
        } else {
            self.pool.take(len)
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A capture card (or any V4L2 video capture node). See the module docs.
pub struct V4l2Source {
    options: V4l2Options,
    active: Option<Active>,
    stats: V4l2Stats,
    /// The last `KEEP` timings, kept as ring buffers; [`stats`](Self::stats)
    /// copies them into the public `Vec`s.
    timings: Timings,
}

impl Default for V4l2Source {
    fn default() -> Self {
        Self::new()
    }
}

/// The matrix and range for a raw format, from the driver's colorimetry
/// and the frame height, unless overridden.
pub fn colour_for(pix: &sys::v4l2_pix_format, over: ColorOverride) -> (YuvMatrix, YuvRange) {
    let matrix = over.matrix.unwrap_or(match pix.ycbcr_enc {
        sys::YCBCR_ENC_601 => YuvMatrix::Bt601,
        sys::YCBCR_ENC_709 => YuvMatrix::Bt709,
        // Default encoding: by colorspace, then by size (HD is BT.709).
        _ => match pix.colorspace {
            sys::COLORSPACE_SMPTE170M => YuvMatrix::Bt601,
            sys::COLORSPACE_REC709 => YuvMatrix::Bt709,
            _ if pix.height >= 720 => YuvMatrix::Bt709,
            _ => YuvMatrix::Bt601,
        },
    });
    let range = over.range.unwrap_or(match pix.quantization {
        sys::QUANTIZATION_FULL_RANGE => YuvRange::Full,
        // HDMI capture is limited range unless the driver says otherwise
        // (V4L2's own default for YCbCr is limited too, except COLORSPACE_JPEG).
        sys::QUANTIZATION_DEFAULT if pix.colorspace == sys::COLORSPACE_JPEG => YuvRange::Full,
        _ => YuvRange::Limited,
    });
    (matrix, range)
}

/// Open `path` and list what it offers (`QUERYCAP`, `ENUM_FMT`, frame sizes
/// and intervals, `G_FMT`). Opens the device: never call this while only
/// listing.
pub fn describe_device(path: &std::path::Path) -> Result<DeviceFormats, CaptureError> {
    let dev = Device::open(path, true).map_err(|e| CaptureError::Backend(e.to_string()))?;
    let caps = dev
        .query_caps()
        .map_err(|e| CaptureError::Backend(e.to_string()))?;
    let formats = dev.formats(sys::BUF_TYPE_VIDEO_CAPTURE);
    let offers = offers(&dev, &formats, (1920, 1080));
    let current = dev
        .get_format(sys::BUF_TYPE_VIDEO_CAPTURE)
        .ok()
        .map(|p| CurrentFormat {
            fourcc: sys::fourcc_str(p.pixelformat),
            width: p.width,
            height: p.height,
            colorspace: p.colorspace,
            ycbcr_enc: p.ycbcr_enc,
            quantization: p.quantization,
        });
    Ok(DeviceFormats {
        capabilities: caps.names(),
        caps,
        formats,
        offers,
        current,
    })
}

/// An error message, with what to do when the card is busy. On the real-card PC (a
/// MACROSILICON MS2109 stick on an AMD USB controller) `STREAMON` failed with
/// EBUSY because USB autosuspend had left the stick unable to wake;
/// another app holding the card gives the same error.
fn busy_hint(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::ResourceBusy {
        format!(
            "{e}. Close any other app using the card; if none is, unplug the card and plug it back in"
        )
    } else {
        e.to_string()
    }
}

/// Every (format, size) the device offers, with intervals. Stepwise sizes
/// contribute the preferred size (when in range) and their maximum.
fn offers(dev: &Device, formats: &[FormatDesc], preferred: (u32, u32)) -> Vec<FormatOffer> {
    let mut out = vec![];
    for f in formats {
        let mut sizes = vec![];
        for s in dev.frame_sizes(f.code) {
            match s {
                FrameSizes::Discrete(w, h) => sizes.push((w, h)),
                FrameSizes::Stepwise { min, max, step } => {
                    let (pw, ph) = preferred;
                    let fits = |v: u32, lo: u32, hi: u32, st: u32| {
                        v >= lo && v <= hi && (v - lo).is_multiple_of(st.max(1))
                    };
                    if fits(pw, min.0, max.0, step.0) && fits(ph, min.1, max.1, step.1) {
                        sizes.push(preferred);
                    }
                    sizes.push(max);
                }
            }
        }
        for (w, h) in sizes {
            let mut intervals = vec![];
            for i in dev.frame_intervals(f.code, w, h) {
                match i {
                    FrameIntervals::Discrete(iv) => intervals.push(iv),
                    FrameIntervals::Stepwise { min, max } => {
                        intervals.push(min);
                        intervals.push(max);
                    }
                }
            }
            out.push(FormatOffer {
                fourcc: f.code,
                width: w,
                height: h,
                intervals,
            });
        }
    }
    out
}

impl V4l2Source {
    pub fn new() -> Self {
        Self::with_options(V4l2Options::default())
    }

    pub fn with_options(options: V4l2Options) -> Self {
        Self {
            options,
            active: None,
            stats: V4l2Stats::default(),
            timings: Timings::default(),
        }
    }

    pub fn options(&self) -> &V4l2Options {
        &self.options
    }

    /// Counters and timings so far (including the capture thread's).
    pub fn stats(&self) -> V4l2Stats {
        let mut st = self.stats.clone();
        st.signature_ms = self.timings.signature.iter().copied().collect();
        st.convert_ms = self.timings.convert.iter().copied().collect();
        st.decode_ms = self.timings.decode.iter().copied().collect();
        st.wait_ms = self.timings.wait.iter().copied().collect();
        if let Some(a) = &self.active {
            let s = a.shared.lock();
            st.dequeued = s.dequeued;
            st.dequeued_bad = s.bad;
            st.overwritten = s.overwritten;
            st.sequence_gaps = s.gaps;
            st.timestamp_flags = s.flags_seen.clone();
            st.dequeue_lag_ms = s.lag_ms.iter().copied().collect();
            if st.error.is_none() {
                st.error = s.ended.clone();
            }
        }
        st
    }

    /// The format in use, after [`start`](CaptureSource::start).
    pub fn negotiated(&self) -> Option<&Negotiated> {
        self.active.as_ref().map(|a| &a.neg)
    }

    fn open(&mut self, spec: &str, max_fps: u32) -> Result<(), CaptureError> {
        let (path, info) = resolve_device(spec).map_err(CaptureError::TargetNotFound)?;
        self.stats = V4l2Stats {
            device: Some(path.to_string_lossy().into_owned()),
            info,
            delta_histogram: vec![0; 256],
            ..V4l2Stats::default()
        };
        self.timings = Timings::default();
        let be = |e: std::io::Error| CaptureError::Backend(busy_hint(e));
        let dev = Device::open(&path, true).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => CaptureError::TargetNotFound(e.to_string()),
            std::io::ErrorKind::PermissionDenied => CaptureError::PermissionDenied,
            _ => CaptureError::Backend(e.to_string()),
        })?;
        let caps = dev.query_caps().map_err(be)?;
        self.stats.caps = Some(caps.clone());
        if !caps.video_capture() {
            return Err(CaptureError::Unsupported(format!(
                "{} is not a video capture node (capabilities {:?}{})",
                path.display(),
                caps.names(),
                if caps.video_output() {
                    "; a v4l2loopback node with exclusive_caps=1 turns into a capture node only once a writer has set a format"
                } else {
                    ""
                }
            )));
        }
        if !caps.streaming() {
            return Err(CaptureError::Unsupported(format!(
                "{} cannot stream (no V4L2_CAP_STREAMING)",
                path.display()
            )));
        }
        let formats = dev.formats(sys::BUF_TYPE_VIDEO_CAPTURE);
        let offers = offers(&dev, &formats, self.options.prefs.size);
        let choice = choose_format(&offers, &self.options.prefs).ok_or_else(|| {
            CaptureError::Unsupported(format!(
                "{} offers no supported format (have {:?}; need NV12, YUYV, UYVY or MJPEG)",
                path.display(),
                formats
                    .iter()
                    .map(|f| f.fourcc.as_str())
                    .collect::<Vec<_>>()
            ))
        })?;
        let want = sys::v4l2_pix_format {
            width: choice.width,
            height: choice.height,
            pixelformat: choice.fourcc,
            field: sys::FIELD_NONE,
            ..Default::default()
        };
        let pix = dev
            .set_format(sys::BUF_TYPE_VIDEO_CAPTURE, want)
            .or_else(|_| dev.get_format(sys::BUF_TYPE_VIDEO_CAPTURE))
            .map_err(be)?;
        if !negotiate::supported(pix.pixelformat) {
            return Err(CaptureError::Unsupported(format!(
                "the driver switched to {} instead of {}",
                sys::fourcc_str(pix.pixelformat),
                sys::fourcc_str(choice.fourcc)
            )));
        }
        let interval = match choice.interval {
            Some(iv) => dev
                .set_frame_interval(sys::BUF_TYPE_VIDEO_CAPTURE, iv.fract())
                .ok()
                .flatten()
                .map(Interval::from)
                .or(Some(iv)),
            None => dev
                .frame_interval(sys::BUF_TYPE_VIDEO_CAPTURE)
                .ok()
                .flatten()
                .map(Interval::from),
        };
        let raw = negotiate::RAW.contains(&pix.pixelformat);
        let min_stride = if pix.pixelformat == sys::PIX_FMT_NV12 {
            pix.width
        } else {
            pix.width * 2
        };
        if raw && pix.bytesperline < min_stride {
            return Err(CaptureError::Backend(format!(
                "driver reports {} bytes per line for {}x{} {}",
                pix.bytesperline,
                pix.width,
                pix.height,
                sys::fourcc_str(pix.pixelformat)
            )));
        }
        let (matrix, range) = colour_for(&pix, self.options.color);
        let neg = Negotiated {
            fourcc: sys::fourcc_str(pix.pixelformat),
            width: pix.width,
            height: pix.height,
            bytesperline: pix.bytesperline,
            sizeimage: pix.sizeimage,
            fps: interval.map(Interval::fps),
            interval,
            colorspace: pix.colorspace,
            ycbcr_enc: pix.ycbcr_enc,
            quantization: pix.quantization,
            xfer_func: pix.xfer_func,
            matrix: raw.then_some(matrix),
            range: raw.then_some(range),
            choice,
        };
        let stream = MmapCapture::start(dev, self.options.buffers.max(2)).map_err(be)?;
        self.stats.buffers = stream.buffers();
        self.stats.negotiated = Some(neg.clone());
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot::default()),
            cond: Condvar::new(),
            quit: AtomicBool::new(false),
        });
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("iwr-v4l2".into())
            .spawn(move || capture_thread(stream, sh))
            .map_err(|e| CaptureError::Backend(format!("spawning the capture thread: {e}")))?;
        let pacing = Pacing {
            max_fps: max_fps.max(1),
            ..self.options.pacing
        };
        let device_interval = neg
            .fps
            .filter(|f| *f > 0.0)
            .map_or(Duration::from_secs_f64(1.0 / 60.0), |f| {
                Duration::from_secs_f64(1.0 / f)
            });
        self.active = Some(Active {
            shared,
            thread: Some(thread),
            fourcc: pix.pixelformat,
            conv: raw.then(|| YuvToRgb::new(matrix, range)),
            neg,
            pacer: Pacer::new(pacing),
            spacing: pacing.min_gap().saturating_sub(device_interval / 2),
            last_examined: None,
            last: None,
            last_sig: None,
            last_jpeg: Vec::new(),
            sequence: 0,
            scratch: Vec::new(),
            pool: FramePool::default(),
        });
        Ok(())
    }

    /// Wait up to `timeout` for the newest raw frame.
    fn take(&self, timeout: Duration) -> Result<Option<RawFrame>, CaptureError> {
        let Some(a) = &self.active else {
            return Err(CaptureError::Backend("capture stopped".into()));
        };
        let mut s = a.shared.lock();
        if s.frame.is_none() && s.ended.is_none() && !timeout.is_zero() {
            s = a
                .shared
                .cond
                .wait_timeout_while(s, timeout, |s| s.frame.is_none() && s.ended.is_none())
                .map(|(g, _)| g)
                .unwrap_or_else(|e| e.into_inner().0);
        }
        if let Some(f) = s.frame.take() {
            return Ok(Some(f));
        }
        if let Some(e) = &s.ended {
            return Err(CaptureError::Stopped(e.clone()));
        }
        Ok(None)
    }

    fn recycle(&self, data: Vec<u8>) {
        if let Some(a) = &self.active {
            let mut s = a.shared.lock();
            if s.spare.len() < 4 {
                s.spare.push(data);
            }
        }
    }

    /// Look at `raw`: `Some(frame)` when it changed since the last returned
    /// frame (or is the first), `None` when it did not.
    fn examine(&mut self, raw: RawFrame) -> Result<Option<Frame>, CaptureError> {
        let cfg = self.options.change;
        let Some(a) = self.active.as_mut() else {
            return Err(CaptureError::Backend("capture stopped".into()));
        };
        self.stats.examined += 1;
        match raw.clock {
            ClockSource::Monotonic => self.stats.clock_monotonic += 1,
            ClockSource::Realtime => self.stats.clock_realtime += 1,
            ClockSource::Arrival => self.stats.clock_arrival += 1,
        }
        let (w, h, stride) = (a.neg.width, a.neg.height, a.neg.bytesperline);
        let mjpeg = !negotiate::RAW.contains(&a.fourcc);
        // Identical MJPEG bytes: nothing changed, no decode needed.
        if mjpeg && a.last.is_some() && raw.data == a.last_jpeg {
            self.stats.unchanged += 1;
            self.stats.delta_histogram[0] += 1;
            let RawFrame { data, .. } = raw;
            self.recycle(data);
            return Ok(None);
        }
        let t = Instant::now();
        let (sig, decoded) = if mjpeg {
            let mut out = a.buffer((w * h * 4) as usize);
            let r = yuv::decode_mjpeg(&raw.data, &mut out);
            push_capped(&mut self.timings.decode, t.elapsed().as_secs_f32() * 1000.0);
            match r {
                Ok(size) if size == (w, h) => {}
                Ok(got) => {
                    a.scratch = out;
                    self.stats.decode_errors += 1;
                    self.stats.last_decode_error =
                        Some(yuv::ConvertError::JpegSize { got, want: (w, h) }.to_string());
                    let RawFrame { data, .. } = raw;
                    self.recycle(data);
                    return Ok(None);
                }
                Err(e) => {
                    a.scratch = out;
                    self.stats.decode_errors += 1;
                    self.stats.last_decode_error = Some(e.to_string());
                    let RawFrame { data, .. } = raw;
                    self.recycle(data);
                    return Ok(None);
                }
            }
            let t2 = Instant::now();
            let sig = Signature::from_bgra(&out, w, h, w * 4, &cfg);
            push_capped(
                &mut self.timings.signature,
                t2.elapsed().as_secs_f32() * 1000.0,
            );
            a.last_jpeg.clear();
            a.last_jpeg.extend_from_slice(&raw.data);
            (sig, Some(out))
        } else {
            let (pitch, offset) = match a.fourcc {
                sys::PIX_FMT_NV12 => (1, 0),
                sys::PIX_FMT_UYVY => (2, 1),
                _ => (2, 0),
            };
            let sig = Signature::from_luma(&raw.data, w, h, stride, pitch, offset, &cfg);
            push_capped(
                &mut self.timings.signature,
                t.elapsed().as_secs_f32() * 1000.0,
            );
            (sig, None)
        };
        let Some(sig) = sig else {
            self.stats.decode_errors += 1;
            self.stats.last_decode_error = Some(format!(
                "a {}-byte buffer is too small for {w}x{h} {}",
                raw.data.len(),
                a.neg.fourcc
            ));
            if let Some(d) = decoded {
                a.scratch = d;
            }
            let RawFrame { data, .. } = raw;
            self.recycle(data);
            return Ok(None);
        };
        let diff = a.last_sig.as_ref().and_then(|l| sig.diff(l, &cfg));
        let delta = diff.map_or(255, |d| d.max_delta);
        self.stats.delta_histogram[usize::from(delta)] += 1;
        let changed = match (&a.last_sig, &diff) {
            (None, _) | (_, None) => true,
            (Some(_), Some(d)) => d.changed_cells >= cfg.min_cells.max(1),
        };
        if !changed && !self.options.every_frame {
            self.stats.unchanged += 1;
            self.stats.max_unchanged_delta = self.stats.max_unchanged_delta.max(delta);
            if let Some(d) = decoded {
                a.scratch = d;
            }
            let RawFrame { data, .. } = raw;
            self.recycle(data);
            return Ok(None);
        }
        if a.last_sig.is_some() {
            self.stats.min_changed_delta =
                Some(self.stats.min_changed_delta.map_or(delta, |m| m.min(delta)));
        }
        let pixels = match decoded {
            Some(d) => d,
            None => {
                let t = Instant::now();
                let mut out = a.buffer((w * h * 4) as usize);
                out.resize((w * h * 4) as usize, 0);
                let conv = a
                    .conv
                    .unwrap_or_else(|| YuvToRgb::new(YuvMatrix::Bt709, YuvRange::Limited));
                let r = match a.fourcc {
                    sys::PIX_FMT_NV12 => {
                        yuv::nv12_to_bgra(&raw.data, w, h, stride, &conv, &mut out)
                    }
                    sys::PIX_FMT_UYVY => {
                        yuv::uyvy_to_bgra(&raw.data, w, h, stride, &conv, &mut out)
                    }
                    _ => yuv::yuyv_to_bgra(&raw.data, w, h, stride, &conv, &mut out),
                };
                push_capped(
                    &mut self.timings.convert,
                    t.elapsed().as_secs_f32() * 1000.0,
                );
                if let Err(e) = r {
                    a.scratch = out;
                    self.stats.decode_errors += 1;
                    self.stats.last_decode_error = Some(e.to_string());
                    let RawFrame { data, .. } = raw;
                    self.recycle(data);
                    return Ok(None);
                }
                out
            }
        };
        a.last_sig = Some(sig);
        let frame = Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgra8,
            data: pixels.into(),
            damage: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
            damage_exact: false,
            timestamp: raw.timestamp,
            sequence: 0,
            source: SourceKind::External,
            geometry: None,
        };
        let RawFrame { data, .. } = raw;
        self.recycle(data);
        Ok(Some(frame))
    }

    fn deliver(&mut self, mut f: Frame, now: Instant) -> Frame {
        if let Some(a) = self.active.as_mut() {
            f.sequence = a.sequence;
            a.sequence += 1;
            a.pacer.on_deliver(now);
            // `last` shares its pixels with the frame returned (idle frames
            // repeat them); the one it replaces gives its buffer back to the
            // pool once the consumer has dropped it.
            a.pool.keep_last(&mut a.last, &f);
        }
        self.stats.delivered += 1;
        if f.damage.is_empty() {
            self.stats.idle_delivered += 1;
        }
        f
    }
}

impl CaptureSource for V4l2Source {
    fn id(&self) -> &'static str {
        "v4l2"
    }

    fn capabilities(&self) -> CaptureCapabilities {
        CaptureCapabilities {
            window_capture: false,
            needs_user_consent_dialog: false,
            reports_damage: false,
            excludes_overlay: true,
            lists_windows: false,
        }
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
        Err(CaptureError::Unsupported(
            "a capture card has no windows: list devices with list_capture_devices()".into(),
        ))
    }

    fn start(&mut self, target: CaptureTarget, max_fps: u32) -> Result<(), CaptureError> {
        self.stop();
        let CaptureTarget::Device { device } = target else {
            return Err(CaptureError::Unsupported(
                "the V4L2 backend captures devices: use CaptureTarget::Device".into(),
            ));
        };
        let fps = if max_fps > 0 {
            max_fps
        } else {
            self.options.pacing.max_fps
        };
        let r = self.open(&device, fps);
        if let Err(e) = &r {
            self.stats.error = Some(e.to_string());
        }
        r
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
        if self.active.is_none() {
            return Err(CaptureError::Backend("next_frame before start".into()));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            let idle_at = match &self.active {
                Some(a) => a.pacer.idle_due_at(),
                None => return Err(CaptureError::Backend("capture stopped".into())),
            };
            if idle_at.is_some_and(|t| now >= t)
                && let Some(mut f) = self.active.as_ref().and_then(|a| a.last.clone())
            {
                f.damage.clear();
                return Ok(Some(self.deliver(f, now)));
            }
            if now >= deadline {
                return Ok(None);
            }
            let mut wake = deadline;
            if let Some(t) = idle_at {
                wake = wake.min(t);
            }
            let Some(raw) = self.take(wake.saturating_duration_since(now))? else {
                continue;
            };
            // Rate cap on the frames' own timestamps: the device paces its
            // frames, so a frame too soon after the last examined one is
            // skipped unseen, and the next due frame is examined the moment
            // it arrives (no timer phase to wait for).
            let skip = self.active.as_ref().is_some_and(|a| {
                a.last_examined
                    .is_some_and(|t| raw.timestamp < t + a.spacing && raw.timestamp >= t)
            });
            if skip {
                self.stats.rate_skipped += 1;
                let RawFrame { data, .. } = raw;
                self.recycle(data);
                continue;
            }
            let now = Instant::now();
            push_capped(
                &mut self.timings.wait,
                now.saturating_duration_since(raw.arrived).as_secs_f32() * 1000.0,
            );
            if let Some(a) = self.active.as_mut() {
                a.last_examined = Some(raw.timestamp);
                a.pacer.on_request(now);
            }
            if let Some(f) = self.examine(raw)? {
                return Ok(Some(self.deliver(f, now)));
            }
        }
    }

    fn stop(&mut self) {
        if self.active.is_some() {
            self.stats = self.stats();
            self.active = None;
        }
    }

    fn source_kind(&self) -> Option<SourceKind> {
        self.active.as_ref().map(|_| SourceKind::External)
    }
}

impl Drop for V4l2Source {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplugging_shows_the_device_went_away_message() {
        let e = super::device::revents_error_for_test(libc::POLLERR | libc::POLLHUP);
        let msg = ended_message(&e);
        assert!(msg.starts_with("the capture device went away"), "{msg}");
        assert_eq!(ended_message(&std::io::Error::other("x")), "x");
    }

    #[test]
    fn timings_keep_the_newest_4096() {
        let mut v = VecDeque::new();
        for i in 0..(KEEP + 10) {
            push_capped(&mut v, i as f32);
        }
        assert_eq!(v.len(), KEEP);
        assert_eq!(v.front().copied(), Some(10.0));
        assert_eq!(v.back().copied(), Some((KEEP + 9) as f32));
    }

    fn pix(h: u32, cs: u32, enc: u32, q: u32) -> sys::v4l2_pix_format {
        sys::v4l2_pix_format {
            width: h * 16 / 9,
            height: h,
            colorspace: cs,
            ycbcr_enc: enc,
            quantization: q,
            ..Default::default()
        }
    }

    #[test]
    fn a_busy_card_says_what_to_do() {
        let busy = std::io::Error::from_raw_os_error(libc::EBUSY);
        let busy = std::io::Error::new(busy.kind(), format!("VIDIOC_STREAMON: {busy}"));
        let m = busy_hint(busy);
        assert!(
            m.starts_with("VIDIOC_STREAMON: Device or resource busy"),
            "{m}"
        );
        assert!(m.contains("unplug the card and plug it back in"), "{m}");
        let other = std::io::Error::other("VIDIOC_QUERYCAP: bad");
        assert_eq!(busy_hint(other), "VIDIOC_QUERYCAP: bad");
    }

    #[test]
    fn colour_defaults_and_overrides() {
        // A UVC card reporting nothing: HD → BT.709, limited.
        assert_eq!(
            colour_for(
                &pix(1080, sys::COLORSPACE_SRGB, 0, 0),
                ColorOverride::default()
            ),
            (YuvMatrix::Bt709, YuvRange::Limited)
        );
        assert_eq!(
            colour_for(
                &pix(480, sys::COLORSPACE_DEFAULT, 0, 0),
                ColorOverride::default()
            ),
            (YuvMatrix::Bt601, YuvRange::Limited)
        );
        assert_eq!(
            colour_for(
                &pix(
                    1080,
                    sys::COLORSPACE_REC709,
                    sys::YCBCR_ENC_601,
                    sys::QUANTIZATION_FULL_RANGE
                ),
                ColorOverride::default()
            ),
            (YuvMatrix::Bt601, YuvRange::Full)
        );
        assert_eq!(
            colour_for(
                &pix(1080, sys::COLORSPACE_JPEG, 0, 0),
                ColorOverride::default()
            )
            .1,
            YuvRange::Full
        );
        assert_eq!(
            colour_for(
                &pix(1080, sys::COLORSPACE_REC709, 0, 0),
                ColorOverride {
                    range: Some(YuvRange::Full),
                    matrix: Some(YuvMatrix::Bt601)
                }
            ),
            (YuvMatrix::Bt601, YuvRange::Full)
        );
    }

    #[test]
    fn capabilities_and_targets() {
        let mut s = V4l2Source::new();
        let c = s.capabilities();
        assert!(!c.window_capture && c.excludes_overlay && !c.lists_windows && !c.reports_damage);
        assert!(s.list_windows().is_err());
        assert!(matches!(
            s.start(CaptureTarget::Window { handle: "x".into() }, 30),
            Err(CaptureError::Unsupported(_))
        ));
        assert_eq!(s.source_kind(), None);
        assert!(!s.excludes_overlays(), "nothing is captured before start");
        assert!(s.next_frame(Duration::ZERO).is_err());
        // A path that does not exist fails while resolving, before any open.
        // (Unit tests never name a real node: the host's are a webcam.)
        assert!(matches!(
            s.start(
                CaptureTarget::Device {
                    device: "/nonexistent/iwr/video99".into()
                },
                30
            ),
            Err(CaptureError::TargetNotFound(_))
        ));
        assert!(s.stats().error.is_some());
    }
}
