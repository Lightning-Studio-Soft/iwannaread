//! An open V4L2 device node: capability query, format enumeration and
//! negotiation, memory-mapped streaming (capture) and `write()` (output, for
//! the simulator).

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::raw::{c_ulong, c_void};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::sys::*;

/// What `VIDIOC_QUERYCAP` says.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Caps {
    pub driver: String,
    pub card: String,
    pub bus_info: String,
    /// Kernel version the driver was built for, `major.minor.patch`.
    pub version: String,
    /// All capabilities of the physical device.
    pub capabilities: u32,
    /// This node's capabilities (`device_caps` when the driver reports it).
    pub device_caps: u32,
}

impl Caps {
    pub fn video_capture(&self) -> bool {
        self.device_caps & CAP_VIDEO_CAPTURE != 0
    }
    pub fn video_output(&self) -> bool {
        self.device_caps & CAP_VIDEO_OUTPUT != 0
    }
    pub fn streaming(&self) -> bool {
        self.device_caps & CAP_STREAMING != 0
    }
    /// The node's capabilities as names, for logs.
    pub fn names(&self) -> Vec<&'static str> {
        [
            (CAP_VIDEO_CAPTURE, "video-capture"),
            (CAP_VIDEO_OUTPUT, "video-output"),
            (CAP_VIDEO_CAPTURE_MPLANE, "video-capture-mplane"),
            (CAP_VIDEO_OUTPUT_MPLANE, "video-output-mplane"),
            (CAP_VIDEO_M2M, "m2m"),
            (CAP_META_CAPTURE, "meta-capture"),
            (CAP_READWRITE, "readwrite"),
            (CAP_STREAMING, "streaming"),
        ]
        .into_iter()
        .filter(|(bit, _)| self.device_caps & bit != 0)
        .map(|(_, n)| n)
        .collect()
    }
}

/// One `VIDIOC_ENUM_FMT` entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FormatDesc {
    pub fourcc: String,
    #[serde(skip)]
    pub code: u32,
    pub description: String,
    pub compressed: bool,
}

/// One `VIDIOC_ENUM_FRAMESIZES` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum FrameSizes {
    Discrete(u32, u32),
    /// min (w, h), max (w, h), step (w, h); continuous has step 1.
    Stepwise {
        min: (u32, u32),
        max: (u32, u32),
        step: (u32, u32),
    },
}

/// One `VIDIOC_ENUM_FRAMEINTERVALS` answer, as frame intervals in seconds
/// (`numerator / denominator`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum FrameIntervals {
    Discrete(Interval),
    Stepwise { min: Interval, max: Interval },
}

/// A frame interval: `num / den` seconds per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Interval {
    pub num: u32,
    pub den: u32,
}

impl Interval {
    /// Frames per second (0 for a zero interval).
    pub fn fps(self) -> f64 {
        if self.num == 0 {
            0.0
        } else {
            f64::from(self.den) / f64::from(self.num)
        }
    }
    pub fn fract(self) -> v4l2_fract {
        v4l2_fract {
            numerator: self.num,
            denominator: self.den,
        }
    }
}

impl From<v4l2_fract> for Interval {
    fn from(f: v4l2_fract) -> Self {
        Self {
            num: f.numerator,
            den: f.denominator,
        }
    }
}

/// An open device node.
#[derive(Debug)]
pub struct Device {
    fd: OwnedFd,
    path: PathBuf,
}

