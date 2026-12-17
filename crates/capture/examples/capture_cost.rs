//! Time, bytes and allocations per frame for getting pixels out of a
//! compositor buffer: the window/output path (`ExtImageCopyCapture::complete`:
//! read the shm buffer, undo the output's transform, crop to a region) and the
//! portal path (`pw::copy_buffer` plus `PortalCapture::convert`: copy out of
//! the mapped PipeWire buffer, crop to the stream's crop).
//!
//! `before` rows run the steps as they were before the fused read (kept here
//! as the reference: pread into a pooled buffer, `Transform::upright`, then
//! `Frame::crop`); `after` rows run the crate's real steps. 1080p and 4K,
//! every `wl_output.transform`, with and without a crop. A memfd stands in for
//! the shm buffer and a mapping of it for the PipeWire buffer, so no
//! compositor is needed. Linux only.
//!
//! ```sh
//! nix develop -c taskset -c 0-3 cargo run --release -p iwr-capture --example capture_cost
//! # one size or path: --size 1080p|4k  --path window|portal  --frames N
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(target_os = "linux")]
mod imp {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    use std::time::{Duration, Instant};

    use iwr_capture::{Frame, FrameData, FramePool, PixelFormat, PixelRect, SourceKind, Transform};
    use iwr_core::Rect;

    struct Counting;
    thread_local! {
        static BYTES: Cell<u64> = const { Cell::new(0) };
        static ALLOCS: Cell<u64> = const { Cell::new(0) };
    }
    fn count(n: usize) {
        let _ = BYTES.try_with(|c| c.set(c.get() + n as u64));
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
    }
    // SAFETY: forwards to the system allocator; the counters are thread-local.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            count(l.size());
            unsafe { System.alloc(l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            count(l.size());
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
            count(new);
            unsafe { System.realloc(p, l, new) }
        }
    }
    #[global_allocator]
    static A: Counting = Counting;

    const ALL: [Transform; 8] = [
        Transform::Normal,
        Transform::Rot90,
        Transform::Rot180,
        Transform::Rot270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];

    /// A memfd holding a `w`x`h` picture, and a read-only mapping of it.
    struct Shm {
        file: File,
        ptr: *mut libc::c_void,
        len: usize,
    }
    impl Shm {
        fn new(w: u32, h: u32) -> Self {
            let px: Vec<u8> = (0..w * h)
                .flat_map(|i| [i as u8, (i >> 8) as u8, (i >> 16) as u8, 255])
                .collect();
            let path =
                std::env::temp_dir().join(format!("iwr-capture-cost-{}", std::process::id()));
            std::fs::write(&path, &px).unwrap();
            let file = File::open(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            // SAFETY: a fresh read-only shared mapping of the whole file.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    px.len(),
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    file.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(ptr, libc::MAP_FAILED);
            Self {
                file,
                ptr,
                len: px.len(),
            }
        }
        fn bytes(&self) -> &[u8] {
            // SAFETY: mapped above, `len` bytes, unmapped only in Drop.
            unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
        }
    }
    impl Drop for Shm {
        fn drop(&mut self) {
            // SAFETY: the mapping made in `new`.
            unsafe { libc::munmap(self.ptr, self.len) };
        }
    }

    fn frame(data: Vec<u8>, w: u32, h: u32) -> Frame {
        Frame {
            width: w,
            height: h,
            stride: w * 4,
            format: PixelFormat::Bgra8,
            data: data.into(),
            damage: vec![Rect::new(0.0, 0.0, w as f32, h as f32)],
            damage_exact: true,
            timestamp: Duration::ZERO,
            sequence: 0,
            source: SourceKind::Window,
            geometry: None,
        }
    }

    /// A dialogue-box region of an upright `w`x`h` frame: 80 % wide, the
    /// lower quarter.
    fn region(w: u32, h: u32) -> Rect {
        Rect::new(
            (w / 10) as f32,
            (h * 65 / 100) as f32,
            (w * 8 / 10) as f32,
            (h / 4) as f32,
        )
    }

    struct Row {
        path: &'static str,
        size: &'static str,
        transform: Transform,
        crop: bool,
        version: &'static str,
        bytes: u64,
        allocs: u64,
        us_median: u64,
        us_p90: u64,
    }

    /// Bytes and allocations per frame (mean) and microseconds per frame
    /// (median, p90) over `n` frames after a warm-up; `one` returns a
    /// checksum so nothing is optimised away.
    fn run(n: usize, mut one: impl FnMut() -> u64) -> (u64, u64, u64, u64) {
        for _ in 0..4 {
            std::hint::black_box(one());
        }
        let (b0, a0) = (BYTES.get(), ALLOCS.get());
        let mut times = Vec::with_capacity(n);
        for _ in 0..n {
            let t = Instant::now();
            std::hint::black_box(one());
            times.push(t.elapsed().as_micros() as u64);
        }
        let (b, a) = (BYTES.get() - b0, ALLOCS.get() - a0);
        times.sort_unstable();
        let n64 = n as u64;
        (b / n64, a / n64, times[n / 2], times[n * 9 / 10])
    }

    fn checksum(f: &Frame) -> u64 {
        let d = &f.data;
        if d.is_empty() {
            return 0;
        }
        u64::from(d[0]) + u64::from(d[d.len() / 2]) + u64::from(d[d.len() - 1]) + d.len() as u64
    }

