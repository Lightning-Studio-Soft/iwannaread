//! `iwr-capture-probe` on Windows: drives `iwr_capture::WindowsCapture` (the
//! backend `default_backend()` returns there) on a real desktop. One JSON
//! line on stdout per call; the desktop harness is
//! `tools/capture-probe/windows/desktop.ps1` (report: docs/phase3/capture.md).
//!
//! ```text
//! iwr-capture-probe list [--prefix GAME]
//! iwr-capture-probe monitors
//! iwr-capture-probe window --title T [--region X,Y,W,H] [capture options]
//! iwr-capture-probe output [--name \\.\DISPLAYn] [--dxgi] [capture options]
//! iwr-capture-probe follow --title T --steps "move DX DY; size W H; min; restore; to X Y" [--log F]
//!
//! capture options:
//!   --frames N (default 3) --timeout S (per frame, default 3) --max-fps F
//!   --points X,Y[;X,Y...]          frame pixels to report
//!   --screen-points X,Y[;X,Y...]   physical screen pixels (output only), read from the frame
//!   --png P [--crop X,Y,W,H]       the last frame (output: only the crop) as PNG
//! ```
//!
//! It is for a person's desktop: `list` names only windows whose title
//! starts with the prefix (others are counted), `output` writes a PNG only
//! of a crop the caller checked shows only the test's windows, and `follow`
//! moves, sizes, minimises and restores only a window whose title starts
//! with `GAME` and whose program is `iwr-w32-game.exe`.

use std::time::{Duration, Instant};

use iwr_capture::geometry::{GeometryProvider, WindowQuery};
use iwr_capture::{
    CaptureSource, CaptureTarget, Frame, MonitorBackend, Win32WindowProvider, WindowsCapture,
};
use iwr_core::Rect;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowPos, ShowWindow,
};

type R<T> = Result<T, String>;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn ints(s: &str) -> R<Vec<i64>> {
    s.split(',')
        .map(|v| {
            v.trim()
                .parse::<i64>()
                .map_err(|_| format!("not a number: {v}"))
        })
        .collect()
}

fn points(s: Option<String>) -> R<Vec<(i64, i64)>> {
    let Some(s) = s else { return Ok(vec![]) };
    s.split(';')
        .filter(|p| !p.trim().is_empty())
        .map(|p| match ints(p)?.as_slice() {
            [x, y] => Ok((*x, *y)),
            _ => Err(format!("a point is X,Y: {p}")),
        })
        .collect()
}

fn rect4(s: &str) -> R<[i64; 4]> {
    match ints(s)?.as_slice() {
        [x, y, w, h] => Ok([*x, *y, *w, *h]),
        _ => Err(format!("a rectangle is X,Y,W,H: {s}")),
    }
}

fn hwnd_of(title: &str) -> R<(isize, String)> {
    let w = iwr_capture::list_windows_win32()
        .into_iter()
        .find(|w| w.title == title)
        .ok_or_else(|| format!("no window titled {title:?}"))?;
    let h = isize::from_str_radix(w.handle.trim_start_matches("0x"), 16)
        .map_err(|_| format!("bad handle {}", w.handle))?;
    Ok((h, w.app_id))
}

/// The client area in physical screen pixels, straight from user32 (an
/// answer independent of the library's).
fn client_px(h: isize) -> Option<[i32; 4]> {
    let mut c = RECT::default();
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: plain queries on a window handle.
    let ok =
        unsafe { GetClientRect(h as HWND, &mut c) != 0 && ClientToScreen(h as HWND, &mut p) != 0 };
    ok.then_some([p.x, p.y, c.right - c.left, c.bottom - c.top])
}

fn window_px(h: isize) -> Option<[i32; 4]> {
    let mut r = RECT::default();
    // SAFETY: as above.
    let ok = unsafe { GetWindowRect(h as HWND, &mut r) } != 0;
    ok.then_some([r.left, r.top, r.right - r.left, r.bottom - r.top])
}