fn last_err(what: &str) -> io::Error {
    let e = io::Error::last_os_error();
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

impl Device {
    /// Open `path` read-write. `nonblocking` makes `DQBUF` return `EAGAIN`
    /// instead of waiting (capture uses `poll` instead).
    pub fn open(path: &Path, nonblocking: bool) -> io::Result<Self> {
        let c = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in device path"))?;
        let mut flags = libc::O_RDWR | libc::O_CLOEXEC;
        if nonblocking {
            flags |= libc::O_NONBLOCK;
        }
        // SAFETY: c is a valid NUL-terminated path; open has no other preconditions.
        let fd = unsafe { libc::open(c.as_ptr(), flags) };
        if fd < 0 {
            return Err(last_err(&format!("open {}", path.display())));
        }
        Ok(Self {
            // SAFETY: open just returned this fd and nothing else owns it.
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `ioctl(fd, request, arg)`, retried on `EINTR`.
    ///
    /// # Safety
    /// `T` must be the argument type the kernel expects for `request`.
    unsafe fn ioctl<T>(&self, request: c_ulong, arg: &mut T, what: &str) -> io::Result<()> {
        loop {
            // SAFETY: per the function contract, arg is the right type and
            // size for request; it is a valid, exclusive pointer.
            let r = unsafe { libc::ioctl(self.fd.as_raw_fd(), request as _, arg as *mut T) };
            if r >= 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io::Error::new(e.kind(), format!("{what}: {e}")));
            }
        }
    }

    pub fn query_caps(&self) -> io::Result<Caps> {
        let mut c = v4l2_capability::default();
        // SAFETY: VIDIOC_QUERYCAP takes a v4l2_capability.
        unsafe { self.ioctl(VIDIOC_QUERYCAP, &mut c, "VIDIOC_QUERYCAP")? };
        let v = c.version;
        Ok(Caps {
            driver: cstr(&c.driver),
            card: cstr(&c.card),
            bus_info: cstr(&c.bus_info),
            version: format!("{}.{}.{}", v >> 16, (v >> 8) & 0xff, v & 0xff),
            capabilities: c.capabilities,
            device_caps: if c.capabilities & CAP_DEVICE_CAPS != 0 {
                c.device_caps
            } else {
                c.capabilities
            },
        })
    }

    pub fn formats(&self, buf_type: u32) -> Vec<FormatDesc> {
        let mut out = vec![];
        for index in 0..64 {
            let mut d = v4l2_fmtdesc {
                index,
                type_: buf_type,
                ..Default::default()
            };
            // SAFETY: VIDIOC_ENUM_FMT takes a v4l2_fmtdesc.
            if unsafe { self.ioctl(VIDIOC_ENUM_FMT, &mut d, "VIDIOC_ENUM_FMT") }.is_err() {
                break;
            }
            out.push(FormatDesc {
                fourcc: fourcc_str(d.pixelformat),
                code: d.pixelformat,
                description: cstr(&d.description),
                compressed: d.flags & 1 != 0,
            });
        }
        out
    }

    pub fn frame_sizes(&self, fourcc: u32) -> Vec<FrameSizes> {
        let mut out = vec![];
        for index in 0..256 {
            let mut s = v4l2_frmsizeenum::new(index, fourcc);
            // SAFETY: VIDIOC_ENUM_FRAMESIZES takes a v4l2_frmsizeenum.
            if unsafe { self.ioctl(VIDIOC_ENUM_FRAMESIZES, &mut s, "VIDIOC_ENUM_FRAMESIZES") }
                .is_err()
            {
                break;
            }
            match s.type_ {
                FRMSIZE_TYPE_DISCRETE => {
                    // SAFETY: the kernel filled the discrete member for this type.
                    let d = unsafe { s.u.discrete };
                    out.push(FrameSizes::Discrete(d.width, d.height));
                }
                FRMSIZE_TYPE_CONTINUOUS | FRMSIZE_TYPE_STEPWISE => {
                    // SAFETY: the kernel filled the stepwise member for these types.
                    let w = unsafe { s.u.stepwise };
                    out.push(FrameSizes::Stepwise {
                        min: (w.min_width, w.min_height),
                        max: (w.max_width, w.max_height),
                        step: (w.step_width.max(1), w.step_height.max(1)),
                    });
                    break; // the only entry, by the spec
                }
                _ => break,
            }
        }
        out
    }

    pub fn frame_intervals(&self, fourcc: u32, width: u32, height: u32) -> Vec<FrameIntervals> {
        let mut out = vec![];
        for index in 0..256 {
            let mut f = v4l2_frmivalenum::new(index, fourcc, width, height);
            // SAFETY: VIDIOC_ENUM_FRAMEINTERVALS takes a v4l2_frmivalenum.
            if unsafe {
                self.ioctl(
                    VIDIOC_ENUM_FRAMEINTERVALS,
                    &mut f,
                    "VIDIOC_ENUM_FRAMEINTERVALS",
                )
            }
            .is_err()
            {
                break;
            }
            match f.type_ {
                FRMIVAL_TYPE_DISCRETE => {
                    // SAFETY: the kernel filled the discrete member for this type.
                    out.push(FrameIntervals::Discrete(unsafe { f.u.discrete }.into()));
                }
                FRMIVAL_TYPE_CONTINUOUS | FRMIVAL_TYPE_STEPWISE => {
                    // SAFETY: the kernel filled the stepwise member for these types.
                    let s = unsafe { f.u.stepwise };
                    out.push(FrameIntervals::Stepwise {
                        min: s.min.into(),
                        max: s.max.into(),
                    });
                    break;
                }
                _ => break,
            }
        }
        out
    }

    pub fn get_format(&self, buf_type: u32) -> io::Result<v4l2_pix_format> {
        let mut f = v4l2_format::new(buf_type);
        // SAFETY: VIDIOC_G_FMT takes a v4l2_format.
        unsafe { self.ioctl(VIDIOC_G_FMT, &mut f, "VIDIOC_G_FMT")? };
        Ok(f.pix())
    }

    /// `VIDIOC_S_FMT`; returns what the driver chose.
    pub fn set_format(&self, buf_type: u32, pix: v4l2_pix_format) -> io::Result<v4l2_pix_format> {
        let mut f = v4l2_format::with_pix(buf_type, pix);
        // SAFETY: VIDIOC_S_FMT takes a v4l2_format.
        unsafe { self.ioctl(VIDIOC_S_FMT, &mut f, "VIDIOC_S_FMT")? };
        Ok(f.pix())
    }

    /// The current frame interval, when the driver reports one.
    pub fn frame_interval(&self, buf_type: u32) -> io::Result<Option<v4l2_fract>> {
        let mut p = v4l2_streamparm::new(buf_type);
        // SAFETY: VIDIOC_G_PARM takes a v4l2_streamparm.
        unsafe { self.ioctl(VIDIOC_G_PARM, &mut p, "VIDIOC_G_PARM")? };
        // SAFETY: capture and output parm share their layout up to
        // timeperframe; the union was zeroed before the call.
        let t = unsafe { p.parm.capture.timeperframe };
        Ok((t.numerator > 0 && t.denominator > 0).then_some(t))
    }

    /// Ask for a frame interval (`VIDIOC_S_PARM`); returns what the driver
    /// set, or `None` when it has no frame-rate control.
    pub fn set_frame_interval(
        &self,
        buf_type: u32,
        interval: v4l2_fract,
    ) -> io::Result<Option<v4l2_fract>> {
        let mut p = v4l2_streamparm::new(buf_type);
        if buf_type == BUF_TYPE_VIDEO_OUTPUT {
            p.parm.output = v4l2_outputparm {
                timeperframe: interval,
                ..Default::default()
            };
        } else {
            p.parm.capture = v4l2_captureparm {
                timeperframe: interval,
                ..Default::default()
            };
        }
        // SAFETY: VIDIOC_S_PARM takes a v4l2_streamparm.
        unsafe { self.ioctl(VIDIOC_S_PARM, &mut p, "VIDIOC_S_PARM")? };
        // SAFETY: as in frame_interval.
        let t = unsafe { p.parm.capture.timeperframe };
        Ok((t.numerator > 0 && t.denominator > 0).then_some(t))
    }

    /// Write one whole frame (output devices such as v4l2loopback).
    pub fn write_frame(&self, data: &[u8]) -> io::Result<usize> {
        loop {
            // SAFETY: data is a valid slice for its length.
            let n = unsafe {
                libc::write(
                    self.fd.as_raw_fd(),
                    data.as_ptr().cast::<c_void>(),
                    data.len(),
                )
            };
            if n >= 0 {
                return Ok(n as usize);
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(io::Error::new(e.kind(), format!("write: {e}")));
            }
        }
    }

    /// Wait until the fd is readable (a capture buffer is done).
    fn poll_in(&self, timeout: Duration) -> io::Result<bool> {
        let mut p = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd.
        let r = unsafe { libc::poll(&mut p, 1, ms) };
        if r < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                return Ok(false);
            }
            return Err(io::Error::new(e.kind(), format!("poll: {e}")));
        }
        if let Some(e) = revents_error(p.revents) {
            return Err(e);
        }
        Ok(r > 0 && dequeue_after(p.revents))
    }
}