    /// The window/output path before: pread into a pooled buffer, undo the
    /// transform into another, crop by copying rows.
    fn window_before(
        shm: &Shm,
        w: u32,
        h: u32,
        t: Transform,
        crop: bool,
        pool: &mut FramePool,
        last: &mut Option<Frame>,
    ) -> Frame {
        let inverse = t.inverse();
        let mut raw = pool.take((w * h * 4) as usize);
        shm.file.read_exact_at(&mut raw, 0).unwrap();
        let (data, fw, fh) = inverse.upright(raw, w, h, w * 4, pool);
        let mut f = frame(data, fw, fh);
        if crop {
            f = f.crop_recycling(region(fw, fh), pool);
        }
        pool.keep_last(last, &f);
        f
    }

    /// The portal path before: every buffer copied whole into a new `Vec`,
    /// then the stream's crop copied out of that.
    fn portal_before(shm: &Shm, w: u32, h: u32, crop: bool) -> Frame {
        let src = shm.bytes();
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            data.extend_from_slice(&src[y * (w * 4) as usize..][..(w * 4) as usize]);
        }
        let f = frame(data, w, h);
        if crop { f.crop(region(w, h)) } else { f }
    }

    /// The window/output path now (`ExtImageCopyCapture::complete`): one
    /// read out of the mapped buffer into a pooled buffer, transform undone
    /// and only the region read.
    fn window_after(
        shm: &Shm,
        w: u32,
        h: u32,
        t: Transform,
        crop: bool,
        pool: &mut FramePool,
        last: &mut Option<Frame>,
    ) -> Frame {
        let inverse = t.inverse();
        let (fw, fh) = inverse.output_size(w, h);
        let mut f = frame(Vec::new(), fw, fh);
        let mut rect = PixelRect::whole(fw, fh);
        if crop {
            rect = PixelRect::clamp(region(fw, fh), fw, fh);
            f = f.cropped(rect, FrameData::default());
        }
        f.data = inverse
            .read_region(shm.bytes(), w, h, w * 4, rect, pool)
            .into();
        pool.keep_last(last, &f);
        f
    }

    /// The portal path now (`pw::copy_buffer`, `PortalCapture::convert` and
    /// `deliver`): only the crop copied, into a buffer from the stream's
    /// pool; the frame it replaces goes back to the pool.
    fn portal_after(
        shm: &Shm,
        w: u32,
        h: u32,
        crop: bool,
        pool: &mut FramePool,
        last: &mut Option<Frame>,
    ) -> Frame {
        let rect = if crop {
            PixelRect::clamp(region(w, h), w, h)
        } else {
            PixelRect::whole(w, h)
        };
        let mut data = pool.take(rect.byte_len());
        Transform::Normal.apply_region_into(shm.bytes(), w, h, w * 4, rect, &mut data);
        let full = frame(Vec::new(), w, h);
        let f = if crop {
            full.cropped(rect, data.into())
        } else {
            Frame {
                data: data.into(),
                ..full
            }
        };
        pool.keep_last(last, &f);
        f
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        let arg = |k: &str| {
            args.iter()
                .position(|a| a == k)
                .and_then(|i| args.get(i + 1).cloned())
        };
        let n: usize = arg("--frames").and_then(|s| s.parse().ok()).unwrap_or(30);
        let sizes: Vec<(&'static str, u32, u32)> = [("1080p", 1920, 1080), ("4k", 3840, 2160)]
            .into_iter()
            .filter(|(s, _, _)| arg("--size").is_none_or(|a| a == *s))
            .collect();
        let want = |p: &str| arg("--path").is_none_or(|a| a == p);
        let load_before = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        let mut rows = Vec::new();
        for &(size, w, h) in &sizes {
            let shm = Shm::new(w, h);
            // Each case runs before, then after, back to back, so a change in
            // the machine's load hits both; both must give the same pixels.
            let mut cases: Vec<(&'static str, Transform, bool)> = Vec::new();
            if want("window") {
                for t in ALL {
                    for crop in [false, true] {
                        cases.push(("window", t, crop));
                    }
                }
            }
            if want("portal") {
                for crop in [false, true] {
                    cases.push(("portal", Transform::Normal, crop));
                }
            }
            for (path, t, crop) in cases {
                let mut outputs = Vec::new();
                for version in ["before", "after"] {
                    let mut pool = FramePool::default();
                    let mut last = None;
                    let mut one = || match (path, version) {
                        ("window", "before") => {
                            window_before(&shm, w, h, t, crop, &mut pool, &mut last)
                        }
                        ("window", _) => window_after(&shm, w, h, t, crop, &mut pool, &mut last),
                        (_, "before") => portal_before(&shm, w, h, crop),
                        _ => portal_after(&shm, w, h, crop, &mut pool, &mut last),
                    };
                    let (bytes, allocs, us_median, us_p90) = run(n, || checksum(&one()));
                    outputs.push(one());
                    rows.push(Row {
                        path,
                        size,
                        transform: t,
                        crop,
                        version,
                        bytes,
                        allocs,
                        us_median,
                        us_p90,
                    });
                }
                let (a, b) = (&outputs[0], &outputs[1]);
                assert!(
                    (a.width, a.height) == (b.width, b.height) && a.data == b.data,
                    "{path} {size} {t:?} crop {crop}: before and after differ"
                );
            }
        }
        let load_after = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        println!(
            "{n} frames per row; loadavg before {} / after {}",
            load_before.trim(),
            load_after.trim()
        );
        println!(
            "| path | size | transform | crop | version | B/frame | allocs/frame | median µs | p90 µs |"
        );
        println!("|---|---|---|---|---|---:|---:|---:|---:|");
        for r in rows {
            println!(
                "| {} | {} | {:?} | {} | {} | {} | {} | {} | {} |",
                r.path,
                r.size,
                r.transform,
                if r.crop { "yes" } else { "no" },
                r.version,
                r.bytes,
                r.allocs,
                r.us_median,
                r.us_p90
            );
        }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    imp::main();
}
