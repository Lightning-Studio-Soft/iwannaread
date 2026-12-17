//! Capture one window (or one output) with ext-image-copy-capture-v1, without
//! any portal or dialog, into a single reused wl_shm buffer.
//!
//!   toplevel-capture (--app-id ID | --title T | --output) [--frames N] [--timeout S]
//!                    [--png first.png] [--last-png last.png] [--log frames.jsonl]
//!
//! For every frame it logs arrival time, presentation time, the compositor's
//! damage rectangles and the number of magenta (#ff00ff) pixels in the frame,
//! which is how the probe overlay is detected. Prints a JSON summary.
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as eh, ext_foreign_toplevel_list_v1 as el,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1 as tsm,
    ext_image_capture_source_v1 as src, ext_output_image_capture_source_manager_v1 as osm,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1 as fr, ext_image_copy_capture_manager_v1 as cm,
    ext_image_copy_capture_session_v1 as cs,
};

#[derive(Default)]
struct Top {
    title: String,
    app_id: String,
    done: bool,
}

#[derive(Default)]
struct FrameState {
    damage: Vec<[i32; 4]>,
    present_ns: Option<u128>,
    transform: Option<u32>,
    ready: bool,
    failed: Option<String>,
}

#[derive(Default)]
struct St {
    tops: Vec<(eh::ExtForeignToplevelHandleV1, Top)>,
    size: Option<(u32, u32)>,
    shm_formats: Vec<u32>,
    dmabuf_formats: usize,
    session_done: bool,
    stopped: bool,
    frame: FrameState,
}