/// Should a `poll` with these `revents` be followed by `VIDIOC_DQBUF`? Yes
/// with data, and also on `POLLERR` alone: V4L2 sets it when the queue is
/// not streaming or has failed, and `DQBUF` then says which (`EINVAL`,
/// `EIO`) better than a guess could.
fn dequeue_after(revents: i16) -> bool {
    revents & (libc::POLLIN | libc::POLLERR) != 0
}

/// The error for a `poll` that reported no data but an error condition.
/// `POLLHUP` is how a V4L2 node reports an unplugged device (with `POLLERR`:
/// an unregistered node answers `POLLERR | POLLHUP`), so it becomes `ENODEV`
/// (what the capture thread turns into "the capture device went away").
/// `POLLERR` alone is no unplug ([`dequeue_after`]). `POLLNVAL` is a bug on
/// our side and stays generic.
#[cfg(test)]
pub(super) fn revents_error_for_test(revents: i16) -> io::Error {
    revents_error(revents).unwrap_or_else(|| io::Error::other("no error"))
}

fn revents_error(revents: i16) -> Option<io::Error> {
    if revents & libc::POLLIN != 0 {
        return None;
    }
    if revents & libc::POLLHUP != 0 {
        return Some(io::Error::from_raw_os_error(libc::ENODEV));
    }
    if revents & libc::POLLNVAL != 0 {
        return Some(io::Error::other(format!(
            "poll: invalid descriptor (revents {revents:#x})"
        )));
    }
    None
}

