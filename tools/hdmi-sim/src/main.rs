//! `iwr-hdmi-sim`: a fake HDMI capture card. It writes synthesized game
//! frames (1920×1080 at 60 fps by default) into a v4l2loopback device as a
//! V4L2 output, so `iwr-capture`'s `V4l2Source` can read them back as if a
//! console were plugged into a capture card.
//!
//! ```text
//! iwr-hdmi-sim --device /dev/video20 [--format yuyv|nv12|mjpeg] [--size 1920x1080] [--fps 60]
//!              [--scene vn|rhythm] [--script FILE] [--images DIR] [--interval-ms 3000 | --stdin] [--static]
//!              [--ticks] [--noise N] [--quality Q] [--quality-jitter J] [--strip-dht]
//!              [--range limited|full] [--matrix 709|601] [--colorimetry explicit|default]
//!              [--duration S] [--frames N] [--workers N] [--log FILE]
//! iwr-hdmi-sim --png-out DIR [--scene …] [--script …] [--size …]   # render the rows to PNG, no device
//! ```
//!
//! - Lines advance every `--interval-ms`, or on stdin (`next` or an empty
//!   line; `row N`; `quit`, or the end of stdin). `--static` never advances
//!   and draws no ticks.
//! - Log (JSON lines, `CLOCK_MONOTONIC` ns taken right after the frame's
//!   `write()` returned, i.e. when the frame is on the "wire"):
//!   `{"event":"line_shown","n","row","text","speaker","frame","mono_ns"}`,
//!   with `--ticks` `{"event":"tick","n","mono_ns"}` for every frame (the
//!   strip shows `n`'s low 16 bits, as `iwr-stimulus --animate-fps` does), and
//!   `start`, `late`, `stop`.
//! - MJPEG: `--quality-jitter` varies the quality per frame and `--noise`
//!   adds ±N to every RGB byte, like a card's rate control and dithering:
//!   consecutive frames of a still picture then differ, as on real cards.
//! - It writes only to v4l2loopback nodes and refuses `/dev/video0` and
//!   `/dev/video1` outright (on the development host those are a webcam).