macro_rules! ignore {
    ($($t:ty => $d:ty),*) => {$(
        impl Dispatch<$t, $d> for St {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &$d, _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore!(wl_registry::WlRegistry => GlobalListContents, wl_shm::WlShm => (), wl_shm_pool::WlShmPool => (),
        wl_buffer::WlBuffer => (), wl_output::WlOutput => (), tsm::ExtForeignToplevelImageCaptureSourceManagerV1 => (),
        osm::ExtOutputImageCaptureSourceManagerV1 => (), src::ExtImageCaptureSourceV1 => (), cm::ExtImageCopyCaptureManagerV1 => ());

impl Dispatch<el::ExtForeignToplevelListV1, ()> for St {
    fn event(
        s: &mut Self,
        _: &el::ExtForeignToplevelListV1,
        e: el::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let el::Event::Toplevel { toplevel } = e {
            s.tops.push((toplevel, Top::default()));
        }
    }
    event_created_child!(St, el::ExtForeignToplevelListV1, [el::EVT_TOPLEVEL_OPCODE => (eh::ExtForeignToplevelHandleV1, ())]);
}
impl Dispatch<eh::ExtForeignToplevelHandleV1, ()> for St {
    fn event(
        s: &mut Self,
        h: &eh::ExtForeignToplevelHandleV1,
        e: eh::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some((_, t)) = s.tops.iter_mut().find(|(x, _)| x == h) else {
            return;
        };
        match e {
            eh::Event::Title { title } => t.title = title,
            eh::Event::AppId { app_id } => t.app_id = app_id,
            eh::Event::Done => t.done = true,
            _ => {}
        }
    }
}
impl Dispatch<cs::ExtImageCopyCaptureSessionV1, ()> for St {
    fn event(
        s: &mut Self,
        _: &cs::ExtImageCopyCaptureSessionV1,
        e: cs::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            cs::Event::BufferSize { width, height } => s.size = Some((width, height)),
            cs::Event::ShmFormat {
                format: WEnum::Value(f),
            } => s.shm_formats.push(f as u32),
            cs::Event::DmabufFormat { .. } => s.dmabuf_formats += 1,
            cs::Event::Done => s.session_done = true,
            cs::Event::Stopped => s.stopped = true,
            _ => {}
        }
    }
}
impl Dispatch<fr::ExtImageCopyCaptureFrameV1, ()> for St {
    fn event(
        s: &mut Self,
        _: &fr::ExtImageCopyCaptureFrameV1,
        e: fr::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let f = &mut s.frame;
        match e {
            fr::Event::Damage {
                x,
                y,
                width,
                height,
            } => f.damage.push([x, y, width, height]),
            fr::Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let secs = ((tv_sec_hi as u64) << 32) | tv_sec_lo as u64;
                f.present_ns = Some(secs as u128 * 1_000_000_000 + tv_nsec as u128);
            }
            fr::Event::Transform { transform } => f.transform = Some(u32::from(transform)),
            fr::Event::Ready => f.ready = true,
            fr::Event::Failed { reason } => f.failed = Some(format!("{reason:?}")),
            _ => {}
        }
    }
}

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
}

/// Convert the shm buffer to RGB, given the wl_shm format code.
fn to_rgb(data: &[u8], w: u32, h: u32, format: u32) -> image::RgbImage {
    let mut img = image::RgbImage::new(w, h);
    for (i, px) in data
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .take((w * h) as usize)
    {
        let rgb = match format {
            0 | 1 => [px[2], px[1], px[0]], // (A|X)RGB8888: B G R A in memory
            0x3432_4241 | 0x3432_4258 => [px[0], px[1], px[2]], // (A|X)BGR8888: R G B A in memory
            _ => [px[2], px[1], px[0]],
        };
        img.put_pixel(i as u32 % w, i as u32 / w, image::Rgb(rgb));
    }
    img
}

fn opt_json<T: std::fmt::Debug>(o: Option<T>) -> String {
    o.map_or("null".into(), |v| format!("{v:?}"))
}

fn main() {
    // Refuse to talk to the live desktop: only isolated test sessions (see AGENTS.md).
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    if !rt.contains("/iwr-rt") {
        eprintln!("refusing to run: XDG_RUNTIME_DIR={rt:?} is not an isolated test session");
        std::process::exit(3);
    }
    let args = Args(std::env::args().skip(1).collect());
    let frames_wanted: usize = args.get("--frames").map_or(1, |v| v.parse().unwrap());
    let timeout =
        Duration::from_secs_f64(args.get("--timeout").map_or(10.0, |v| v.parse().unwrap()));
    let mut log = args
        .get("--log")
        .map(|p| File::create(p).expect("log file"));

    let conn = Connection::connect_to_env().expect("no Wayland display");
    let (globals, mut q) = registry_queue_init::<St>(&conn).unwrap();
    let qh = q.handle();
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let capture: cm::ExtImageCopyCaptureManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .expect("ext_image_copy_capture_manager_v1 missing");
    let mut st = St::default();

    let (source, target) = if args.flag("--output") {
        let osm: osm::ExtOutputImageCaptureSourceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_output_image_capture_source_manager_v1 missing");
        let out: wl_output::WlOutput = globals.bind(&qh, 1..=4, ()).expect("wl_output");
        (osm.create_source(&out, &qh, ()), "output".to_string())
    } else {
        let _list: el::ExtForeignToplevelListV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_foreign_toplevel_list_v1 missing");
        let tsm: tsm::ExtForeignToplevelImageCaptureSourceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_foreign_toplevel_image_capture_source_manager_v1 missing");
        let want_app = args.get("--app-id");
        let want_title = args.get("--title");
        let deadline = Instant::now() + timeout;
        let idx = loop {
            q.roundtrip(&mut st).unwrap();
            let found = st.tops.iter().position(|(_, t)| {
                t.done
                    && want_app.as_ref().is_none_or(|a| *a == t.app_id)
                    && want_title.as_ref().is_none_or(|w| *w == t.title)
            });
            if let Some(i) = found {
                break i;
            }
            if Instant::now() > deadline {
                let all: Vec<_> = st
                    .tops
                    .iter()
                    .map(|(_, t)| (t.app_id.clone(), t.title.clone()))
                    .collect();
                eprintln!("no matching toplevel; have {all:?}");
                std::process::exit(2);
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let t = &st.tops[idx].1;
        let target = format!("toplevel app_id={:?} title={:?}", t.app_id, t.title);
        (tsm.create_source(&st.tops[idx].0, &qh, ()), target)
    };

    let session = capture.create_session(&source, cm::Options::empty(), &qh, ());
    while !st.session_done && !st.stopped {
        q.blocking_dispatch(&mut st).unwrap();
    }
    if st.stopped {
        eprintln!("session stopped before done");
        std::process::exit(3);
    }
    let (w, h) = st.size.expect("buffer_size");
    // Prefer XRGB/ARGB (the formats every compositor offers).
    let format = *st
        .shm_formats
        .iter()
        .find(|f| **f == 1 || **f == 0)
        .or(st.shm_formats.first())
        .expect("no shm format");
    let stride = w * 4;
    let len = (stride * h) as usize;
    let fd = rustix::fs::memfd_create("iwr-capture", rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let file = File::from(fd);
    file.set_len(len as u64).unwrap();
    let pool = shm.create_pool(file.as_fd(), len as i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        w as i32,
        h as i32,
        stride as i32,
        wl_shm::Format::try_from(format).unwrap(),
        &qh,
        (),
    );
    eprintln!(
        "capturing {target}: {w}x{h} shm format {format:#x} ({} shm formats, {} dmabuf formats)",
        st.shm_formats.len(),
        st.dmabuf_formats
    );

    let start = Instant::now();
    let deadline = start + timeout;
    let mut data = vec![0u8; len];
    let mut times: Vec<f64> = vec![];
    let mut magenta_max = 0usize;
    let mut damage_areas: Vec<i64> = vec![];
    let mut captured = 0;
    let mut first_rgb: Option<image::RgbImage> = None;
    let mut prev_rgb: Option<image::RgbImage> = None;
    let mut uncovered_changes = 0usize;
    let mut frames_with_change = 0usize;
    let min_interval = Duration::from_secs_f64(
        args.get("--min-interval-ms")
            .map_or(0.0, |v| v.parse::<f64>().unwrap() / 1000.0),
    );
    let mut last_request: Option<Instant> = None;
    let mut last_rgb: Option<image::RgbImage> = None;
    while captured < frames_wanted && Instant::now() < deadline {
        st.frame = FrameState::default();
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        if captured == 0 {
            frame.damage_buffer(0, 0, w as i32, h as i32);
        }
        if let Some(lr) = last_request {
            let next = lr + min_interval;
            if next > Instant::now() {
                std::thread::sleep(next - Instant::now());
            }
        }
        let requested = Instant::now();
        last_request = Some(requested);
        frame.capture();
        while !st.frame.ready
            && st.frame.failed.is_none()
            && !st.stopped
            && Instant::now() < deadline
        {
            conn.flush().unwrap();
            if let Some(guard) = q.prepare_read() {
                let fd = guard.connection_fd();
                let mut pfd = [rustix::event::PollFd::new(
                    &fd,
                    rustix::event::PollFlags::IN,
                )];
                let ms = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(200) as i32;
                let ts = rustix::event::Timespec {
                    tv_sec: 0,
                    tv_nsec: ms as i64 * 1_000_000,
                };
                if rustix::event::poll(&mut pfd, Some(&ts)).unwrap_or(0) > 0 {
                    let _ = guard.read();
                }
            }
            q.dispatch_pending(&mut st).unwrap();
        }
        frame.destroy();
        if let Some(reason) = &st.frame.failed {
            eprintln!("frame failed: {reason}");
            break;
        }
        if !st.frame.ready {
            break;
        }
        let t = start.elapsed().as_secs_f64() * 1000.0;
        let wait_ms = requested.elapsed().as_secs_f64() * 1000.0;
        file.read_exact_at(&mut data, 0).unwrap();
        let mut rgb = to_rgb(&data, w, h, format);
        // Undo the transform the compositor applied (cosmic-comp nested reports
        // flipped_180 = vertical flip for output captures).
        match st.frame.transform.unwrap_or(0) {
            0 => {}
            2 => rgb = image::imageops::rotate180(&rgb),
            4 => rgb = image::imageops::flip_horizontal(&rgb),
            6 => rgb = image::imageops::flip_vertical(&rgb),
            t => eprintln!("transform {t} not undone"),
        }
        let magenta = rgb
            .pixels()
            .filter(|p| p.0[0] > 230 && p.0[1] < 30 && p.0[2] > 230)
            .count();
        magenta_max = magenta_max.max(magenta);
        let area: i64 = st
            .frame
            .damage
            .iter()
            .map(|d| d[2] as i64 * d[3] as i64)
            .sum();
        // Ground truth: bounding box of pixels that changed since the previous frame,
        // and whether every changed pixel lies inside a reported damage rectangle.
        let mut bbox: Option<[u32; 4]> = None;
        let mut covered = true;
        if let Some(prev) = &prev_rgb {
            for (x, y, p) in rgb.enumerate_pixels() {
                if prev.get_pixel(x, y) != p {
                    let b = bbox.get_or_insert([x, y, x, y]);
                    b[0] = b[0].min(x);
                    b[1] = b[1].min(y);
                    b[2] = b[2].max(x);
                    b[3] = b[3].max(y);
                    let (xi, yi) = (x as i32, y as i32);
                    if !st
                        .frame
                        .damage
                        .iter()
                        .any(|d| xi >= d[0] && yi >= d[1] && xi < d[0] + d[2] && yi < d[1] + d[3])
                    {
                        covered = false;
                    }
                }
            }
        }
        if bbox.is_some() {
            frames_with_change += 1;
            if !covered {
                uncovered_changes += 1;
            }
        }
        let changed = bbox.map(|b| [b[0], b[1], b[2] - b[0] + 1, b[3] - b[1] + 1]);
        damage_areas.push(area);
        if let Some(l) = log.as_mut() {
            writeln!(
                l,
                "{{\"frame\":{captured},\"t_ms\":{t:.3},\"wait_ms\":{wait_ms:.3},\"present_ns\":{},\"transform\":{},\"damage\":{:?},\"damage_area\":{area},\"magenta_pixels\":{magenta},\"changed_bbox\":{},\"damage_covers_change\":{covered}}}",
                st.frame.present_ns.map_or("null".into(), |p| p.to_string()),
                opt_json(st.frame.transform),
                st.frame.damage,
                opt_json(changed)
            )
            .unwrap();
        }
        times.push(t);
        if captured == 0 {
            first_rgb = Some(rgb.clone());
        } else {
            last_rgb = Some(rgb.clone());
        }
        prev_rgb = Some(rgb);
        captured += 1;
    }
    if let (Some(p), Some(img)) = (args.get("--png"), &first_rgb) {
        img.save(p).expect("save png");
    }
    if let (Some(p), Some(img)) = (
        args.get("--last-png"),
        last_rgb.as_ref().or(first_rgb.as_ref()),
    ) {
        img.save(p).expect("save png");
    }
    let intervals: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let mut sorted = intervals.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| {
        sorted
            .get(((sorted.len() as f64 - 1.0) * p).round() as usize)
            .copied()
            .unwrap_or(f64::NAN)
    };
    let full = (w * h) as i64;
    let partial = damage_areas.iter().skip(1).filter(|a| **a < full).count();
    println!(
        "{{\"target\":{:?},\"width\":{w},\"height\":{h},\"shm_format\":{format},\"frames\":{captured},\"stopped\":{},\"magenta_pixels_max\":{magenta_max},\"interval_ms\":{{\"min\":{:.2},\"p50\":{:.2},\"p95\":{:.2},\"max\":{:.2}}},\"frames_after_first_with_partial_damage\":{partial},\"frames_with_pixel_change\":{frames_with_change},\"changes_outside_reported_damage\":{uncovered_changes},\"first_frame_damage_area\":{},\"full_area\":{full}}}",
        target,
        st.stopped,
        pct(0.0),
        pct(0.5),
        pct(0.95),
        pct(1.0),
        damage_areas.first().copied().unwrap_or(0)
    );
}