/// A memory-mapped buffer of the device.
struct Mapping {
    ptr: *mut c_void,
    len: usize,
}

/// What a dequeued capture buffer carried, besides its bytes.
#[derive(Debug, Clone, Copy)]
pub struct BufferInfo {
    pub index: u32,
    pub bytesused: u32,
    pub flags: u32,
    pub sequence: u32,
    pub timestamp: Duration,
}

/// Memory-mapped capture streaming (`REQBUFS`, `QUERYBUF`+`mmap`, `QBUF`,
/// `STREAMON`, then `DQBUF`/`QBUF` per frame). Stops and unmaps on drop.
pub struct MmapCapture {
    dev: Device,
    maps: Vec<Mapping>,
    streaming: bool,
}

// SAFETY: the mappings are plain process memory owned by this value alone;
// moving it to another thread moves sole access with it.
unsafe impl Send for MmapCapture {}

impl MmapCapture {
    /// Map `count` buffers (the driver may grant fewer or more), queue them
    /// all and start streaming.
    pub fn start(dev: Device, count: u32) -> io::Result<Self> {
        let mut req = v4l2_requestbuffers {
            count,
            type_: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            ..Default::default()
        };
        // SAFETY: VIDIOC_REQBUFS takes a v4l2_requestbuffers.
        unsafe { dev.ioctl(VIDIOC_REQBUFS, &mut req, "VIDIOC_REQBUFS")? };
        if req.count == 0 {
            return Err(io::Error::other("VIDIOC_REQBUFS granted no buffers"));
        }
        let mut s = Self {
            dev,
            maps: Vec::with_capacity(req.count as usize),
            streaming: false,
        };
        for index in 0..req.count {
            let mut b = v4l2_buffer::new(BUF_TYPE_VIDEO_CAPTURE, MEMORY_MMAP, index);
            // SAFETY: VIDIOC_QUERYBUF takes a v4l2_buffer.
            unsafe { s.dev.ioctl(VIDIOC_QUERYBUF, &mut b, "VIDIOC_QUERYBUF")? };
            let len = b.length as usize;
            // SAFETY: mapping a device buffer at the offset the driver gave;
            // the result is checked below and unmapped in Drop.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    s.dev.fd.as_raw_fd(),
                    libc::off_t::from(b.offset()),
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(last_err("mmap"));
            }
            s.maps.push(Mapping { ptr, len });
        }
        for index in 0..req.count {
            s.queue(index)?;
        }
        let mut t = BUF_TYPE_VIDEO_CAPTURE as i32;
        // SAFETY: VIDIOC_STREAMON takes an int buffer type.
        unsafe { s.dev.ioctl(VIDIOC_STREAMON, &mut t, "VIDIOC_STREAMON")? };
        s.streaming = true;
        Ok(s)
    }

    pub fn buffers(&self) -> usize {
        self.maps.len()
    }

    pub fn device(&self) -> &Device {
        &self.dev
    }

    fn queue(&self, index: u32) -> io::Result<()> {
        let mut b = v4l2_buffer::new(BUF_TYPE_VIDEO_CAPTURE, MEMORY_MMAP, index);
        // SAFETY: VIDIOC_QBUF takes a v4l2_buffer.
        unsafe { self.dev.ioctl(VIDIOC_QBUF, &mut b, "VIDIOC_QBUF") }
    }

    /// Wait up to `timeout` for a filled buffer; call `f` with its bytes,
    /// then hand the buffer back to the driver. `Ok(None)`: no buffer yet.
    pub fn next<R>(
        &mut self,
        timeout: Duration,
        f: impl FnOnce(&[u8], &BufferInfo) -> R,
    ) -> io::Result<Option<R>> {
        if !self.dev.poll_in(timeout)? {
            return Ok(None);
        }
        let mut b = v4l2_buffer::new(BUF_TYPE_VIDEO_CAPTURE, MEMORY_MMAP, 0);
        // SAFETY: VIDIOC_DQBUF takes a v4l2_buffer.
        match unsafe { self.dev.ioctl(VIDIOC_DQBUF, &mut b, "VIDIOC_DQBUF") } {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        }
        let Some(m) = self.maps.get(b.index as usize) else {
            return Err(io::Error::other(format!(
                "VIDIOC_DQBUF returned buffer {} of {}",
                b.index,
                self.maps.len()
            )));
        };
        let used = (b.bytesused as usize).min(m.len);
        // SAFETY: the buffer is dequeued, so the driver does not write it
        // until we queue it again below; the mapping is `m.len` bytes.
        let data = unsafe { std::slice::from_raw_parts(m.ptr.cast::<u8>(), used) };
        let info = BufferInfo {
            index: b.index,
            bytesused: b.bytesused,
            flags: b.flags,
            sequence: b.sequence,
            timestamp: Duration::new(
                b.timestamp.tv_sec.max(0) as u64,
                (b.timestamp.tv_usec.clamp(0, 999_999) as u32) * 1000,
            ),
        };
        let r = f(data, &info);
        self.queue(b.index)?;
        Ok(Some(r))
    }
}

