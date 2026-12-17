//! What the capture thread spends on each frame with the live mirror on: a
//! scripted 1920x1080 card at a steady rate, the real pipeline, and a sink
//! that keeps only the newest mirror picture, as the overlay does. A tracing
//! subscriber times every `capture.frame` span on its own thread (wall time
//! and CPU time from `/proc/thread-self/schedstat`) and a counting allocator
//! counts the allocations made inside it.
//!
//! ```sh
//! nix develop -c cargo run --release -p iwr-pipeline --example capture_cost -- \
//!   [--frames 300] [--fps 30] [--format bgra|rgba]
//! ```
//!
//! Prints one JSON line with the per-frame figures and `/proc/loadavg` (the
//! machine is shared: compare runs taken back to back). No models are
//! needed: OCR fails to start and the capture thread carries on.
//! Linux only (`/proc`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(target_os = "linux")]
mod imp {

    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use iwr_bus::Display;
    use iwr_capture::{
        CaptureCapabilities, CaptureError, CaptureSource, CaptureTarget, Frame, PixelFormat,
        SourceKind, WindowInfo,
    };
    use iwr_core::Rect;
    use iwr_pipeline::{
        CaptureChoice, Pipeline, PipelineConfig, PipelineOutput, Region, TranslatorChoice,
    };
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    const W: u32 = 1920;
    const H: u32 = 1080;

    /// Counts allocations per thread (thread-local, so a subscriber can read the
    /// calling thread's count at a span's enter and exit).
    struct Counting;

