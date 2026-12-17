//! Small Wayland helpers shared by the capture backend and the geometry
//! providers: shm buffers in a memfd, and waiting on the connection.

use std::fs::File;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle};

use crate::PixelFormat;

/// `wl_shm` formats we can read, in order of preference.
pub const SHM_PREFERENCE: [wl_shm::Format; 4] = [
    wl_shm::Format::Xrgb8888,
    wl_shm::Format::Argb8888,
    wl_shm::Format::Xbgr8888,
    wl_shm::Format::Abgr8888,
];

pub fn pixel_format(f: wl_shm::Format) -> Option<PixelFormat> {
    match f {
        wl_shm::Format::Argb8888 => Some(PixelFormat::Bgra8),
        wl_shm::Format::Xrgb8888 => Some(PixelFormat::Bgrx8),
        wl_shm::Format::Abgr8888 => Some(PixelFormat::Rgba8),
        wl_shm::Format::Xbgr8888 => Some(PixelFormat::Rgbx8),
        _ => None,
    }
}

/// One `wl_buffer` backed by a memfd, reused for every capture, and mapped
/// read-only so a frame is read straight out of it (transform and crop
/// included) instead of copied out first.
pub struct ShmBuffer {
    map: Mapping,
    pool: wl_shm_pool::WlShmPool,
    pub buffer: wl_buffer::WlBuffer,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: PixelFormat,
}

/// A read-only shared mapping of the whole memfd, unmapped on drop. The fd
/// itself is not kept: the mapping holds the memory, and the compositor has
/// its own copy of the fd.
struct Mapping {
    ptr: std::ptr::NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping is plain memory owned by this value; nothing about it is
// tied to the thread that made it.
unsafe impl Send for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are exactly the mapping made in `ShmBuffer::new`,
        // and no slice of it outlives `self` (`bytes` borrows `self`).
        unsafe {
            let _ = rustix::mm::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

impl ShmBuffer {
    pub fn new<D>(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<D>,
        width: u32,
        height: u32,
        format: wl_shm::Format,
    ) -> std::io::Result<Self>
    where
        D: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
    {
        let pf = pixel_format(format)
            .ok_or_else(|| std::io::Error::other(format!("unsupported shm format {format:?}")))?;
        let stride = width * 4;
        let len = u64::from(stride) * u64::from(height);
        let size = i32::try_from(len).map_err(|_| std::io::Error::other("buffer too large"))?;
        if len == 0 {
            return Err(std::io::Error::other("empty buffer"));
        }
        let fd = rustix::fs::memfd_create(
            "iwr-capture",
            rustix::fs::MemfdFlags::CLOEXEC | rustix::fs::MemfdFlags::ALLOW_SEALING,
        )?;
        let file = File::from(fd);
        file.set_len(len)?;
        // Nobody can shrink it under the mapping (reading past the end of a
        // shrunk memfd is SIGBUS, not an error).
        rustix::fs::fcntl_add_seals(&file, rustix::fs::SealFlags::SHRINK)?;
        // SAFETY: a new read-only shared mapping of the whole file, which is
        // `len` bytes and sealed against shrinking.
        let ptr = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len as usize,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::SHARED,
                &file,
                0,
            )?
        };
        let map = Mapping {
            ptr: std::ptr::NonNull::new(ptr.cast())
                .ok_or_else(|| std::io::Error::other("mmap returned null"))?,
            len: len as usize,
        };
        let pool = shm.create_pool(file.as_fd(), size, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        Ok(Self {
            map,
            pool,
            buffer,
            width,
            height,
            stride,
            format: pf,
        })
    }

    /// The buffer's pixels (`height` rows of `stride` bytes). Read them only
    /// between a capture's `ready` and the next capture request: the
    /// compositor writes into the buffer only in between those.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is `len` readable bytes and lives as long as
        // `self`, which the returned slice borrows.
        unsafe { std::slice::from_raw_parts(self.map.ptr.as_ptr(), self.map.len) }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

/// Flush, then wait until the connection is readable or `until` passes,
/// read what arrived and dispatch it. Returns false on timeout.
pub fn dispatch_until<D>(
    conn: &Connection,
    queue: &mut EventQueue<D>,
    state: &mut D,
    until: Instant,
) -> Result<bool, String> {
    queue
        .dispatch_pending(state)
        .map_err(|e| format!("wayland dispatch: {e}"))?;
    conn.flush().map_err(|e| format!("wayland flush: {e}"))?;
    let mut got = false;
    if let Some(guard) = queue.prepare_read() {
        let left = until.saturating_duration_since(Instant::now());
        let ready = {
            let fd = guard.connection_fd();
            let mut pfd = [rustix::event::PollFd::new(
                &fd,
                rustix::event::PollFlags::IN,
            )];
            let ts = rustix::event::Timespec {
                tv_sec: left.as_secs() as i64,
                tv_nsec: i64::from(left.subsec_nanos()),
            };
            match rustix::event::poll(&mut pfd, Some(&ts)) {
                Ok(n) => n > 0,
                Err(rustix::io::Errno::INTR) => false,
                Err(e) => return Err(format!("poll: {e}")),
            }
        };
        if ready {
            match guard.read() {
                Ok(_) => got = true,
                // A wakeup with nothing to read (another reader of the same
                // socket, or a spurious poll result): not an error.
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("wayland read: {e}")),
            }
        }
    } else {
        got = true;
    }
    queue
        .dispatch_pending(state)
        .map_err(|e| format!("wayland dispatch: {e}"))?;
    Ok(got)
}

/// Dispatch until `done(state)` holds or `timeout` passes.
pub fn dispatch_while<D>(
    conn: &Connection,
    queue: &mut EventQueue<D>,
    state: &mut D,
    timeout: Duration,
    done: impl Fn(&D) -> bool,
) -> Result<bool, String> {
    let until = Instant::now() + timeout;
    loop {
        if done(state) {
            return Ok(true);
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        dispatch_until(conn, queue, state, until)?;
    }
}