fn frame_json(f: &Frame) -> Value {
    json!({
        "seq": f.sequence,
        "size": [f.width, f.height],
        "source": f.source,
        "damage": f.damage.iter().map(|d| [d.x, d.y, d.width, d.height]).collect::<Vec<_>>(),
        "timestamp_ms": f.timestamp.as_secs_f64() * 1000.0,
        // When the probe got the frame, on the same (QPC) clock.
        "arrival_ms": iwr_capture::clock::monotonic_now().as_secs_f64() * 1000.0,
        "age_ms": iwr_capture::clock::monotonic_now().saturating_sub(f.timestamp).as_secs_f64() * 1000.0,
        "geometry": f.geometry,
    })
}

fn pixel(f: &Frame, x: i64, y: i64) -> Value {
    if x < 0 || y < 0 || x >= i64::from(f.width) || y >= i64::from(f.height) {
        return Value::Null;
    }
    json!(f.rgb_at(x as u32, y as u32))
}

/// Pixels of the strip `iwr-w32-game` draws at the top of its client area:
/// white text on (10,20,40). Counts near-white pixels in the top 44 rows.
fn white_in_strip(f: &Frame) -> u64 {
    let mut n = 0;
    for y in 0..f.height.min(44) {
        for x in 0..f.width {
            if f.rgb_at(x, y).iter().all(|&c| c > 200) {
                n += 1;
            }
        }
    }
    n
}

fn save_png(f: &Frame, crop: Option<[i64; 4]>, path: &str) -> R<()> {
    let g = match crop {
        Some([x, y, w, h]) => f.crop(Rect::new(x as f32, y as f32, w as f32, h as f32)),
        None => f.clone(),
    };
    image::RgbImage::from_raw(g.width, g.height, g.to_rgb8())
        .ok_or("bad frame size")?
        .save(path)
        .map_err(|e| format!("{path}: {e}"))
}

fn capture(args: &[String], target: CaptureTarget, dxgi: bool) -> R<Value> {
    let frames: usize = arg(args, "--frames")
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let timeout = Duration::from_secs_f64(
        arg(args, "--timeout")
            .and_then(|v| v.parse().ok())
            .unwrap_or(3.0),
    );
    let max_fps: u32 = arg(args, "--max-fps")
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    let mut c = WindowsCapture::new();
    if dxgi {
        c.set_monitor_backend(MonitorBackend::Dxgi);
    }
    let t0 = Instant::now();
    c.start(target.clone(), max_fps)
        .map_err(|e| e.to_string())?;
    let start_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mut got: Vec<Frame> = Vec::new();
    let mut log = Vec::new();
    while got.len() < frames {
        match c.next_frame(timeout) {
            Ok(Some(f)) => {
                log.push(frame_json(&f));
                got.push(f);
            }
            Ok(None) => break,
            Err(e) => {
                c.stop();
                return Err(format!("next_frame: {e}"));
            }
        }
    }
    let id = c.id();
    let kind = c.source_kind();
    let excludes = c.excludes_overlays();
    let stats = c.stats_json();
    c.stop();
    let last = got.last().ok_or("no frame within the timeout")?;
    let mut pts: Vec<Value> = points(arg(args, "--points"))?
        .into_iter()
        .map(|(x, y)| json!({"frame": [x, y], "rgb": pixel(last, x, y)}))
        .collect();
    if let CaptureTarget::Output { name } = &target {
        let m = iwr_capture::find_monitor(name).ok_or("the monitor went away")?;
        for (x, y) in points(arg(args, "--screen-points"))? {
            let (fx, fy) = (x - i64::from(m.px.rect.x), y - i64::from(m.px.rect.y));
            pts.push(json!({"screen": [x, y], "frame": [fx, fy], "rgb": pixel(last, fx, fy)}));
        }
    }
    let crop = arg(args, "--crop").map(|s| rect4(&s)).transpose()?;
    let png = arg(args, "--png");
    if let Some(p) = &png {
        if matches!(target, CaptureTarget::Output { .. }) && crop.is_none() {
            return Err(
                "an output PNG needs --crop (a rectangle checked to show only the test's windows)"
                    .into(),
            );
        }
        save_png(last, crop, p)?;
    }
    Ok(json!({
        "backend": id,
        "source_kind": kind,
        "excludes_overlays": excludes,
        "start_ms": start_ms,
        "frames": log,
        "points": pts,
        "white_in_top_strip": white_in_strip(last),
        "png": png,
        "stats": stats,
    }))
}

