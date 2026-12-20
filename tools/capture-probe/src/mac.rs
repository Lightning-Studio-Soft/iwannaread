//! macOS mode: ScreenCaptureKit checks on a real Mac desktop
//! (docs/phase4/platform.md).
//!
//! - `game [--title T] [--at x,y] [--overlay none|shown|hidden] [--script]
//!   [--end close|close-kept|order-out] [--self-capture-when FILE]`: the test
//!   game, an AppKit window of 640x400 points (at 200,200 from the bottom left) filled with 40,120,200 under a
//!   10,20,40 strip 40 points high. `--overlay` adds a borderless panel over
//!   it, an orange 255,128,0 square: `shown` with `sharingType = .readOnly`
//!   (captures see it), `hidden` with `.none` (the overlay's setting). With
//!   `--script` it moves by 200,120 points at 3 s, resizes to 800x500 at 5 s,
//!   minimises at 7 s, restores at 9 s and quits at 12 s, printing each step
//!   as a JSON line with its time on the capture clock. With `--end` it
//!   stays alive for 14 s and at 5 s closes its window and releases it
//!   (`close`), closes it but keeps it (`close-kept`) or orders it out; the
//!   last two show it again at 8 s. With `--self-capture-when` (and an
//!   overlay) it takes a display frame from its own process once FILE exists
//!   and prints how much of its window's and its panel's place has their
//!   colour: none, because a display capture leaves its own process out.
//! - `list`: the picker's windows; only titles starting with `GAME` are named,
//!   the rest are counted.
//! - `displays`: the displays and their scales.
//! - `window --title T [--secs N] [--out DIR]`: capture the window for N
//!   seconds (default 3); one JSON line per frame (size, damage, geometry,
//!   time, centre and strip pixels); the first frame as `DIR/window.png`.
//! - `output [--name ID] [--crop x,y,w,h] [--out PNG] [--probe x,y;...]`: one
//!   display frame, its geometry and the probed pixels; the crop as a PNG. `shares` is the
//!   part of the test game's window and panel (at its default place) that has
//!   their colour.
//! - `restart [--title T] [--rounds N] [--hold SECS]`: start, take a frame and
//!   stop N times (default 3) in one process, as switching source does, with
//!   the time of each call; the display, or the window titled T. Then stay
//!   alive for SECS, for a capture from another process meanwhile.
//! - `--main-loop` with any of these runs an `NSApplication` loop on the main
//!   thread and the command on another, as the app does.
//!
//! Captures need Screen Recording for the app that runs this (a Runner app
//! bundle started with `open`, not an SSH shell).

use std::time::{Duration, Instant};

use iwr_capture::{CaptureSource, CaptureTarget, Frame, SckCapture};
use iwr_core::Rect;
use serde_json::{Value, json};

type R<T> = Result<T, String>;

fn arg(args: &[String], name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).cloned()
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn ints(s: &str) -> R<Vec<i64>> {
    s.split(',')
        .map(|v| v.trim().parse().map_err(|_| format!("not a number: {v}")))
        .collect()
}

fn now_ms() -> f64 {
    iwr_capture::clock::monotonic_now().as_secs_f64() * 1000.0
}

fn frame_json(f: &Frame) -> Value {
    let centre = f.rgb_at(f.width / 2, f.height / 2);
    // The strip, 5 points below the top: 10 pixels at 2x.
    let strip = f.rgb_at(f.width / 2, 10.min(f.height.saturating_sub(1)));
    json!({
        "seq": f.sequence,
        "size": [f.width, f.height],
        "source": f.source,
        "damage": f.damage.iter().map(|d| [d.x, d.y, d.width, d.height]).collect::<Vec<_>>(),
        "timestamp_ms": f.timestamp.as_secs_f64() * 1000.0,
        "arrival_ms": now_ms(),
        "geometry": f.geometry,
        "centre": centre,
        "strip": strip,
    })
}

