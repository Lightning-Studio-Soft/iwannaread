use std::collections::HashMap;
use std::io::Write;
use std::time::{Duration, Instant};

use iwr_capture::geometry::{
    self, ChainProvider, CosmicToplevelProvider, FullscreenProvider, GeometryProvider,
    HyprlandProvider, KwinScriptProvider, NiriProvider, SwayProvider, WindowQuery,
    XWaylandProvider,
};
use iwr_capture::v4l2::{self, V4l2Options};
use iwr_capture::yuv::{YuvMatrix, YuvRange};
use iwr_capture::{
    CaptureSource, CaptureTarget, ExtImageCopyCapture, FileTokenStore, Frame, Pacing, PixelFormat,
    PortalCapture, PortalOptions, SourceKind, V4l2Source, X11Capture, clock,
};
use iwr_core::Rect;
use serde_json::{Value, json};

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
    fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> T {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
    fn rect(&self, k: &str) -> Option<Rect> {
        let v: Vec<f32> = self
            .get(k)?
            .split(',')
            .filter_map(|p| p.trim().parse().ok())
            .collect();
        (v.len() == 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
    }
}

fn refuse_live_session(need_bus: bool) -> Result<(), String> {
    // The KDE test VM (scripts/vm/kde, hostname iwr-kde): its own Plasma
    // session is the one under test. Opt-in, and only on that guest.
    if std::env::var_os("IWR_PROBE_IN_KDE_VM").is_some()
        && std::fs::read_to_string("/etc/hostname").is_ok_and(|h| h.trim() == "iwr-kde")
    {
        return Ok(());
    }
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    if !rt.contains("/iwr-rt") {
        return Err(format!(
            "refusing to run: XDG_RUNTIME_DIR={rt:?} is not an isolated harness session (source <state>/env)"
        ));
    }
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if bus.contains("/run/user/") || (need_bus && bus.is_empty()) {
        return Err(format!(
            "refusing to run: DBUS_SESSION_BUS_ADDRESS={bus:?} is the live session bus"
        ));
    }
    if let Ok(d) = std::env::var("DISPLAY")
        && (d == ":0" || d.starts_with(":0."))
    {
        return Err("refusing to run: DISPLAY=:0 is the live X display".into());
    }
    Ok(())
}

pub fn main() -> i32 {
    let args = Args(std::env::args().skip(1).collect());
    let cmd = args.0.first().cloned().unwrap_or_default();
    let need_bus = matches!(cmd.as_str(), "portal");
    if let Err(e) = refuse_live_session(need_bus) {
        eprintln!("{e}");
        return 3;
    }
    let r = match cmd.as_str() {
        "globals" => globals(),
        "list" => list(&args),
        "window" | "output" | "portal" => capture(&cmd, &args),
        "v4l2" => v4l2_cmd(&args),
        "geometry" => geometry_cmd(&args),
        "locate" => locate(&args),
        "compare" => compare(&args),
        _ => Err(format!(
            "usage: iwr-capture-probe globals|list|window|output|portal|v4l2|geometry|locate|compare ... (got {cmd:?})"
        )),
    };
    match r {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            println!("{}", json!({"error": e}));
            1
        }
    }
}

fn globals() -> Result<Value, String> {
    let g = iwr_capture::probe_ext_capture().map_err(|e| e.to_string())?;
    let chain = geometry::detect_provider();
    Ok(json!({
        "ext_capture": g,
        "ext_window_capture_available": iwr_capture::ext_capture_available(),
        "compositor": chain.compositor(),
        "geometry_order": chain.order(),
        "outputs": geometry::list_outputs().ok(),
    }))
}

fn list(args: &Args) -> Result<Value, String> {
    if args.get("--backend").as_deref() == Some("x11") {
        let mut c = X11Capture::new();
        let w = c.list_windows().map_err(|e| e.to_string())?;
        return serde_json::to_value(w).map_err(|e| e.to_string());
    }
    let mut c = ExtImageCopyCapture::new();
    let w = c.list_windows().map_err(|e| e.to_string())?;
    serde_json::to_value(w).map_err(|e| e.to_string())
}