fn window_cmd(args: &[String]) -> R<Value> {
    let title = arg(args, "--title").ok_or("--title T")?;
    let (h, app) = hwnd_of(&title)?;
    let handle = format!("{h:#x}");
    let target = match arg(args, "--region") {
        Some(r) => {
            let [x, y, w, hh] = rect4(&r)?;
            CaptureTarget::WindowRegion {
                handle: handle.clone(),
                region: Rect::new(x as f32, y as f32, w as f32, hh as f32),
            }
        }
        None => CaptureTarget::Window {
            handle: handle.clone(),
        },
    };
    let mut v = capture(args, target, false)?;
    v["window"] = json!({
        "handle": handle, "title": title, "app_id": app,
        "client_px": client_px(h), "window_px": window_px(h),
        "provider": Win32WindowProvider.window_geometry(&WindowQuery { handle: Some(handle.clone()), ..WindowQuery::default() }).ok().flatten(),
    });
    Ok(v)
}

fn output_cmd(args: &[String]) -> R<Value> {
    let name = arg(args, "--name").unwrap_or_default();
    let dxgi = flag(args, "--dxgi");
    let mut v = capture(args, CaptureTarget::Output { name: name.clone() }, dxgi)?;
    v["monitor"] = serde_json::to_value(iwr_capture::find_monitor(&name).map(|m| {
        json!({"device": m.px.device, "rect_px": m.px.rect, "scale": m.px.scale, "logical": m.logical})
    }))
    .unwrap_or_default();
    Ok(v)
}

/// The step guard: only the test game's own windows are ever moved.
fn ours(title: &str, app: &str) -> bool {
    title.starts_with("GAME") && app.eq_ignore_ascii_case("iwr-w32-game")
}