fn save_png(f: &Frame, crop: Option<Rect>, path: &str) -> R<()> {
    let g = match crop {
        Some(r) => f.crop(r),
        None => f.clone(),
    };
    image::RgbImage::from_raw(g.width, g.height, g.to_rgb8())
        .ok_or("bad frame size")?
        .save(path)
        .map_err(|e| format!("{path}: {e}"))
}

/// The window titled `title`, waiting up to 5 s for it to appear.
fn find(title: &str) -> R<String> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let found = iwr_capture::list_windows_macos()
            .into_iter()
            .find(|w| w.title == title);
        match found {
            Some(w) => return Ok(w.handle),
            None if Instant::now() > end => return Err(format!("no window titled {title:?}")),
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn list_cmd() -> R<Value> {
    let all = iwr_capture::list_windows_macos();
    let ours: Vec<Value> = all
        .iter()
        .filter(|w| w.title.starts_with("GAME"))
        .map(|w| json!({"handle": w.handle, "title": w.title}))
        .collect();
    Ok(json!({
        "games": ours,
        "others": all.len() - ours.len(),
        "screen_recording": iwr_capture::screen_recording_allowed(),
    }))
}

fn displays_cmd() -> R<Value> {
    let ds: Vec<Value> = iwr_capture::displays()
        .iter()
        .map(|d| json!({"id": d.id, "bounds": d.bounds, "pixels": [d.pixel_width, d.pixel_height], "scale": d.scale(), "main": d.main}))
        .collect();
    Ok(json!({"displays": ds}))
}

fn window_cmd(args: &[String]) -> R<Value> {
    let title = arg(args, "--title").unwrap_or_else(|| "GAME mac".into());
    let secs: f64 = arg(args, "--secs")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3.0);
    let out = arg(args, "--out");
    let handle = find(&title)?;
    let mut c = SckCapture::new();
    let started = now_ms();
    c.start(
        CaptureTarget::Window {
            handle: handle.clone(),
        },
        30,
    )
    .map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs_f64(secs);
    let mut first = None;
    let mut n = 0;
    while Instant::now() < end {
        match c.next_frame(Duration::from_millis(200)) {
            Ok(Some(f)) => {
                println!("{}", frame_json(&f));
                n += 1;
                if first.is_none() {
                    first = Some(f);
                }
            }
            Ok(None) => {}
            Err(e) => {
                println!("{}", json!({"error": e.to_string(), "at_ms": now_ms()}));
                break;
            }
        }
    }
    if let (Some(dir), Some(f)) = (&out, &first) {
        save_png(f, None, &format!("{dir}/window.png"))?;
    }
    let stats = serde_json::to_value(c.stats()).unwrap_or_default();
    c.stop();
    Ok(json!({"handle": handle, "frames": n, "started_ms": started, "stats": stats}))
}

fn restart_cmd(args: &[String]) -> R<Value> {
    let rounds: u32 = arg(args, "--rounds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let target = match arg(args, "--title") {
        Some(t) => CaptureTarget::Window { handle: find(&t)? },
        None => CaptureTarget::Output {
            name: String::new(),
        },
    };
    let mut ok = 0;
    let mut c = SckCapture::new();
    for round in 0..rounds {
        let t0 = now_ms();
        let started = c.start(target.clone(), 30).map_err(|e| e.to_string());
        let t1 = now_ms();
        let frame = started.is_ok()
            && (0..10).any(|_| matches!(c.next_frame(Duration::from_millis(200)), Ok(Some(_))));
        let t2 = now_ms();
        c.stop();
        ok += u32::from(frame);
        println!(
            "{}",
            json!({"round": round, "start_ms": t1 - t0, "error": started.err(), "frame": frame, "stop_ms": now_ms() - t2})
        );
    }
    println!("{}", json!({"rounds": rounds, "with_a_frame": ok}));
    let hold: f64 = arg(args, "--hold")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    std::thread::sleep(Duration::from_secs_f64(hold));
    Ok(json!({"done": true}))
}