fn find_window(c: &mut dyn CaptureSource, args: &Args) -> Result<iwr_capture::WindowInfo, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let ws = c.list_windows().map_err(|e| e.to_string())?;
        if let Some(w) = ws.iter().find(|w| {
            args.get("--handle").is_none_or(|h| h == w.handle)
                && args.get("--title").is_none_or(|t| t == w.title)
                && args.get("--app-id").is_none_or(|a| a == w.app_id)
        }) {
            return Ok(w.clone());
        }
        if Instant::now() > deadline {
            return Err(format!("no matching window; have {ws:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn save_png(f: &Frame, path: &str) -> Result<(), String> {
    image::RgbImage::from_raw(f.width, f.height, f.to_rgb8())
        .ok_or("bad frame size")?
        .save(path)
        .map_err(|e| format!("{path}: {e}"))
}

fn load_rgb(path: &str) -> Result<image::RgbImage, String> {
    Ok(image::open(path)
        .map_err(|e| format!("{path}: {e}"))?
        .to_rgb8())
}

fn frame_from_png(path: &str) -> Result<Frame, String> {
    let img = load_rgb(path)?;
    let (w, h) = img.dimensions();
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        data.extend_from_slice(&[p.0[0], p.0[1], p.0[2], 255]);
    }
    Ok(Frame {
        width: w,
        height: h,
        stride: w * 4,
        format: PixelFormat::Rgba8,
        data: data.into(),
        damage: vec![],
        damage_exact: false,
        timestamp: Duration::ZERO,
        sequence: 0,
        source: SourceKind::Output,
        geometry: None,
    })
}

/// Decode the stimulus tick strip: a red guard cell, 16 bit cells and a
/// green guard, `cell` px each, somewhere near the top-left corner (a
/// portal frame may include a title bar above the content).
fn decode_ticks(f: &Frame, cell: f32) -> Option<u32> {
    let red = |p: [u8; 3]| p[0] > 200 && p[1] < 60 && p[2] < 60;
    let green = |p: [u8; 3]| p[1] > 200 && p[0] < 60 && p[2] < 60;
    let span = (cell * 18.0).ceil() as u32;
    for y in 0..f.height.min(200) {
        for x in 0..f.width.min(400) {
            if !red(f.rgb_at(x, y)) {
                continue;
            }
            let cy = (y as f32 + cell / 2.0) as u32;
            let at = |i: u32| {
                let cx = (x as f32 + cell * i as f32 + cell / 2.0) as u32;
                (cx < f.width && cy < f.height).then(|| f.rgb_at(cx, cy))
            };
            if x + span > f.width || !at(17).is_some_and(green) {
                continue;
            }
            let mut n = 0u32;
            for i in 1..=16 {
                let p = at(i)?;
                let l = (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3;
                let bit = match l {
                    0..=60 => 0,
                    196..=255 => 1,
                    _ => return None,
                };
                n = (n << 1) | bit;
            }
            return Some(n);
        }
    }
    None
}

fn read_ticks(path: &str) -> Vec<(u32, u64)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("event").and_then(Value::as_str) == Some("tick"))
        .filter_map(|v| Some((v.get("n")?.as_u64()? as u32, v.get("mono_ns")?.as_u64()?)))
        .collect()
}

fn ref_diff(f: &Frame, reference: &image::RgbImage, region: Option<Rect>) -> i64 {
    if reference.dimensions() != (f.width, f.height) {
        return -1;
    }
    let r = region.unwrap_or(Rect::new(0.0, 0.0, f.width as f32, f.height as f32));
    let (x0, y0) = (r.x.max(0.0) as u32, r.y.max(0.0) as u32);
    let (x1, y1) = (
        (r.right() as u32).min(f.width),
        (r.bottom() as u32).min(f.height),
    );
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if f.rgb_at(x, y) != reference.get_pixel(x, y).0 {
                n += 1;
            }
        }
    }
    n
}

fn pct(v: &[f64], p: f64) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let i = ((s.len() as f64 - 1.0) * p).round() as usize;
    json!((s[i] * 1000.0).round() / 1000.0)
}

fn rect_json(r: &Rect) -> Value {
    json!([r.x, r.y, r.width, r.height])
}

enum Backend {
    Ext(Box<ExtImageCopyCapture>),
    X11(Box<X11Capture>),
    Portal(Box<PortalCapture>),
    V4l2(Box<V4l2Source>),
}

impl Backend {
    fn src(&mut self) -> &mut dyn CaptureSource {
        match self {
            Self::Ext(c) => c.as_mut(),
            Self::X11(c) => c.as_mut(),
            Self::Portal(p) => p.as_mut(),
            Self::V4l2(v) => v.as_mut(),
        }
    }
}

/// Resolve a V4L2 device and apply the probe's safety net: never
/// `/dev/video0` or `/dev/video1` (on the development host they are a
/// webcam, and opening a camera can switch it on), and only v4l2loopback
/// nodes unless `--allow-hardware` is given.
fn check_v4l2_device(args: &Args) -> Result<(String, Value), String> {
    let spec = args
        .get("--device")
        .ok_or("--device /dev/videoN | videoN | NAME")?;
    let (path, info) = v4l2::resolve_device(&spec)?;
    let node = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if node == "video0" || node == "video1" {
        return Err(format!(
            "refusing {}: iwr-capture-probe never opens video0 or video1",
            path.display()
        ));
    }
    let loopback = info.as_ref().is_some_and(|i| i.loopback);
    if !loopback && !args.flag("--allow-hardware") {
        return Err(format!(
            "refusing {}: not a v4l2loopback node ({:?}); pass --allow-hardware to open real hardware",
            path.display(),
            info.as_ref().map(|i| (&i.name, &i.driver))
        ));
    }
    Ok((
        path.to_string_lossy().into_owned(),
        serde_json::to_value(&info).unwrap_or(Value::Null),
    ))
}

fn redact(mut v: Value, show_serial: bool) -> Value {
    if !show_serial && let Some(a) = v.as_array_mut() {
        for d in a {
            let serial = d
                .pointer("/usb/serial")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let Some(u) = d.get_mut("usb").and_then(Value::as_object_mut)
                && u.get("serial").is_some_and(|s| !s.is_null())
            {
                u.insert("serial".into(), json!("(redacted)"));
            }
            // by-id link names embed the serial too.
            if let (Some(s), Some(links)) =
                (serial, d.get_mut("by_id").and_then(Value::as_array_mut))
            {
                for l in links {
                    if let Some(t) = l.as_str() {
                        *l = json!(t.replace(&s, "SERIAL"));
                    }
                }
            }
        }
    }
    v
}