fn follow_cmd(args: &[String]) -> R<Value> {
    let title = arg(args, "--title").ok_or("--title T")?;
    let steps = arg(args, "--steps").ok_or("--steps \"...\"")?;
    let (h, app) = hwnd_of(&title)?;
    if !ours(&title, &app) {
        return Err("follow moves only the test game's window (GAME…, iwr-w32-game.exe)".into());
    }
    let log_path = arg(args, "--log");
    let mut log_lines = Vec::new();
    let mut c = WindowsCapture::new();
    c.start(
        CaptureTarget::Window {
            handle: format!("{h:#x}"),
        },
        30,
    )
    .map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let mut results = Vec::new();
    // Frames until `until`, logged; returns the frames.
    let pump =
        |c: &mut WindowsCapture, until: Instant, lines: &mut Vec<Value>| -> R<Vec<(f64, Frame)>> {
            let mut out = Vec::new();
            loop {
                let now = Instant::now();
                if now >= until {
                    return Ok(out);
                }
                match c.next_frame(until - now) {
                    Ok(Some(f)) => {
                        let t = t0.elapsed().as_secs_f64() * 1000.0;
                        let mut j = frame_json(&f);
                        j["t_ms"] = json!(t);
                        j["centre_rgb"] =
                            pixel(&f, i64::from(f.width / 2), i64::from(f.height / 2));
                        lines.push(j);
                        out.push((t, f));
                    }
                    Ok(None) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        };
    // The steps time how soon a frame shows the new place, so they start
    // only once a first frame has come (up to 5 s): before that, the first
    // frame itself would count as the step's (run 5's 695 ms "move").
    let mut first = Vec::new();
    let warm_up = Instant::now() + Duration::from_millis(800);
    let first_deadline = Instant::now() + Duration::from_secs(5);
    while first.is_empty() && Instant::now() < first_deadline {
        first = pump(
            &mut c,
            Instant::now() + Duration::from_millis(100),
            &mut log_lines,
        )?;
    }
    let first_after_ms = t0.elapsed().as_secs_f64() * 1000.0;
    first.extend(pump(&mut c, warm_up, &mut log_lines)?);
    let Some(before) = first.last().and_then(|(_, f)| f.geometry.clone()) else {
        return Err("no frame with a geometry within 5 s of the start".into());
    };
    let before = Some(before);
    let mut prev = before.clone();
    for step in steps.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let w: Vec<&str> = step.split_whitespace().collect();
        let num = |i: usize| -> R<i32> {
            w.get(i)
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| format!("step {step:?}: a number expected"))
        };
        let wr = window_px(h).ok_or("the window went away")?;
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let t_step = t0.elapsed().as_secs_f64() * 1000.0;
        // SAFETY: SetWindowPos/ShowWindow on the test game's own window (checked above).
        unsafe {
            match w.first().copied() {
                Some("move") => {
                    SetWindowPos(
                        h as HWND,
                        std::ptr::null_mut(),
                        wr[0] + num(1)?,
                        wr[1] + num(2)?,
                        0,
                        0,
                        flags | SWP_NOSIZE,
                    );
                }
                Some("to") => {
                    SetWindowPos(
                        h as HWND,
                        std::ptr::null_mut(),
                        num(1)?,
                        num(2)?,
                        0,
                        0,
                        flags | SWP_NOSIZE,
                    );
                }
                Some("size") => {
                    SetWindowPos(
                        h as HWND,
                        std::ptr::null_mut(),
                        0,
                        0,
                        num(1)?,
                        num(2)?,
                        flags | SWP_NOMOVE,
                    );
                }
                Some("min") => {
                    ShowWindow(h as HWND, SW_MINIMIZE);
                }
                Some("restore") => {
                    ShowWindow(h as HWND, SW_RESTORE);
                }
                _ => return Err(format!("unknown step {step:?}")),
            }
        }
        // SetWindowPos and ShowWindow wait for the game to handle the
        // messages they send, so on a busy desktop the call itself can take
        // a while: logged apart from the capture's part.
        let call_ms = t0.elapsed().as_secs_f64() * 1000.0 - t_step;
        let client_after = client_px(h);
        let frames = pump(
            &mut c,
            Instant::now() + Duration::from_millis(1500),
            &mut log_lines,
        )?;
        // The first frame placed differently from before the step.
        let changed = frames.iter().find(|(_, f)| {
            f.geometry.as_ref().map(|g| g.logical) != prev.as_ref().map(|g| g.logical)
        });
        let last = frames.last().map(|(_, f)| f);
        results.push(json!({
            "step": step,
            "t_ms": t_step,
            "client_px_after": client_after,
            "call_ms": call_ms,
            "frames": frames.len(),
            "first_new_geometry_ms": changed.map(|(t, _)| t - t_step),
            "last_size": last.map(|f| [f.width, f.height]),
            "last_geometry": last.and_then(|f| f.geometry.clone()),
            "last_centre_rgb": last.map(|f| pixel(f, i64::from(f.width / 2), i64::from(f.height / 2))),
        }));
        if let Some(f) = last {
            prev = f.geometry.clone();
        }
    }
    let stats = c.stats_json();
    c.stop();
    if let Some(p) = &log_path {
        let text: String = log_lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(p, text).map_err(|e| format!("{p}: {e}"))?;
    }
    Ok(
        json!({"before": before, "first_frame_after_ms": first_after_ms, "steps": results, "stats": stats, "log": log_path}),
    )
}

fn list_cmd(args: &[String]) -> R<Value> {
    let prefix = arg(args, "--prefix").unwrap_or_else(|| "GAME".into());
    let all = iwr_capture::list_windows_win32();
    let ours: Vec<_> = all
        .iter()
        .filter(|w| w.title.starts_with(&prefix))
        .collect();
    Ok(json!({"windows": ours, "others": all.len() - ours.len()}))
}

fn monitors_cmd() -> R<Value> {
    let ms: Vec<Value> = iwr_capture::monitors()
        .into_iter()
        .map(|m| json!({"device": m.px.device, "rect_px": m.px.rect, "work_px": m.px.work, "scale": m.px.scale, "primary": m.px.primary, "logical": m.logical}))
        .collect();
    Ok(json!({"monitors": ms, "wgc_available": iwr_capture::wgc_available()}))
}

pub fn main() -> i32 {
    // SAFETY: once, before any window or monitor query (as a game would be).
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let r = match args.first().map(String::as_str) {
        Some("list") => list_cmd(rest),
        Some("monitors") => monitors_cmd(),
        Some("window") => window_cmd(rest),
        Some("output") => output_cmd(rest),
        Some("follow") => follow_cmd(rest),
        _ => Err(
            "usage: iwr-capture-probe list|monitors|window|output|follow (see the source)".into(),
        ),
    };
    match r {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(e) => {
            println!("{}", json!({ "error": e }));
            1
        }
    }
}