/// How much of the test game's window (at its default place, the panel and the
/// strip left out) and of its panel has their colour in a display frame.
fn game_shares(f: &Frame) -> Value {
    let Some(d) = iwr_capture::displays().into_iter().find(|d| d.main) else {
        return Value::Null;
    };
    let (s, h) = (f64::from(d.scale()), f64::from(d.bounds.height));
    // Rectangles in AppKit points: x, bottom, width, height.
    let share = |r: [f64; 4], want: [u8; 3]| {
        let (mut hit, mut all) = (0u32, 0u32);
        for i in 0..40 {
            for j in 0..40 {
                let x = (r[0] + r[2] * (f64::from(i) + 0.5) / 40.0) * s;
                let y = (h - r[1] - r[3] * (f64::from(j) + 0.5) / 40.0) * s;
                if x < 0.0 || y < 0.0 || x >= f64::from(f.width) || y >= f64::from(f.height) {
                    continue;
                }
                let got = f.rgb_at(x as u32, y as u32);
                all += 1;
                hit += u32::from(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3));
            }
        }
        f64::from(hit) / f64::from(all.max(1))
    };
    json!({
        "window": share([210.0, 210.0, 170.0, 330.0], [40, 120, 200]),
        "panel": share([410.0, 310.0, 100.0, 100.0], [255, 128, 0]),
    })
}

fn output_cmd(args: &[String]) -> R<Value> {
    let name = arg(args, "--name").unwrap_or_default();
    let mut c = SckCapture::new();
    c.start(CaptureTarget::Output { name }, 30)
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let f = loop {
        if let Some(f) = c
            .next_frame(Duration::from_millis(500))
            .map_err(|e| e.to_string())?
        {
            break f;
        }
        if Instant::now() > deadline {
            return Err("no display frame in 5 s".into());
        }
    };
    let crop = arg(args, "--crop")
        .map(|s| ints(&s))
        .transpose()?
        .filter(|v| v.len() == 4)
        .map(|v| Rect::new(v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32));
    let probes: Vec<Value> = match arg(args, "--probe") {
        Some(s) => s
            .split(';')
            .map(|p| {
                let v = ints(p)?;
                let (x, y) = (
                    v.first().copied().unwrap_or(0),
                    v.get(1).copied().unwrap_or(0),
                );
                let px = (x >= 0 && y >= 0 && x < i64::from(f.width) && y < i64::from(f.height))
                    .then(|| f.rgb_at(x as u32, y as u32));
                Ok(json!({"at": [x, y], "rgb": px}))
            })
            .collect::<R<Vec<_>>>()?,
        None => Vec::new(),
    };
    if let Some(path) = arg(args, "--out") {
        save_png(&f, crop, &path)?;
    }
    let v = json!({"frame": frame_json(&f), "probes": probes, "shares": game_shares(&f), "excludes_overlays": c.excludes_overlays()});
    c.stop();
    Ok(v)
}

pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if flag(&args, "--main-loop")
        && let Some(mtm) = objc2::MainThreadMarker::new()
    {
        std::thread::spawn(move || std::process::exit(dispatch(&args)));
        objc2_app_kit::NSApplication::sharedApplication(mtm).run();
        return 2;
    }
    dispatch(&args)
}

fn dispatch(args: &[String]) -> i32 {
    let rest = args.get(1..).unwrap_or(&[]);
    let r = match args.first().map(String::as_str) {
        Some("game") => return game::run(rest),
        Some("list") => list_cmd(),
        Some("displays") => displays_cmd(),
        Some("window") => window_cmd(rest),
        Some("output") => output_cmd(rest),
        Some("restart") => restart_cmd(rest),
        _ => {
            Err("usage: iwr-capture-probe game|list|displays|window|output|restart (macOS)".into())
        }
    };
    match r {
        Ok(v) => {
            println!("{v}");
            0
        }
        Err(e) => {
            println!("{}", json!({"error": e}));
            1
        }
    }
}

/// The test game and its overlay (AppKit, on the main thread).
mod game {
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSAutoresizingMaskOptions,
        NSBackingStoreType, NSBox, NSBoxType, NSColor, NSEvent, NSEventModifierFlags, NSEventType,
        NSPanel, NSView, NSWindow, NSWindowSharingType, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use serde_json::json;