/// `v4l2 list` (sysfs only), `v4l2 info --device D` (opens D: formats),
/// `v4l2 capture --device D [capture options]`.
fn v4l2_cmd(args: &Args) -> Result<Value, String> {
    match args.0.get(1).map(String::as_str) {
        Some("list") => Ok(redact(
            serde_json::to_value(v4l2::list_devices()).map_err(|e| e.to_string())?,
            args.flag("--show-serial"),
        )),
        Some("info") => {
            let (path, info) = check_v4l2_device(args)?;
            let d =
                v4l2::describe_device(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
            let offers: Vec<Value> = d
                .offers
                .iter()
                .map(|o| {
                    json!({
                        "fourcc": v4l2::sys::fourcc_str(o.fourcc), "size": [o.width, o.height],
                        "fps": o.intervals.iter().map(|i| (i.fps() * 1000.0).round() / 1000.0).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let choice = v4l2::choose_format(&d.offers, &v4l2::Preferences::default());
            Ok(json!({
                "device": path, "sysfs": info, "caps": d.caps, "capabilities": d.capabilities,
                "formats": d.formats, "offers": offers, "current": d.current, "would_choose": choice,
            }))
        }
        Some("capture") => capture("v4l2", args),
        other => Err(format!(
            "usage: iwr-capture-probe v4l2 list|info|capture ... (got {other:?})"
        )),
    }
}

fn v4l2_options(args: &Args, pacing: Pacing) -> Result<V4l2Options, String> {
    let mut o = V4l2Options {
        pacing,
        ..V4l2Options::default()
    };
    if let Some(f) = args.get("--format") {
        o.prefs.format = Some(match f.to_ascii_lowercase().as_str() {
            "yuyv" => v4l2::sys::PIX_FMT_YUYV,
            "uyvy" => v4l2::sys::PIX_FMT_UYVY,
            "nv12" => v4l2::sys::PIX_FMT_NV12,
            "mjpeg" | "mjpg" => v4l2::sys::PIX_FMT_MJPEG,
            _ => return Err(format!("--format yuyv|uyvy|nv12|mjpeg, got {f:?}")),
        });
    }
    if let Some(s) = args.get("--size") {
        let (w, h) = s.split_once('x').ok_or("--size WxH")?;
        o.prefs.size = (
            w.parse().map_err(|_| "--size WxH")?,
            h.parse().map_err(|_| "--size WxH")?,
        );
    }
    o.prefs.max_fps = args.num("--device-fps", o.prefs.max_fps);
    o.prefs.min_raw_fps = args.num("--min-raw-fps", o.prefs.min_raw_fps);
    o.change.threshold = args.num("--change-threshold", o.change.threshold);
    o.change.cell = args.num("--change-cell", o.change.cell);
    o.color.range = match args.get("--range").as_deref() {
        None => None,
        Some("limited") => Some(YuvRange::Limited),
        Some("full") => Some(YuvRange::Full),
        Some(r) => return Err(format!("--range limited|full, got {r:?}")),
    };
    o.color.matrix = match args.get("--matrix").as_deref() {
        None => None,
        Some("709") => Some(YuvMatrix::Bt709),
        Some("601") => Some(YuvMatrix::Bt601),
        Some(m) => return Err(format!("--matrix 709|601, got {m:?}")),
    };
    Ok(o)
}

/// Per-pixel difference between two frames of equal size, all channels:
/// (max, mean, fraction > 8, fraction > 16).
fn pixel_noise(a: &Frame, b: &Frame) -> Option<(u8, f64, f64, f64)> {
    if (a.width, a.height) != (b.width, b.height) {
        return None;
    }
    let (mut max, mut sum, mut gt8, mut gt16, mut n) = (0u8, 0u64, 0u64, 0u64, 0u64);
    for y in 0..a.height {
        for x in 0..a.width {
            let (p, q) = (a.rgb_at(x, y), b.rgb_at(x, y));
            for k in 0..3 {
                let d = p[k].abs_diff(q[k]);
                max = max.max(d);
                sum += u64::from(d);
                gt8 += u64::from(d > 8);
                gt16 += u64::from(d > 16);
                n += 1;
            }
        }
    }
    let n = n.max(1) as f64;
    Some((max, sum as f64 / n, gt8 as f64 / n, gt16 as f64 / n))
}

fn ms_pcts(v: &[f32]) -> Value {
    let v: Vec<f64> = v.iter().map(|&x| f64::from(x)).collect();
    json!({"p50": pct(&v, 0.5), "p95": pct(&v, 0.95), "max": pct(&v, 1.0), "n": v.len()})
}

/// The V4L2 stats with the per-frame arrays folded into percentiles and
/// the delta histogram into its non-zero buckets.
fn v4l2_summary(s: &v4l2::V4l2Stats) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        for k in [
            "signature_ms",
            "convert_ms",
            "decode_ms",
            "dequeue_lag_ms",
            "wait_ms",
            "delta_histogram",
        ] {
            o.remove(k);
        }
        o.insert("signature_ms".into(), ms_pcts(&s.signature_ms));
        o.insert("convert_ms".into(), ms_pcts(&s.convert_ms));
        o.insert("decode_ms".into(), ms_pcts(&s.decode_ms));
        o.insert("dequeue_lag_ms".into(), ms_pcts(&s.dequeue_lag_ms));
        o.insert("wait_ms".into(), ms_pcts(&s.wait_ms));
        let hist: serde_json::Map<String, Value> = s
            .delta_histogram
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .map(|(d, n)| (d.to_string(), json!(n)))
            .collect();
        o.insert("max_cell_delta_histogram".into(), Value::Object(hist));
    }
    v
}

/// Did every line change produce exactly one changed frame? Lines shown
/// while capturing (and at least 500 ms before it ended) count; changed
/// frames after the session's first one are attributed to the latest
/// line shown before them: the first is that line's detection, any more
/// are false changes (noise).
fn lines_report(lines: &[(u64, u64, String)], rows: &[Value]) -> Value {
    let get = |r: &Value, k: &str| r.get(k).and_then(Value::as_u64).unwrap_or(0);
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return json!({"error": "no frames"});
    };
    let (first_ns, last_ns) = (get(first, "delivered_ns"), get(last, "delivered_ns"));
    let changed: Vec<(u64, u64)> = rows
        .iter()
        .skip(1)
        .filter(|r| r.get("idle").and_then(Value::as_bool) == Some(false))
        .map(|r| (get(r, "delivered_ns"), get(r, "timestamp_ns")))
        .collect();
    let mut buckets: HashMap<usize, Vec<(u64, u64)>> = HashMap::new();
    let mut unattributed = 0usize;
    for c in &changed {
        match lines.iter().rposition(|l| l.1 <= c.0) {
            Some(i) => buckets.entry(i).or_default().push(*c),
            None => unattributed += 1,
        }
    }
    let (mut lat, mut ts_lag, mut missed, mut detected, mut in_window) =
        (vec![], vec![], vec![], 0usize, 0usize);
    let mut extra = unattributed;
    for (i, l) in lines.iter().enumerate() {
        let frames = buckets.get(&i).map(Vec::as_slice).unwrap_or(&[]);
        let counted = l.1 >= first_ns && l.1 + 500_000_000 <= last_ns;
        if !counted {
            // Shown before capture began (the first frame covers it) or too
            // close to the end: any changed frame here is extra or unknown.
            if l.1 < first_ns {
                extra += frames.len();
            }
            continue;
        }
        in_window += 1;
        match frames.first() {
            Some((d, t)) => {
                detected += 1;
                extra += frames.len() - 1;
                lat.push((d - l.1) as f64 / 1e6);
                ts_lag.push((*t as f64 - l.1 as f64) / 1e6);
            }
            None => missed.push(json!({"n": l.0, "text": l.2})),
        }
    }
    json!({
        "lines_logged": lines.len(), "in_window": in_window, "detected": detected,
        "missed": missed, "extra_changed_frames": extra,
        "line_to_delivered_ms": {"p50": pct(&lat, 0.5), "p95": pct(&lat, 0.95), "max": pct(&lat, 1.0), "n": lat.len()},
        "line_to_buffer_timestamp_ms": {"p50": pct(&ts_lag, 0.5), "max": pct(&ts_lag, 1.0)},
    })
}

/// `line_shown` events of a simulator or stimulus log: (n, mono_ns, text).
fn read_lines(path: &str) -> Vec<(u64, u64, String)> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("event").and_then(Value::as_str) == Some("line_shown"))
        .filter_map(|v| {
            Some((
                v.get("n")?.as_u64()?,
                v.get("mono_ns")?.as_u64()?,
                v.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            ))
        })
        .collect()
}