impl Drop for MmapCapture {
    fn drop(&mut self) {
        if self.streaming {
            let mut t = BUF_TYPE_VIDEO_CAPTURE as i32;
            // SAFETY: VIDIOC_STREAMOFF takes an int buffer type.
            let _ = unsafe { self.dev.ioctl(VIDIOC_STREAMOFF, &mut t, "VIDIOC_STREAMOFF") };
        }
        for m in self.maps.drain(..) {
            // SAFETY: unmapping exactly what start() mapped.
            unsafe { libc::munmap(m.ptr, m.len) };
        }
        let mut req = v4l2_requestbuffers {
            count: 0,
            type_: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            ..Default::default()
        };
        // SAFETY: VIDIOC_REQBUFS takes a v4l2_requestbuffers; count 0 frees.
        let _ = unsafe { self.dev.ioctl(VIDIOC_REQBUFS, &mut req, "VIDIOC_REQBUFS") };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unplugged_device_polls_as_enodev() {
        let e = revents_error(libc::POLLERR | libc::POLLHUP).unwrap();
        assert_eq!(e.raw_os_error(), Some(libc::ENODEV));
        let e = revents_error(libc::POLLHUP).unwrap();
        assert_eq!(e.raw_os_error(), Some(libc::ENODEV));
    }

    #[test]
    fn data_still_wins_over_an_error_flag() {
        // The last buffers of a dying device are still readable.
        assert!(revents_error(libc::POLLIN | libc::POLLERR).is_none());
        assert!(revents_error(libc::POLLIN).is_none());
        assert!(revents_error(0).is_none());
    }

    #[test]
    fn an_invalid_descriptor_is_not_a_missing_device() {
        let e = revents_error(libc::POLLNVAL).unwrap();
        assert_eq!(e.raw_os_error(), None);
    }

    #[test]
    fn pollerr_alone_is_no_unplug_but_is_asked_of_dqbuf() {
        // Not streaming, or a failed queue: DQBUF names the error.
        assert!(revents_error(libc::POLLERR).is_none());
        assert!(dequeue_after(libc::POLLERR));
        assert!(dequeue_after(libc::POLLIN));
        assert!(!dequeue_after(0));
        assert!(!dequeue_after(libc::POLLHUP));
    }
}