// The encoders and scenes serve only the Linux simulator.
#[cfg(target_os = "linux")]
mod encode;
#[cfg(target_os = "linux")]
mod scene;

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(match sim::run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("iwr-hdmi-sim: {e}");
            1
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("iwr-hdmi-sim runs only on Linux (v4l2loopback)");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
mod sim {
    use std::collections::{BTreeMap, HashMap, VecDeque};
    use std::io::{BufRead, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use ab_glyph::FontRef;
    use iwr_capture::clock::monotonic_now;
    use iwr_capture::v4l2::{self, Device, sys};
    use serde_json::{Value, json};

    use crate::encode::{self, Encoding, OutFormat};
    use crate::scene::{self, Rgb, SceneKind, ScriptLine};

    struct Args(Vec<String>);

    impl Args {
        fn get(&self, k: &str) -> Option<String> {
            self.0
                .iter()
                .position(|a| a == k)
                .and_then(|i| self.0.get(i + 1).cloned())
        }
        fn flag(&self, k: &str) -> bool {
            self.0.iter().any(|a| a == k)
        }
        fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T, String> {
            match self.get(k) {
                None => Ok(default),
                Some(v) => v.parse().map_err(|_| format!("{k}: bad value {v:?}")),
            }
        }
    }

    struct Log(Mutex<Box<dyn Write + Send>>);

    impl Log {
        fn write(&self, v: Value) {
            let mut w = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = writeln!(w, "{v}");
            let _ = w.flush();
        }
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn pct(v: &mut [f32], p: f64) -> Value {
        if v.is_empty() {
            return Value::Null;
        }
        v.sort_by(f32::total_cmp);
        let i = ((v.len() as f64 - 1.0) * p).round() as usize;
        json!((f64::from(v[i]) * 1000.0).round() / 1000.0)
    }

    fn mono_ns() -> u64 {
        monotonic_now().as_nanos() as u64
    }

    #[derive(Clone, Copy)]
    struct Job {
        n: u64,
        row: usize,
        quality: u8,
    }

    /// A finished frame (its bytes, ms to make it) or why it failed.
    type FrameResult = Result<(Vec<u8>, f32), String>;

    struct Work {
        queue: Mutex<VecDeque<Job>>,
        queue_cv: Condvar,
        done: Mutex<BTreeMap<u64, FrameResult>>,
        done_cv: Condvar,
        quit: AtomicBool,
    }

    struct Config {
        kind: SceneKind,
        w: u32,
        h: u32,
        format: OutFormat,
        enc: Encoding,
        ticks: bool,
        noise: u8,
        strip_dht: bool,
    }

    /// One script row: its picture, and (raw formats without noise) the
    /// picture already encoded, so a frame only re-encodes the tick band.
    struct Cached {
        rgb: Rgb,
        encoded: Option<Vec<u8>>,
    }

    /// Make frame `job.n`: the row's cached scene, the tick strip, noise,
    /// encoding. Returns the bytes and the time it took (ms).
    fn make_frame(
        cfg: &Config,
        font: &FontRef<'_>,
        script: &[ScriptLine],
        cache: &Mutex<HashMap<usize, Arc<Cached>>>,
        job: Job,
    ) -> Result<(Vec<u8>, f32), String> {
        let t = Instant::now();
        let raw = cfg.format != OutFormat::Mjpeg;
        let hit = lock(cache).get(&job.row).cloned();
        let base = match hit {
            Some(b) => b,
            None => {
                let rgb = scene::render(cfg.kind, font, cfg.w, cfg.h, script, job.row);
                let encoded = (raw && cfg.noise == 0).then(|| {
                    let mut v = vec![0u8; encode::raw_size(cfg.format, cfg.w, cfg.h)];
                    encode::encode_rows(cfg.format, &rgb, &cfg.enc, 0, cfg.h, &mut v);
                    v
                });
                let b = Arc::new(Cached { rgb, encoded });
                lock(cache).insert(job.row, b.clone());
                b
            }
        };
        let out = if let Some(enc) = &base.encoded {
            let mut out = enc.clone();
            if cfg.ticks {
                let mut img = base.rgb.clone();
                scene::draw_strip(&mut img, job.n);
                let (y0, y1) = (scene::STRIP_AT.1, scene::STRIP_AT.1 + scene::STRIP_CELL);
                encode::encode_rows(cfg.format, &img, &cfg.enc, y0 & !1, (y1 + 1) & !1, &mut out);
            }
            out
        } else {
            let mut img = base.rgb.clone();
            if cfg.ticks {
                scene::draw_strip(&mut img, job.n);
            }
            encode::add_noise(&mut img, cfg.noise, job.n);
            let mut out = Vec::new();
            if raw {
                out.resize(encode::raw_size(cfg.format, cfg.w, cfg.h), 0);
                encode::encode_rows(cfg.format, &img, &cfg.enc, 0, cfg.h, &mut out);
            } else {
                encode::to_mjpeg(&img, job.quality, cfg.strip_dht, &mut out)?;
            }
            out
        };
        Ok((out, t.elapsed().as_secs_f32() * 1000.0))
    }

    fn find_script(kind: SceneKind) -> Option<PathBuf> {
        let name = match kind {
            SceneKind::Vn => "scripts/e2e/pipeline-vn.txt",
            SceneKind::Rhythm => "scripts/e2e/pipeline-lyrics.txt",
            SceneKind::Images => return None,
        };
        let cwd = std::env::current_dir().ok()?;
        cwd.ancestors().map(|d| d.join(name)).find(|p| p.is_file())
    }

    /// Refuse anything but a v4l2loopback node, and video0/video1 always.
    fn check_device(path: &str) -> Result<PathBuf, String> {
        let (real, info) = v4l2::resolve_device(path)?;
        let node = real
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if node == "video0" || node == "video1" {
            return Err(format!(
                "refusing {}: video0 and video1 are never written to (a real camera on the development host)",
                real.display()
            ));
        }
        match info {
            Some(i) if i.loopback => Ok(real),
            Some(i) => Err(format!(
                "refusing {}: not a v4l2loopback node (driver {:?}, {:?})",
                real.display(),
                i.driver,
                i.name
            )),
            None => Err(format!("refusing {}: not found in sysfs", real.display())),
        }
    }

    fn open_output(
        path: &Path,
        cfg: &Config,
        fps: u32,
        colorimetry_explicit: bool,
    ) -> Result<(Device, Value), String> {
        let dev = Device::open(path, false).map_err(|e| e.to_string())?;
        let caps = dev.query_caps().map_err(|e| e.to_string())?;
        if !caps.video_output() {
            return Err(format!(
                "{} is not a video output now (capabilities {:?}); with exclusive_caps=1 a reader may hold it",
                path.display(),
                caps.names()
            ));
        }
        let (fourcc, bpl, size) = match cfg.format {
            OutFormat::Yuyv => (sys::PIX_FMT_YUYV, cfg.w * 2, cfg.w * cfg.h * 2),
            OutFormat::Nv12 => (sys::PIX_FMT_NV12, cfg.w, cfg.w * cfg.h * 3 / 2),
            OutFormat::Mjpeg => (sys::PIX_FMT_MJPEG, 0, cfg.w * cfg.h * 2),
        };
        let mut pix = sys::v4l2_pix_format {
            width: cfg.w,
            height: cfg.h,
            pixelformat: fourcc,
            field: sys::FIELD_NONE,
            bytesperline: bpl,
            sizeimage: size,
            ..Default::default()
        };
        if colorimetry_explicit {
            if cfg.format == OutFormat::Mjpeg {
                pix.colorspace = sys::COLORSPACE_JPEG;
            } else {
                pix.colorspace = sys::COLORSPACE_REC709;
                pix.ycbcr_enc = if cfg.enc.kr_kb.0 > 0.25 {
                    sys::YCBCR_ENC_601
                } else {
                    sys::YCBCR_ENC_709
                };
                pix.quantization = if cfg.enc.limited {
                    sys::QUANTIZATION_LIM_RANGE
                } else {
                    sys::QUANTIZATION_FULL_RANGE
                };
            }
        }
        let got = dev
            .set_format(sys::BUF_TYPE_VIDEO_OUTPUT, pix)
            .map_err(|e| e.to_string())?;
        let interval = dev
            .set_frame_interval(
                sys::BUF_TYPE_VIDEO_OUTPUT,
                sys::v4l2_fract {
                    numerator: 1,
                    denominator: fps,
                },
            )
            .map_err(|e| e.to_string())?;
        let info = json!({
            "driver": caps.driver, "card": caps.card, "caps": caps.names(),
            "format": sys::fourcc_str(got.pixelformat), "width": got.width, "height": got.height,
            "bytesperline": got.bytesperline, "sizeimage": got.sizeimage,
            "colorspace": got.colorspace, "ycbcr_enc": got.ycbcr_enc, "quantization": got.quantization,
            "interval": interval.map(|i| [i.numerator, i.denominator]),
        });
        if got.pixelformat != fourcc || (got.width, got.height) != (cfg.w, cfg.h) {
            return Err(format!("the device took a different format: {info}"));
        }
        Ok((dev, info))
    }

    pub fn run() -> Result<(), String> {
        let args = Args(std::env::args().skip(1).collect());
        if args.flag("--help") || args.flag("-h") {
            println!("see the module docs in tools/hdmi-sim/src/main.rs");
            return Ok(());
        }
        let kind = match (args.get("--scene").as_deref(), args.get("--images")) {
            (_, Some(_)) | (Some("images"), _) => SceneKind::Images,
            (None | Some("vn"), None) => SceneKind::Vn,
            (Some("rhythm"), None) => SceneKind::Rhythm,
            (Some(s), None) => return Err(format!("--scene vn|rhythm|images, got {s:?}")),
        };
        let (w, h) = match args.get("--size") {
            None => (1920, 1080),
            Some(s) => {
                let (a, b) = s.split_once('x').ok_or("--size WxH")?;
                (
                    a.parse().map_err(|_| "--size WxH")?,
                    b.parse().map_err(|_| "--size WxH")?,
                )
            }
        };
        if w % 2 != 0 || h % 2 != 0 || w == 0 || h == 0 {
            return Err("--size must be even".into());
        }
        let format = match args.get("--format") {
            None => OutFormat::Yuyv,
            Some(f) => OutFormat::parse(&f).ok_or("--format yuyv|nv12|mjpeg")?,
        };
        let enc = Encoding {
            kr_kb: match args.get("--matrix").as_deref() {
                None | Some("709") => (0.2126, 0.0722),
                Some("601") => (0.299, 0.114),
                Some(m) => return Err(format!("--matrix 709|601, got {m:?}")),
            },
            limited: match args.get("--range").as_deref() {
                None | Some("limited") => true,
                Some("full") => false,
                Some(r) => return Err(format!("--range limited|full, got {r:?}")),
            },
        };
        let static_scene = args.flag("--static");
        let cfg = Config {
            kind,
            w,
            h,
            format,
            enc,
            ticks: args.flag("--ticks") && !static_scene,
            noise: args.num("--noise", 0u8)?,
            strip_dht: args.flag("--strip-dht"),
        };
        let script_path = match kind {
            SceneKind::Images => None,
            _ => args
                .get("--script")
                .map(PathBuf::from)
                .or_else(|| find_script(kind)),
        };
        let script = match (&script_path, kind) {
            (_, SceneKind::Images) => {
                let dir = args
                    .get("--images")
                    .ok_or("--scene images needs --images DIR")?;
                scene::image_rows(std::path::Path::new(&dir))?
            }
            (Some(p), _) => scene::parse_script(
                &std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
            ),
            (None, _) => vec![ScriptLine {
                speaker: Some("葵".into()),
                text: "雨がやっと止んだね。川沿いを歩いて帰ろうか？".into(),
            }],
        };
        if script.is_empty() {
            return Err("the script has no lines (or the folder no PNG/JPEG images)".into());
        }
        let font_path = std::env::var("IWR_FONT_REGULAR")
            .map_err(|_| "IWR_FONT_REGULAR (Noto Sans CJK) is not set; source the dev shell or .cache/vm/kde/devenv.sh")?;
        let font_bytes = std::fs::read(&font_path).map_err(|e| format!("{font_path}: {e}"))?;
        let font = FontRef::try_from_slice(&font_bytes).map_err(|e| format!("{font_path}: {e}"))?;

        if let Some(dir) = args.get("--png-out") {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
            for row in 0..script.len() {
                let mut img = scene::render(kind, &font, w, h, &script, row);
                if args.flag("--ticks") {
                    scene::draw_strip(&mut img, 0);
                }
                let p = format!("{dir}/row-{row:02}.png");
                image::RgbImage::from_raw(w, h, img.data)
                    .ok_or("bad image size")?
                    .save(&p)
                    .map_err(|e| format!("{p}: {e}"))?;
                println!("{p}");
            }
            return Ok(());
        }

        let fps: u32 = args.num("--fps", 60)?;
        let interval_ms: u64 = args.num("--interval-ms", 3000)?;
        let duration: f64 = args.num("--duration", 0.0)?;
        let max_frames: u64 = args.num("--frames", 0)?;
        let quality: u8 = args.num("--quality", 85)?;
        let jitter: u8 = args.num("--quality-jitter", 0)?;
        let workers: usize =
            args.num("--workers", if format == OutFormat::Mjpeg { 6 } else { 2 })?;
        let device = args
            .get("--device")
            .ok_or("--device /dev/videoN (a v4l2loopback node)")?;
        let path = check_device(&device)?;
        let explicit = args.get("--colorimetry").as_deref() != Some("default");
        let (dev, info) = open_output(&path, &cfg, fps.max(1), explicit)?;
        let log = Log(Mutex::new(match args.get("--log") {
            Some(p) => Box::new(std::fs::File::create(&p).map_err(|e| format!("{p}: {e}"))?),
            None => Box::new(std::io::stdout()),
        }));
        log.write(json!({
            "event": "start", "device": path, "format": format.name(), "output": info, "fps": fps, "scene": format!("{kind:?}"),
            "script": script_path, "rows": script.len(), "ticks": cfg.ticks, "noise": cfg.noise,
            "quality": quality, "quality_jitter": jitter, "strip_dht": cfg.strip_dht,
            "range": if enc.limited { "limited" } else { "full" }, "kr_kb": [enc.kr_kb.0, enc.kr_kb.1],
            "colorimetry": if explicit { "explicit" } else { "default" },
            "interval_ms": interval_ms, "static": static_scene, "stdin": args.flag("--stdin"),
            "workers": workers, "mono_ns": mono_ns(),
        }));

        // Row control: on a schedule, or from stdin.
        let row = Arc::new(AtomicUsize::new(0));
        let quit = Arc::new(AtomicBool::new(false));
        let use_stdin = args.flag("--stdin");
        if use_stdin {
            let (row, quit) = (row.clone(), quit.clone());
            std::thread::spawn(move || {
                // The end of stdin quits too: a test script that ends (or
                // kills only its wrapper shell) never leaves the device held.
                let mut lines = std::io::stdin().lock().lines();
                loop {
                    let Some(Ok(line)) = lines.next() else {
                        quit.store(true, Ordering::Relaxed);
                        break;
                    };
                    let l = line.trim();
                    if l == "quit" {
                        quit.store(true, Ordering::Relaxed);
                        break;
                    } else if let Some(n) =
                        l.strip_prefix("row ").and_then(|n| n.trim().parse().ok())
                    {
                        row.store(n, Ordering::Relaxed);
                    } else {
                        row.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        let period = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
        let row_for = |n: u64| -> usize {
            if static_scene {
                0
            } else if use_stdin {
                row.load(Ordering::Relaxed) % script.len()
            } else {
                let ms = (n as f64 * period.as_secs_f64() * 1000.0) as u64;
                // --interval-ms 0: never advance.
                ms.checked_div(interval_ms).unwrap_or(0) as usize % script.len()
            }
        };
        let work = Work {
            queue: Mutex::new(VecDeque::new()),
            queue_cv: Condvar::new(),
            done: Mutex::new(BTreeMap::new()),
            done_cv: Condvar::new(),
            quit: AtomicBool::new(false),
        };
        let cache: Mutex<HashMap<usize, Arc<Cached>>> = Mutex::new(HashMap::new());

        let result = std::thread::scope(|s| -> Result<Value, String> {
            for _ in 0..workers.max(1) {
                s.spawn(|| {
                    loop {
                        let job = {
                            let mut q = lock(&work.queue);
                            loop {
                                if work.quit.load(Ordering::Relaxed) {
                                    return;
                                }
                                if let Some(j) = q.pop_front() {
                                    break j;
                                }
                                q = work
                                    .queue_cv
                                    .wait(q)
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                            }
                        };
                        let r = make_frame(&cfg, &font, &script, &cache, job);
                        work.done
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .insert(job.n, r);
                        work.done_cv.notify_all();
                    }
                });
            }
            let depth = (workers.max(1) * 2) as u64;
            let mut dispatched = 0u64;
            let mut rows: VecDeque<usize> = VecDeque::new();
            let mut last_row: Option<usize> = None;
            let (mut shown, mut late, mut short_writes) = (0u64, 0u64, 0u64);
            let mut max_late_ms = 0.0f64;
            let mut bytes_total = 0u64;
            let mut encode_ms: Vec<f32> = Vec::new();
            let t0 = Instant::now() + Duration::from_millis(300);
            let end = (duration > 0.0).then(|| t0 + Duration::from_secs_f64(duration));
            let mut n = 0u64;
            let r = loop {
                if quit.load(Ordering::Relaxed)
                    || (max_frames > 0 && n >= max_frames)
                    || end.is_some_and(|e| Instant::now() >= e)
                {
                    break Ok(());
                }
                while dispatched < n + depth {
                    let r = row_for(dispatched);
                    let q = if jitter > 0 {
                        let j = i64::from(jitter);
                        let k =
                            (dispatched.wrapping_mul(2_654_435_761) >> 7) as i64 % (2 * j + 1) - j;
                        (i64::from(quality) + k).clamp(1, 100) as u8
                    } else {
                        quality
                    };
                    lock(&work.queue).push_back(Job {
                        n: dispatched,
                        row: r,
                        quality: q,
                    });
                    work.queue_cv.notify_one();
                    rows.push_back(r);
                    dispatched += 1;
                }
                let frame = {
                    let mut d = work
                        .done
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        if let Some(f) = d.remove(&n) {
                            break f;
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break Err(format!("frame {n} was not ready within 10 s"));
                        }
                        d = work
                            .done_cv
                            .wait_timeout(d, left)
                            .map(|(g, _)| g)
                            .unwrap_or_else(|e| e.into_inner().0);
                    }
                };
                let frame = match frame {
                    Ok((f, ms)) => {
                        encode_ms.push(ms);
                        f
                    }
                    Err(e) => break Err(e),
                };
                let due = t0 + period * (n as u32);
                let now = Instant::now();
                if now < due {
                    std::thread::sleep(due - now);
                } else {
                    let by = (now - due).as_secs_f64() * 1000.0;
                    if by > period.as_secs_f64() * 1000.0 {
                        late += 1;
                        max_late_ms = max_late_ms.max(by);
                        if late <= 20 || late % 600 == 0 {
                            log.write(json!({"event": "late", "n": n, "by_ms": (by * 1000.0).round() / 1000.0}));
                        }
                    }
                }
                let written = match dev.write_frame(&frame) {
                    Ok(k) => k,
                    Err(e) => break Err(e.to_string()),
                };
                let t = mono_ns();
                bytes_total += written as u64;
                if written < frame.len() {
                    short_writes += 1;
                }
                if cfg.ticks {
                    log.write(json!({"event": "tick", "n": n, "mono_ns": t}));
                }
                let r = rows.pop_front().unwrap_or(0);
                if last_row != Some(r) {
                    let l = &script[r % script.len()];
                    log.write(json!({
                        "event": "line_shown", "n": shown, "row": r, "text": l.text,
                        "speaker": l.speaker, "frame": n, "mono_ns": t,
                    }));
                    shown += 1;
                    last_row = Some(r);
                }
                n += 1;
            };
            work.quit.store(true, Ordering::Relaxed);
            work.queue_cv.notify_all();
            r?;
            let secs = t0.elapsed().as_secs_f64();
            Ok(json!({
                "event": "stop", "frames": n, "seconds": (secs * 1000.0).round() / 1000.0,
                "fps": if secs > 0.0 { ((n as f64 / secs) * 100.0).round() / 100.0 } else { 0.0 },
                "lines_shown": shown, "late_frames": late, "max_late_ms": (max_late_ms * 1000.0).round() / 1000.0,
                "short_writes": short_writes,
                "make_frame_ms": {
                    "p50": pct(&mut encode_ms.clone(), 0.5), "p95": pct(&mut encode_ms.clone(), 0.95),
                    "max": pct(&mut encode_ms, 1.0),
                },
                "mean_frame_bytes": bytes_total.checked_div(n).unwrap_or(0),
                "loadavg": std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
                "mono_ns": mono_ns(),
            }))
        });
        let stop = result?;
        log.write(stop);
        Ok(())
    }
}