fn capture(cmd: &str, args: &Args) -> Result<Value, String> {
    let max_fps: u32 = args.num("--max-fps", 30);
    let idle_ms: u64 = args.num("--idle-ms", 1000);
    let pacing = Pacing {
        max_fps,
        idle_interval: (idle_ms > 0).then(|| Duration::from_millis(idle_ms)),
    };
    let mut target_info = Value::Null;
    let mut backend: Backend;
    let t_start = Instant::now();
    // Kept open for the whole capture (`--own-window`).
    let _own = match args.get("--own-window") {
        Some(spec) => Some(own_window(&spec)?),
        None => None,
    };
    match cmd {
        "window" | "output" if args.get("--backend").as_deref() == Some("x11") => {
            let mut c = X11Capture::with_pacing(pacing);
            if args.flag("--no-geometry") {
                c.set_geometry_provider(None);
            }
            if let Some(ms) = args
                .get("--geometry-interval-ms")
                .and_then(|v| v.parse().ok())
            {
                c.set_geometry_interval(Duration::from_millis(ms));
            }
            let pids: Vec<u32> = args
                .0
                .windows(2)
                .filter(|w| w[0] == "--mask-pid")
                .filter_map(|w| w[1].parse().ok())
                .collect();
            if !pids.is_empty() {
                c.set_masked_pids(pids);
            }
            let target = if cmd == "window" {
                let w = find_window(&mut c, args)?;
                target_info = serde_json::to_value(&w).map_err(|e| e.to_string())?;
                match args.rect("--region") {
                    Some(region) => CaptureTarget::WindowRegion {
                        handle: w.handle,
                        region,
                    },
                    None => CaptureTarget::Window { handle: w.handle },
                }
            } else {
                CaptureTarget::Output {
                    name: args.get("--name").unwrap_or_default(),
                }
            };
            c.start(target, max_fps).map_err(|e| e.to_string())?;
            backend = Backend::X11(Box::new(c));
        }
        "window" | "output" => {
            let mut c = ExtImageCopyCapture::with_pacing(pacing);
            if args.flag("--no-geometry") {
                c.set_geometry_provider(None);
            }
            if let Some(ms) = args
                .get("--geometry-interval-ms")
                .and_then(|v| v.parse().ok())
            {
                c.set_geometry_interval(Duration::from_millis(ms));
            }
            let target = if cmd == "window" {
                let w = find_window(&mut c, args)?;
                target_info = serde_json::to_value(&w).map_err(|e| e.to_string())?;
                match args.rect("--region") {
                    Some(region) => CaptureTarget::WindowRegion {
                        handle: w.handle,
                        region,
                    },
                    None => CaptureTarget::Window { handle: w.handle },
                }
            } else {
                CaptureTarget::Output {
                    name: args.get("--name").unwrap_or_default(),
                }
            };
            c.start(target, max_fps).map_err(|e| e.to_string())?;
            backend = Backend::Ext(Box::new(c));
        }
        "v4l2" => {
            let (device, sysfs) = check_v4l2_device(args)?;
            let mut v = V4l2Source::with_options(v4l2_options(args, pacing)?);
            v.start(
                CaptureTarget::Device {
                    device: device.clone(),
                },
                max_fps,
            )
            .map_err(|e| e.to_string())?;
            target_info = json!({"device": device, "sysfs": sysfs});
            backend = Backend::V4l2(Box::new(v));
        }
        _ => {
            let dir = args.get("--token-dir").ok_or("--token-dir DIR")?;
            let key = args.get("--restore-key").ok_or("--restore-key KEY")?;
            let mut p = PortalCapture::new(
                Box::new(FileTokenStore::new(dir)),
                PortalOptions {
                    app_id: args.get("--app-id"),
                    pacing,
                    allow_monitor: !args.flag("--window-only"),
                    ..PortalOptions::default()
                },
            );
            if args.get("--window-title").is_some() || args.get("--window-app-id").is_some() {
                p.set_window_query(Some(WindowQuery {
                    title: args.get("--window-title"),
                    app_id: args.get("--window-app-id"),
                    ..WindowQuery::default()
                }));
            }
            eprintln!("[{:.3}] Start sent", t_start.elapsed().as_secs_f64());
            let r = p.start(
                CaptureTarget::Picked {
                    restore_key: key.clone(),
                },
                max_fps,
            );
            eprintln!(
                "[{:.3}] Start answered: {}",
                t_start.elapsed().as_secs_f64(),
                r.as_ref().map_or_else(|e| e.to_string(), |()| "ok".into())
            );
            r.map_err(|e| e.to_string())?;
            target_info = json!({"restore_key": key});
            backend = Backend::Portal(Box::new(p));
        }
    }
    let started_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let frames_wanted: u64 = args.num("--frames", u64::MAX);
    let duration = Duration::from_secs_f64(args.num("--duration", 5.0));
    let per_call = Duration::from_secs_f64(args.num("--timeout", 2.0));
    let reference = match args.get("--reference") {
        Some(p) => Some(load_rgb(&p)?),
        None => None,
    };
    let ref_region = args.rect("--reference-region");
    let png_every: u64 = args.num("--png-every", 0);
    let mut log = match args.get("--log") {
        Some(p) => Some(std::fs::File::create(&p).map_err(|e| format!("{p}: {e}"))?),
        None => None,
    };
    let ticks = args.get("--ticks");
    let deadline = Instant::now() + duration;
    let mut rows: Vec<Value> = vec![];
    let mut prev: Option<Frame> = None;
    let mut first: Option<Frame> = None;
    let mut delivered: Vec<(Duration, Frame)> = vec![];
    let mut error = None;
    while (rows.len() as u64) < frames_wanted && Instant::now() < deadline {
        let left = deadline
            .saturating_duration_since(Instant::now())
            .min(per_call);
        let f = match backend.src().next_frame(left) {
            Ok(Some(f)) => f,
            Ok(None) => continue,
            Err(e) => {
                error = Some(e.to_string());
                break;
            }
        };
        let now = clock::monotonic_now();
        let t_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        // Wall clock, to line frames up with commands a script ran
        // (`$EPOCHREALTIME`).
        let wall_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        // Capture cards always report whole-frame damage: the exact pixel
        // comparison would only slow the loop down (and skew latency).
        let (covered, changed) = match (&prev, cmd) {
            (_, "v4l2") | (None, _) => (true, None),
            (Some(p), _) => f.damage_covers_changes(p),
        };
        let noise = if args.flag("--noise-stats") {
            prev.as_ref().and_then(|p| pixel_noise(&f, p))
        } else {
            None
        };
        if !f.damage.is_empty()
            && let Some(dir) = args.get("--png-changed")
            && rows
                .iter()
                .filter(|r| r.get("idle") == Some(&json!(false)))
                .count()
                < args.num("--png-changed-max", 20)
        {
            save_png(&f, &format!("{dir}/changed-{:04}.png", f.sequence))?;
        }
        let cell = 12.0 * f.geometry.as_ref().map_or(1.0, |g| g.scale_x);
        let tick = ticks.as_ref().and_then(|_| decode_ticks(&f, cell));
        let area: f32 = f.damage.iter().fold(0.0, |a, d| a + d.width * d.height);
        let row = json!({
            "seq": f.sequence,
            "t_ms": (t_ms * 1000.0).round() / 1000.0,
            "wall_ms": (wall_ms * 1000.0).round() / 1000.0,
            "size": [f.width, f.height],
            "source": f.source,
            "delivered_ns": now.as_nanos() as u64,
            "timestamp_ns": f.timestamp.as_nanos() as u64,
            "present_to_delivered_ms": (now.saturating_sub(f.timestamp).as_secs_f64() * 1e6).round() / 1e3,
            "idle": f.damage.is_empty(),
            "damage": f.damage.iter().map(rect_json).collect::<Vec<_>>(),
            "damage_exact": f.damage_exact,
            "damage_area": area,
            "changed_bbox": changed.as_ref().map(rect_json),
            "damage_covers_change": covered,
            "tick": tick,
            "noise": noise.map(|(max, mean, gt8, gt16)| json!({
                "max": max, "mean": (mean * 1000.0).round() / 1000.0,
                "frac_gt8": gt8, "frac_gt16": gt16,
            })),
            "ref_diff": reference.as_ref().map(|r| ref_diff(&f, r, ref_region)),
            "geometry": f.geometry.as_ref().map(|g| json!({
                "logical": rect_json(&g.logical), "content": rect_json(&g.content),
                "scale": [g.scale_x, g.scale_y], "provider": g.provider, "output": g.output,
                "fullscreen": g.fullscreen,
                "age_ms": (now.saturating_sub(g.measured_at).as_secs_f64() * 1e6).round() / 1e3,
                "measured_wall_ms": ((wall_ms - now.saturating_sub(g.measured_at).as_secs_f64() * 1e3) * 1e3).round() / 1e3,
            })),
        });
        if png_every > 0
            && f.sequence % png_every == 0
            && let Some(dir) = args.get("--png-dir")
        {
            save_png(&f, &format!("{dir}/frame-{:04}.png", f.sequence))?;
        }
        rows.push(row);
        if first.is_none() {
            first = Some(f.clone());
        }
        delivered.push((now, f.clone()));
        if delivered.len() > 2 {
            delivered.remove(0);
        }
        prev = Some(f);
    }
    let caps = backend.src().capabilities();
    let kind = backend.src().source_kind();
    let excludes = backend.src().excludes_overlays();
    let (stats, geometry_queries, geometry_error) = match &backend {
        Backend::Ext(c) => (
            serde_json::to_value(c.stats()).unwrap_or(Value::Null),
            Some(c.geometry_queries()),
            c.geometry_error().map(str::to_string),
        ),
        Backend::X11(c) => (
            serde_json::to_value(c.stats()).unwrap_or(Value::Null),
            None,
            c.geometry_error().map(str::to_string),
        ),
        Backend::Portal(p) => (
            serde_json::to_value(p.stats()).unwrap_or(Value::Null),
            None,
            None,
        ),
        Backend::V4l2(v) => (v4l2_summary(&v.stats()), None, None),
    };
    backend.src().stop();
    drop(backend);
    // Tick latency, now that the game's log holds every tick.
    let tick_log = ticks.as_deref().map(read_ticks).unwrap_or_default();
    let mut by_n: HashMap<u32, Vec<u64>> = HashMap::new();
    for (n, t) in &tick_log {
        by_n.entry(*n).or_default().push(*t);
    }
    let mut tick_lat = vec![];
    for r in rows.iter_mut() {
        let (Some(n), Some(d)) = (
            r.get("tick").and_then(Value::as_u64),
            r.get("delivered_ns").and_then(Value::as_u64),
        ) else {
            continue;
        };
        if r.get("idle").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(t) = by_n
            .get(&(n as u32))
            .and_then(|v| v.iter().copied().filter(|&t| t <= d).max())
        {
            let ms = (d - t) as f64 / 1e6;
            r["tick_latency_ms"] = json!((ms * 1000.0).round() / 1000.0);
            tick_lat.push(ms);
        }
    }
    if let Some(l) = log.as_mut() {
        for r in &rows {
            let _ = writeln!(l, "{r}");
        }
    }
    if let (Some(p), Some(f)) = (args.get("--png-first"), &first) {
        save_png(f, &p)?;
    }
    if let (Some(p), Some(f)) = (args.get("--png-last"), &prev) {
        save_png(f, &p)?;
    }
    let damaged: Vec<&Value> = rows
        .iter()
        .filter(|r| r.get("idle").and_then(Value::as_bool) == Some(false))
        .collect();
    let times: Vec<f64> = damaged
        .iter()
        .filter_map(|r| r.get("t_ms").and_then(Value::as_f64))
        .collect();
    let intervals: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let span_s = match (times.first(), times.last()) {
        (Some(a), Some(b)) if b > a => (b - a) / 1000.0,
        _ => 0.0,
    };
    let p2d: Vec<f64> = damaged
        .iter()
        .skip(1)
        .filter_map(|r| r.get("present_to_delivered_ms").and_then(Value::as_f64))
        .collect();
    let distinct_ticks: std::collections::BTreeSet<u64> = rows
        .iter()
        .filter_map(|r| r.get("tick").and_then(Value::as_u64))
        .collect();
    let ticks_in_window = match (rows.first(), rows.last()) {
        (Some(a), Some(b)) => {
            let (a, b) = (
                a.get("delivered_ns").and_then(Value::as_u64).unwrap_or(0),
                b.get("delivered_ns").and_then(Value::as_u64).unwrap_or(0),
            );
            tick_log.iter().filter(|(_, t)| *t >= a && *t <= b).count()
        }
        _ => 0,
    };
    let misses = rows
        .iter()
        .filter(|r| r.get("damage_covers_change").and_then(Value::as_bool) == Some(false))
        .count();
    let ref_max = rows
        .iter()
        .filter_map(|r| r.get("ref_diff").and_then(Value::as_i64))
        .max();
    let noise_max = rows
        .iter()
        .filter_map(|r| r.pointer("/noise/max").and_then(Value::as_u64))
        .max();
    let noise_mean: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.pointer("/noise/mean").and_then(Value::as_f64))
        .collect();
    let lines = args
        .get("--lines")
        .map(|p| lines_report(&read_lines(&p), &rows));
    let loadavg = std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
    Ok(json!({
        "command": cmd,
        "target": target_info,
        "start_ms": (started_ms * 1000.0).round() / 1000.0,
        "frames": rows.len(),
        "frames_with_damage": damaged.len(),
        "idle_frames": rows.len() - damaged.len(),
        "size_first": first.as_ref().map(|f| [f.width, f.height]),
        "source_kind": kind,
        "excludes_overlays": excludes,
        "capabilities": {
            "window_capture": caps.window_capture, "needs_user_consent_dialog": caps.needs_user_consent_dialog,
            "reports_damage": caps.reports_damage, "excludes_overlay": caps.excludes_overlay,
            "lists_windows": caps.lists_windows,
        },
        "damage_misses": misses,
        "damaged_fps": if span_s > 0.0 { json!(((times.len() as f64 - 1.0) / span_s * 100.0).round() / 100.0) } else { Value::Null },
        "damaged_interval_ms": {"p50": pct(&intervals, 0.5), "p95": pct(&intervals, 0.95), "max": pct(&intervals, 1.0)},
        "present_to_delivered_ms": {"p50": pct(&p2d, 0.5), "p95": pct(&p2d, 0.95), "max": pct(&p2d, 1.0), "n": p2d.len()},
        "tick_to_delivered_ms": {"p50": pct(&tick_lat, 0.5), "p95": pct(&tick_lat, 0.95), "max": pct(&tick_lat, 1.0), "n": tick_lat.len()},
        "ticks_logged_while_capturing": ticks_in_window,
        "distinct_ticks_seen": distinct_ticks.len(),
        "ref_diff_max": ref_max,
        "noise_between_returned_frames": noise_max.map(|m| json!({
            "max": m, "mean_p50": pct(&noise_mean, 0.5), "mean_max": pct(&noise_mean, 1.0), "n": noise_mean.len(),
        })),
        "lines": lines,
        "geometry_first": rows.first().and_then(|r| r.get("geometry").cloned()),
        "geometry_last": rows.last().and_then(|r| r.get("geometry").cloned()),
        // `--map-box X,Y,W,H` (frame pixels): Frame::to_logical on the last frame.
        "map_box_last": args.rect("--map-box").and_then(|b| prev.as_ref()?.to_logical(&b)).map(|r| rect_json(&r)),
        "geometry_queries": geometry_queries,
        "geometry_error": geometry_error,
        "stats": stats,
        "error": error,
        "loadavg": loadavg.trim(),
    }))
}

