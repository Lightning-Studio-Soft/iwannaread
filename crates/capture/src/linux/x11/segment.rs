//! One MIT-SHM segment (a memfd passed with `ShmAttachFd`, MIT-SHM 1.2),
//! mapped read-only here and written by the X server on each `ShmGetImage`.
//! Reused for every frame; replaced only when a bigger image is asked for.

use std::fs::File;

use x11rb::connection::Connection;
use x11rb::protocol::shm::{ConnectionExt as _, Seg};

/// A read-only shared mapping of the whole memfd, unmapped on drop.
struct Mapping {
    ptr: std::ptr::NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping is plain memory owned by this value; nothing about it is
// tied to the thread that made it.
unsafe impl Send for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are exactly the mapping made in `ShmSegment::new`,
        // and no slice of it outlives `self` (`bytes` borrows `self`).
        unsafe {
            let _ = rustix::mm::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

pub(super) struct ShmSegment {
    pub seg: Seg,
    map: Mapping,
}

impl ShmSegment {
    /// A new segment of `len` bytes, attached to the server. The server holds
    /// its own copy of the fd; the mapping here holds the memory.
    pub fn new(conn: &impl Connection, len: usize) -> Result<Self, String> {
        if len == 0 {
            return Err("empty shm segment".into());
        }
        let fd = rustix::fs::memfd_create(
            "iwr-x11-capture",
            rustix::fs::MemfdFlags::CLOEXEC | rustix::fs::MemfdFlags::ALLOW_SEALING,
        )
        .map_err(|e| format!("memfd_create: {e}"))?;
        let file = File::from(fd);
        file.set_len(len as u64)
            .map_err(|e| format!("memfd size: {e}"))?;
        // Nobody can shrink it under the mapping (reading past the end of a
        // shrunk memfd is SIGBUS, not an error).
        rustix::fs::fcntl_add_seals(&file, rustix::fs::SealFlags::SHRINK)
            .map_err(|e| format!("memfd seal: {e}"))?;
        // SAFETY: a new read-only shared mapping of the whole file, which is
        // `len` bytes and sealed against shrinking.
        let ptr = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                rustix::mm::ProtFlags::READ,
                rustix::mm::MapFlags::SHARED,
                &file,
                0,
            )
        }
        .map_err(|e| format!("mmap: {e}"))?;
        let map = Mapping {
            ptr: std::ptr::NonNull::new(ptr.cast()).ok_or("mmap returned null")?,
            len,
        };
        let seg = conn
            .generate_id()
            .map_err(|e| format!("X id for the shm segment: {e}"))?;
        // read_only = false: the server writes the images into it.
        conn.shm_attach_fd(seg, std::os::fd::OwnedFd::from(file), false)
            .map_err(|e| format!("ShmAttachFd: {e}"))?
            .check()
            .map_err(|e| format!("ShmAttachFd: {e:?}"))?;
        Ok(Self { seg, map })
    }

    pub fn len(&self) -> usize {
        self.map.len
    }

    /// The segment's bytes. Read them only after a `ShmGetImage` reply and
    /// before the next request: the server writes only in between.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping is `len` readable bytes and lives as long as
        // `self`, which the returned slice borrows.
        unsafe { std::slice::from_raw_parts(self.map.ptr.as_ptr(), self.map.len) }
    }

    /// Detach from the server (the mapping goes with `self`).
    pub fn detach(self, conn: &impl Connection) {
        let _ = conn.shm_detach(self.seg);
    }
}
