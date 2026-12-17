//! Bytes and allocations per 1920x1080 frame for the window-capture buffer
//! steps and the last-frame bookkeeping of V4L2 and the portal, as they were
//! (`legacy_*`: the old steps on plain `Vec`s, kept here as the reference) and
//! as they are (the real `FramePool`, `Transform::upright`, `FrameData`).
//! The numbers need no compositor or device: a memfd stands in for the shm
//! buffer. Linux only (`/proc/loadavg`).
//!
//! ```sh
//! nix develop -c cargo run --release -p iwr-capture --example copy_cost
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(target_os = "linux")]
mod imp {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::fs::File;
    use std::os::unix::fs::FileExt;
    use std::time::{Duration, Instant};

    use iwr_capture::{Frame, FramePool, PixelFormat, SourceKind, Transform};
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

    const W: u32 = 1920;
    const H: u32 = 1080;
    const N: u32 = 60;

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

    /// (bytes per frame, allocations per frame, microseconds per frame).
    fn run(mut one: impl FnMut()) -> (u64, u64, u64) {
        for _ in 0..6 {
            one();
        }
        let (b0, a0, t0) = (BYTES.get(), ALLOCS.get(), Instant::now());
        for _ in 0..N {
            one();
        }
        let us = t0.elapsed().as_micros() as u64 / u64::from(N);
        (
            (BYTES.get() - b0) / u64::from(N),
            (ALLOCS.get() - a0) / u64::from(N),
            us,
        )
    }

    pub fn main() {
        let px: Vec<u8> = (0..W * H)
            .flat_map(|i| [i as u8, (i >> 8) as u8, 0, 255])
            .collect();
        let path = std::env::temp_dir().join(format!("iwr-copy-cost-{}", std::process::id()));
        std::fs::write(&path, &px).unwrap();
        let file = File::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let n = (W * H * 4) as usize;
        let region = Rect::new(100.0, 700.0, 800.0, 200.0);
        let mut rows: Vec<(String, (u64, u64, u64))> = Vec::new();

        for (name, t, crop) in [
            ("window, untransformed", Transform::Normal, None),
            ("window, rotated 90", Transform::Rot90, None),
            (
                "window, untransformed, 800x200 region",
                Transform::Normal,
                Some(region),
            ),
        ] {
            // Before: zeroed vec + pread, apply into a new vec, crop copy,
            // clone into `last` (a plain Vec clone).
            let mut last_old: Vec<u8> = Vec::new();
            let old = run(|| {
                let mut raw = vec![0u8; n];
                file.read_exact_at(&mut raw, 0).unwrap();
                let (data, w, h) = t.inverse().apply(&raw, W, H, W * 4);
                let f = frame(data, w, h);
                let f = match crop {
                    Some(r) => f.crop(r),
                    None => f,
                };
                last_old = f.data.to_vec();
                std::hint::black_box(&f);
            });
            rows.push((format!("{name}: before"), old));
            // After: the real steps.
            let mut pool = FramePool::default();
            let mut last: Option<Frame> = None;
            let new = run(|| {
                let mut raw = pool.take(n);
                file.read_exact_at(&mut raw, 0).unwrap();
                let (data, w, h) = t.inverse().upright(raw, W, H, W * 4, &mut pool);
                let mut f = frame(data, w, h);
                if let Some(r) = crop {
                    f = f.crop_recycling(r, &mut pool);
                }
                pool.keep_last(&mut last, &f);
                std::hint::black_box(&f);
            });
            std::hint::black_box(&last_old);
            rows.push((format!("{name}: after"), new));
        }

        // V4L2 / portal: deliver (clone into `last`) and an idle repeat
        // (clone from `last`, deliver, clone into `last` again).
        let f = frame(px.clone(), W, H);
        let mut last_old: Vec<u8> = f.data.to_vec();
        let old = run(|| {
            let d = last_old.clone();
            last_old = d.clone();
            std::hint::black_box(&d);
        });
        rows.push(("idle repeat (V4L2, portal): before".into(), old));
        let mut pool = FramePool::default();
        let mut last = Some(f);
        let new = run(|| {
            let mut d = last.clone().unwrap();
            d.damage.clear();
            pool.keep_last(&mut last, &d);
            std::hint::black_box(&d);
        });
        rows.push(("idle repeat (V4L2, portal): after".into(), new));

        let load = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        println!(
            "1920x1080 BGRA, {N} frames per row, loadavg {}",
            load.trim()
        );
        for (name, (bytes, allocs, us)) in rows {
            println!("{name:<56} {bytes:>10} B/frame {allocs:>4} allocs/frame {us:>7} us/frame");
        }
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    imp::main();
}