fn geometry_cmd(args: &Args) -> Result<Value, String> {
    let q = WindowQuery {
        handle: args.get("--handle"),
        title: args.get("--title"),
        app_id: args.get("--app-id"),
        pid: args.get("--pid").and_then(|p| p.parse().ok()),
        frame_size: args.get("--frame-size").and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        }),
        // As the portal asks for a window picked in its dialog.
        picked: args.flag("--picked"),
    };
    let which = args.get("--provider").unwrap_or_else(|| "auto".into());
    // Frames for the image search: the window's own frame and an output frame.
    let frames = match (args.get("--window-png"), args.get("--screen-png")) {
        (Some(w), Some(s)) => Some((frame_from_png(&w)?, frame_from_png(&s)?)),
        _ => None,
    };
    let t0 = Instant::now();
    let mut chain: Option<ChainProvider> = None;
    let mut extra = json!({});
    let mut p: Box<dyn GeometryProvider> = match which.as_str() {
        "auto" => {
            let mut c = geometry::detect_provider();
            extra = json!({"compositor": c.compositor(), "order": c.order()});
            if let Some((w, s)) = frames.clone() {
                c.image_search_mut().set_frames(w, s, None);
            }
            chain = Some(c);
            Box::new(geometry::ImageSearchProvider::default())
        }
        "image-search" => {
            let mut p = geometry::ImageSearchProvider::default();
            let (w, s) = frames.clone().ok_or("--window-png and --screen-png")?;
            p.set_frames(w, s, None);
            Box::new(p)
        }
        "fullscreen" => Box::new(FullscreenProvider::new().map_err(|e| e.to_string())?),
        "xwayland" => {
            let x = XWaylandProvider::new().map_err(|e| e.to_string())?;
            extra = json!({"wm_name": x.wm_name(), "satellite": x.is_satellite(), "root": x.root_size()});
            Box::new(x)
        }
        "cosmic" => Box::new(CosmicToplevelProvider::new().map_err(|e| e.to_string())?),
        "sway" => Box::new(SwayProvider::new().map_err(|e| e.to_string())?),
        "kwin" => Box::new(KwinScriptProvider::new().map_err(|e| e.to_string())?),
        "hyprland" => Box::new(HyprlandProvider::new().map_err(|e| e.to_string())?),
        "niri" => Box::new(NiriProvider::new().map_err(|e| e.to_string())?),
        other => return Err(format!("unknown provider {other}")),
    };
    let setup_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let repeat: usize = args.num("--repeat", 1).max(1);
    let mut times = vec![];
    let mut result = Ok(None);
    for _ in 0..repeat {
        let t = Instant::now();
        result = match chain.as_mut() {
            Some(c) => c.window_geometry(&q),
            None => p.window_geometry(&q),
        };
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let errors: Vec<Value> = chain
        .as_ref()
        .map(|c| {
            c.last_errors()
                .iter()
                .map(|(id, e)| json!({"provider": id, "error": e.to_string()}))
                .collect()
        })
        .unwrap_or_default();
    let _ = &mut p;
    let g = result.map_err(|e| e.to_string())?;
    Ok(json!({
        "provider": which,
        "query": {"handle": q.handle, "title": q.title, "app_id": q.app_id, "pid": q.pid, "frame_size": q.frame_size},
        "found": g.is_some(),
        "geometry": g.as_ref().map(|g| json!({
            "rect": rect_json(&g.rect), "global": rect_json(&g.global()),
            "decorated": g.decorated.as_ref().map(rect_json), "output": g.output,
            "output_rect": g.output_rect.as_ref().map(rect_json), "fullscreen": g.fullscreen, "source": g.source,
        })),
        "x": g.as_ref().map(|g| g.global().x), "y": g.as_ref().map(|g| g.global().y),
        "chain_errors": errors,
        "setup_ms": (setup_ms * 1000.0).round() / 1000.0,
        "query_ms": {"p50": pct(&times, 0.5), "max": pct(&times, 1.0), "n": times.len()},
        "extra": extra,
    }))
}