    use super::{arg, flag, now_ms};

    fn colour(r: f64, g: f64, b: f64) -> Retained<NSColor> {
        NSColor::colorWithSRGBRed_green_blue_alpha(r / 255.0, g / 255.0, b / 255.0, 1.0)
    }

    /// A borderless box filled with one colour.
    fn fill(mtm: MainThreadMarker, frame: NSRect, c: &NSColor) -> Retained<NSBox> {
        let b = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
        b.setBoxType(NSBoxType::Custom);
        b.setBorderWidth(0.0);
        b.setTitlePosition(objc2_app_kit::NSTitlePosition::NoTitle);
        b.setFillColor(c);
        b
    }

    fn step(name: &str, w: &NSWindow) {
        let f = w.frame();
        println!(
            "{}",
            json!({"step": name, "at_ms": now_ms(), "frame_points": [f.origin.x, f.origin.y, f.size.width, f.size.height]})
        );
    }

    /// The game window and, with `--overlay`, its panel.
    fn windows(
        mtm: MainThreadMarker,
        args: &[String],
    ) -> (Retained<NSWindow>, Option<Retained<NSPanel>>) {
        let title = arg(args, "--title").unwrap_or_else(|| "GAME mac".into());
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let at = arg(args, "--at")
            .and_then(|s| super::ints(&s).ok())
            .filter(|v| v.len() == 2)
            .map_or((200.0, 200.0), |v| (v[0] as f64, v[1] as f64));
        let rect = NSRect::new(NSPoint::new(at.0, at.1), NSSize::new(640.0, 400.0));
        // SAFETY: a plain titled window, released by us (not on close).
        let w = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        w.setTitle(&NSString::from_str(&title));
        w.setBackgroundColor(Some(&colour(40.0, 120.0, 200.0)));
        let content = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), rect.size),
        );
        let strip = fill(
            mtm,
            NSRect::new(NSPoint::new(0.0, 360.0), NSSize::new(640.0, 40.0)),
            &colour(10.0, 20.0, 40.0),
        );
        strip.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin,
        );
        content.addSubview(&strip);
        w.setContentView(Some(&content));
        w.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        let overlay = arg(args, "--overlay").filter(|o| o != "none").map(|mode| {
            let r = NSRect::new(NSPoint::new(400.0, 300.0), NSSize::new(120.0, 120.0));
            // A borderless, non-activating panel over the game.
            let p = NSPanel::initWithContentRect_styleMask_backing_defer(
                NSPanel::alloc(mtm),
                r,
                NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                NSBackingStoreType::Buffered,
                false,
            );
            p.setLevel(3);
            p.setIgnoresMouseEvents(true);
            p.setOpaque(true);
            p.setBackgroundColor(Some(&colour(255.0, 128.0, 0.0)));
            p.setSharingType(if mode == "hidden" {
                NSWindowSharingType::None
            } else {
                NSWindowSharingType::ReadOnly
            });
            p.orderFrontRegardless();
            p
        });
        (w, overlay)
    }

    pub fn run(args: &[String]) -> i32 {
        let Some(mtm) = MainThreadMarker::new() else {
            return 2;
        };
        let app = NSApplication::sharedApplication(mtm);
        // AppKit autoreleases the window while showing it: without a pool
        // here that reference would outlive a close.
        let (w, overlay) = objc2::rc::autoreleasepool(|_| windows(mtm, args));
        if let Some(go) = arg(args, "--self-capture-when").filter(|_| overlay.is_some()) {
            std::thread::spawn(move || self_capture(&go));
        }
        step("shown", &w);
        if flag(args, "--script") {
            schedule(&w, 3.0, |w| {
                let f = w.frame();
                w.setFrameOrigin(NSPoint::new(f.origin.x + 200.0, f.origin.y - 120.0));
                step("moved", w);
            });
            schedule(&w, 5.0, |w| {
                let c = w.contentRectForFrameRect(w.frame());
                let target = NSRect::new(c.origin, NSSize::new(800.0, 500.0));
                w.setFrame_display(w.frameRectForContentRect(target), true);
                step("resized", w);
            });
            schedule(&w, 7.0, |w| {
                w.miniaturize(None);
                step("minimised", w);
            });
            schedule(&w, 9.0, |w| {
                w.deminiaturize(None);
                step("restored", w);
            });
            schedule(&w, 12.0, |_| std::process::exit(0));
        }
        if let Some(end) = arg(args, "--end") {
            end_window(mtm, w, &end);
        }
        app.run();
        drop(overlay);
        0
    }

    /// `--end`: take the window away at 5 s and stay alive to 14 s.
    fn end_window(mtm: MainThreadMarker, w: Retained<NSWindow>, end: &str) {
        let again = |w: &Retained<NSWindow>| {
            schedule(w, 8.0, |w| {
                w.orderFrontRegardless();
                step("shown-again", w);
            });
        };
        if end == "close" {
            // The closure owns the only reference, so the window goes with it.
            let held = dispatch2::MainThreadBound::new(w, mtm);
            after(5.0, move |mtm| {
                let w = held.into_inner(mtm);
                w.close();
                step("closed", &w);
            });
        } else if end == "close-kept" {
            schedule(&w, 5.0, |w| {
                w.close();
                step("closed-kept", w);
            });
            again(&w);
        } else {
            schedule(&w, 5.0, |w| {
                w.orderOut(None);
                step("ordered-out", w);
            });
            again(&w);
        }
        // An idle AppKit loop keeps autoreleased objects until its next event.
        for t in [5.5, 6.0, 6.5] {
            after(t, |mtm| {
                let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                    NSEventType::ApplicationDefined, NSPoint::new(0.0, 0.0), NSEventModifierFlags::empty(),
                    0.0, 0, None, 0, 0, 0,
                );
                if let Some(e) = e {
                    NSApplication::sharedApplication(mtm).postEvent_atStart(&e, false);
                }
            });
        }
        after(14.0, |_| std::process::exit(0));
    }

    /// Run `f` on the main queue `secs` from now.
    fn after(secs: f64, f: impl FnOnce(MainThreadMarker) + Send + 'static) {
        let when = dispatch2::DispatchTime::NOW.time((secs * 1e9) as i64);
        let _ = dispatch2::DispatchQueue::main().after(when, move || {
            if let Some(mtm) = MainThreadMarker::new() {
                f(mtm);
            }
        });
    }

    /// One display frame of the main display from this process, once the file
    /// `go` exists; prints how much of this process's windows is in it.
    fn self_capture(go: &str) {
        use iwr_capture::{CaptureSource, CaptureTarget, SckCapture};
        while !std::path::Path::new(go).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut c = SckCapture::new();
        let r = c
            .start(
                CaptureTarget::Output {
                    name: String::new(),
                },
                10,
            )
            .map_err(|e| e.to_string())
            .and_then(|()| {
                (0..20)
                    .find_map(|_| {
                        c.next_frame(std::time::Duration::from_millis(500))
                            .ok()
                            .flatten()
                    })
                    .ok_or_else(|| "no display frame".to_string())
            });
        let v = match r {
            Ok(f) => {
                json!({"self_capture": {"shares": super::game_shares(&f),
                    "excludes_overlays": c.excludes_overlays(),
                    "stats": serde_json::to_value(c.stats()).unwrap_or_default()}})
            }
            Err(e) => json!({"self_capture": {"error": e}}),
        };
        println!("{v}");
        let t = now_ms();
        c.stop();
        println!("{}", json!({"self_capture_stop_ms": now_ms() - t}));
    }

    /// Run `f` on the window `secs` from now.
    fn schedule(w: &Retained<NSWindow>, secs: f64, f: fn(&NSWindow)) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let w = dispatch2::MainThreadBound::new(w.clone(), mtm);
        after(secs, move |mtm| f(w.get(mtm)));
    }
}