    thread_local! {
        static ALLOCS: Cell<u64> = const { Cell::new(0) };
        static BYTES: Cell<u64> = const { Cell::new(0) };
    }

    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = BYTES.try_with(|c| c.set(c.get() + l.size() as u64));
            unsafe { System.alloc(l) }
        }
        unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = BYTES.try_with(|c| c.set(c.get() + l.size() as u64));
            unsafe { System.alloc_zeroed(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            let _ = BYTES.try_with(|c| c.set(c.get() + new as u64));
            unsafe { System.realloc(p, l, new) }
        }
    }

    #[global_allocator]
    static A: Counting = Counting;

    /// The calling thread's on-CPU time, ns.
    fn thread_cpu_ns() -> u64 {
        thread_local! {
            static FILE: Option<std::fs::File> = std::fs::File::open("/proc/thread-self/schedstat").ok();
        }
        FILE.with(|f| {
            let mut buf = [0u8; 96];
            let n = f.as_ref()?.read_at(&mut buf, 0).ok()?;
            let s = std::str::from_utf8(&buf[..n]).ok()?;
            s.split_whitespace().next()?.parse().ok()
        })
        .unwrap_or(0)
    }

    #[derive(Default)]
    struct Cost {
        wall_ns: Vec<u64>,
        cpu_ns: Vec<u64>,
        allocs: Vec<u64>,
        bytes: Vec<u64>,
    }

    struct Timer {
        next: AtomicU64,
        cost: Arc<Mutex<Cost>>,
    }

    thread_local! {
        static ENTER: Cell<(Option<Instant>, u64, u64, u64)> = const { Cell::new((None, 0, 0, 0)) };
    }

    impl Subscriber for Timer {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, span: &Attributes<'_>) -> Id {
            // The low bit says "this is the capture.frame span".
            let n = self.next.fetch_add(1, Ordering::Relaxed) << 1;
            let mine = span.metadata().name() == iwr_core::spans::CAPTURE_FRAME;
            Id::from_u64((n | u64::from(mine)) + 2)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, _: &Event<'_>) {}
        fn enter(&self, id: &Id) {
            if id.into_u64() & 1 == 1 {
                let cpu = thread_cpu_ns();
                let a = ALLOCS.with(Cell::get);
                let b = BYTES.with(Cell::get);
                ENTER.with(|e| e.set((Some(Instant::now()), cpu, a, b)));
            }
        }
        fn exit(&self, id: &Id) {
            if id.into_u64() & 1 == 1 {
                let wall = Instant::now();
                let cpu = thread_cpu_ns();
                let a = ALLOCS.with(Cell::get);
                let b = BYTES.with(Cell::get);
                let (t0, cpu0, a0, b0) = ENTER.with(Cell::get);
                if let Some(t0) = t0
                    && let Ok(mut c) = self.cost.lock()
                {
                    c.wall_ns.push(wall.duration_since(t0).as_nanos() as u64);
                    c.cpu_ns.push(cpu.saturating_sub(cpu0));
                    c.allocs.push(a - a0);
                    c.bytes.push(b - b0);
                }
            }
        }
    }

    /// A card at a steady rate: two pictures that differ everywhere, so the
    /// change gate never settles (no OCR job) and every frame is damaged.
    struct Card {
        pictures: [Vec<u8>; 2],
        format: PixelFormat,
        interval: Duration,
        next_at: Option<Instant>,
        sequence: u64,
        limit: u64,
    }

    impl CaptureSource for Card {
        fn id(&self) -> &'static str {
            "capture-cost"
        }
        fn capabilities(&self) -> CaptureCapabilities {
            CaptureCapabilities {
                window_capture: true,
                excludes_overlay: true,
                ..CaptureCapabilities::default()
            }
        }
        fn list_windows(&mut self) -> Result<Vec<WindowInfo>, CaptureError> {
            Ok(Vec::new())
        }
        fn start(&mut self, _: CaptureTarget, _: u32) -> Result<(), CaptureError> {
            Ok(())
        }
        fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, CaptureError> {
            if self.sequence >= self.limit {
                std::thread::sleep(timeout);
                return Ok(None);
            }
            let now = Instant::now();
            let at = *self.next_at.get_or_insert(now);
            if now < at {
                std::thread::sleep((at - now).min(timeout));
                return Ok(None);
            }
            self.next_at = Some(at + self.interval);
            self.sequence += 1;
            Ok(Some(Frame {
                width: W,
                height: H,
                stride: W * 4,
                format: self.format,
                data: self.pictures[(self.sequence % 2) as usize].clone().into(),
                damage: vec![Rect::new(0.0, 0.0, W as f32, H as f32)],
                damage_exact: true,
                timestamp: iwr_capture::clock::monotonic_now(),
                sequence: self.sequence - 1,
                source: SourceKind::External,
                geometry: None,
            }))
        }
        fn stop(&mut self) {}
        fn source_kind(&self) -> Option<SourceKind> {
            Some(SourceKind::External)
        }
    }

    fn picture(seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..W * H * 4)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    fn arg(name: &str) -> Option<String> {
        let a: Vec<String> = std::env::args().collect();
        a.iter()
            .position(|s| s == name)
            .and_then(|i| a.get(i + 1).cloned())
    }

    /// (mean, p50, p95, max) of a series.
    fn stats(v: &[u64]) -> serde_json::Value {
        let mut s = v.to_vec();
        s.sort_unstable();
        let at = |p: f64| s[((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1];
        let mean = s.iter().sum::<u64>() as f64 / s.len() as f64;
        serde_json::json!({"mean": mean.round(), "p50": at(0.5), "p95": at(0.95), "max": s[s.len() - 1]})
    }

    pub fn main() {
        let frames: u64 = arg("--frames").and_then(|s| s.parse().ok()).unwrap_or(300);
        let fps: f64 = arg("--fps").and_then(|s| s.parse().ok()).unwrap_or(30.0);
        let format = match arg("--format").as_deref() {
            Some("rgba") => PixelFormat::Rgba8,
            _ => PixelFormat::Bgra8,
        };
        let cost = Arc::new(Mutex::new(Cost::default()));
        tracing::subscriber::set_global_default(Timer {
            next: AtomicU64::new(0),
            cost: cost.clone(),
        })
        .expect("a subscriber");
        let empty = std::env::temp_dir().join(format!("iwr-capture-cost-{}", std::process::id()));
        std::fs::create_dir_all(&empty).expect("scratch dir");
        let config = PipelineConfig {
            capture: CaptureChoice::Card,
            card_device: Some("/dev/video-test".into()),
            region: Region::Whole,
            display: Display::Copy,
            translator: TranslatorChoice::Echo,
            translation_memory: None,
            models_dir: Some(empty.clone()),
            ..PipelineConfig::default()
        };
        // The overlay keeps the newest picture and drops the one before.
        let newest: Arc<Mutex<Option<PipelineOutput>>> = Arc::new(Mutex::new(None));
        let lives = Arc::new(AtomicU64::new(0));
        let sink = {
            let (newest, lives) = (newest.clone(), lives.clone());
            Arc::new(move |o: PipelineOutput| {
                if matches!(o, PipelineOutput::LiveFrame { .. }) {
                    lives.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut n) = newest.lock() {
                        *n = Some(o);
                    }
                }
            })
        };
        let source = Card {
            pictures: [picture(1), picture(2)],
            format,
            interval: Duration::from_secs_f64(1.0 / fps),
            next_at: None,
            sequence: 0,
            limit: frames,
        };
        let load_before = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        let pipeline =
            Pipeline::start_with_source(config, sink, Box::new(source)).expect("pipeline");
        let deadline = Instant::now() + Duration::from_secs_f64(frames as f64 / fps + 30.0);
        while cost.lock().map(|c| c.wall_ns.len() as u64).unwrap_or(0) < frames
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        pipeline.stop();
        let load_after = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
        std::fs::remove_dir_all(&empty).ok();
        let c = cost.lock().expect("cost");
        // The first frames place the area and start the mirror: skip a warm-up.
        let skip = 10.min(c.wall_ns.len() / 2);
        let line = serde_json::json!({
            "format": format!("{format:?}"), "width": W, "height": H, "fps": fps,
            "frames_timed": c.wall_ns.len() - skip, "live_frames_sent": lives.load(Ordering::Relaxed),
            "capture_thread_wall_us": stats(&c.wall_ns[skip..].iter().map(|n| n / 1000).collect::<Vec<_>>()),
            "capture_thread_cpu_us": stats(&c.cpu_ns[skip..].iter().map(|n| n / 1000).collect::<Vec<_>>()),
            "allocations_per_frame": stats(&c.allocs[skip..]),
            "bytes_allocated_per_frame": stats(&c.bytes[skip..]),
            "loadavg_before": load_before.trim(), "loadavg_after": load_after.trim(),
        });
        println!("{line}");
    }
}

#[cfg(target_os = "linux")]
fn main() {
    imp::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("capture_cost reads /proc and is Linux-only");
    std::process::exit(2);
}