fn locate(args: &Args) -> Result<Value, String> {
    let screen = frame_from_png(&args.get("--screen").ok_or("--screen PNG")?)?;
    let window = frame_from_png(&args.get("--window").ok_or("--window PNG")?)?;
    let repeat: usize = args.num("--repeat", 5).max(1);
    let mut times = vec![];
    let mut m = None;
    for _ in 0..repeat {
        let t = Instant::now();
        m = geometry::locate(&screen, &window);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let m = m.ok_or("window frame larger than the screen, or too small")?;
    Ok(json!({
        "x": m.x, "y": m.y, "w": window.width, "h": window.height,
        "ncc": m.score, "ncc_coarse": m.coarse_score,
        "ms": {"p50": pct(&times, 0.5), "n": times.len()},
    }))
}

fn compare(args: &Args) -> Result<Value, String> {
    let a = load_rgb(&args.get("--a").ok_or("--a PNG")?)?;
    let b = load_rgb(&args.get("--b").ok_or("--b PNG")?)?;
    if a.dimensions() != b.dimensions() {
        return Err(format!(
            "sizes differ: {:?} vs {:?}",
            a.dimensions(),
            b.dimensions()
        ));
    }
    let (w, h) = a.dimensions();
    let r = args
        .rect("--region")
        .unwrap_or(Rect::new(0.0, 0.0, w as f32, h as f32));
    let (x0, y0) = (r.x.max(0.0) as u32, r.y.max(0.0) as u32);
    let (x1, y1) = ((r.right() as u32).min(w), (r.bottom() as u32).min(h));
    let tol: i32 = args.num("--tolerance", 0);
    let (mut n, mut total) = (0u64, 0u64);
    let (mut bx0, mut by0, mut bx1, mut by1) = (u32::MAX, u32::MAX, 0, 0);
    for y in y0..y1 {
        for x in x0..x1 {
            total += 1;
            let (p, q) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
            if (0..3).any(|i| (i32::from(p[i]) - i32::from(q[i])).abs() > tol) {
                n += 1;
                bx0 = bx0.min(x);
                by0 = by0.min(y);
                bx1 = bx1.max(x);
                by1 = by1.max(y);
            }
        }
    }
    Ok(json!({
        "differing": n, "total": total, "region": [x0, y0, x1 - x0, y1 - y0],
        "bbox": (n > 0).then(|| [bx0, by0, bx1 - bx0 + 1, by1 - by0 + 1]),
    }))
}

/// `--own-window X,Y,W,H[,RRGGBB]`: map an override-redirect window of a
/// flat colour (default magenta) on `$DISPLAY`, owned by this process, as an
/// overlay stands in for it: an X11 output capture must mask it. No
/// `_NET_WM_PID` is set, so only X-Resource can tell it is ours. The
/// connection is returned to keep the window open.
fn own_window(spec: &str) -> Result<x11rb::xcb_ffi::XCBConnection, String> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, StackMode, WindowClass,
    };
    let parts: Vec<&str> = spec.split(',').collect();
    let n = |i: usize| -> Result<i32, String> {
        parts
            .get(i)
            .and_then(|v| v.trim().parse().ok())
            .ok_or_else(|| format!("--own-window X,Y,W,H[,RRGGBB]: bad {spec:?}"))
    };
    let (x, y, w, h) = (n(0)?, n(1)?, n(2)?, n(3)?);
    let colour = match parts.get(4) {
        Some(c) => u32::from_str_radix(c.trim(), 16).map_err(|e| format!("colour {c}: {e}"))?,
        None => 0x00ff_00ff,
    };
    let (conn, screen) =
        x11rb::xcb_ffi::XCBConnection::connect(None).map_err(|e| format!("X: {e}"))?;
    let root = conn.setup().roots[screen].root;
    let win = conn.generate_id().map_err(|e| e.to_string())?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        root,
        x as i16,
        y as i16,
        w as u16,
        h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new()
            .background_pixel(colour)
            .override_redirect(1),
    )
    .map_err(|e| e.to_string())?;
    conn.map_window(win).map_err(|e| e.to_string())?;
    conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))
        .map_err(|e| e.to_string())?;
    // A roundtrip: the window is mapped once this returns.
    conn.get_input_focus()
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    eprintln!("own window {win:#x} at {x},{y} {w}x{h}, colour {colour:06x}");
    Ok(conn)
}
