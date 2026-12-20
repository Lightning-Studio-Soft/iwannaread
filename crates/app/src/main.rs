//! `iwannaread` binary.
//!
//! ```text
//! iwannaread overlay [--text T] [--speaker S] [--panel X,Y,W,H] [--log FILE]
//! iwannaread ctl arrange|read|toggle|status|quit|settings|setup|over-source|text T|move X Y|nudge DX DY|panel X Y W H
//!                |grid C R|anchor stay|follow|cover|text-size N|line GEN SRC [SPK]|delta GEN T|done GEN
//!                |error MSG|game-rect X Y W H|game-unplaced MSG|mirror-unplaced|source-rect X Y W H|external W H|off|select|area X Y W H [DISPLAY]
//!                |clear-area|display subtitle|in-place|copy|frame PNG [X Y W H]|block-delta GEN I T
//!                |setting KEY VALUE|pause|resume|game APP_ID|json CMD
//! iwannaread run [options]     (overlay + translation pipeline; see run.rs)
//! iwannaread download-models [--models DIR] [--all]   (what `run` downloads on first use)
//! iwannaread probe
//! iwannaread --version | --licence | --credits   (the GPL's notices; about.rs)
//! ```
//!
//! On Windows the exe is a GUI program, so a start from Explorer opens no
//! console window; started from a terminal it writes there (console.rs).
//! At a prompt `iwannaread` runs `iwannaread.com` (crates/cli), which waits
//! for this exe and gives its exit code.
// Not for test builds: the test harness prints to the console.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod about;
mod cards;
#[cfg(windows)]
mod console;
#[cfg(windows)]
mod crash_log;
// `run` and what only it uses are built where the overlay is.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(dead_code)
)]
mod first_run;
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(dead_code)
)]
mod frames;
#[cfg(target_os = "linux")]
mod gpu;
mod hf;
mod history;
#[cfg(target_os = "linux")]
mod id_move;
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    allow(dead_code)
)]
mod local_ai;
#[cfg(any(target_os = "macos", test))]
mod mac;
mod overlay;
mod phone;
mod picture;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod run;
mod settings;
mod settings_hf;
mod settings_recommended;
mod shell;
mod themes;

use std::process::ExitCode;

use iwr_bus::{Command, Display, Reply};

fn usage() -> ExitCode {
    eprintln!(
        "usage:\n  iwannaread overlay [--text T] [--speaker S] [--panel X,Y,W,H] [--log FILE]\n  \
         iwannaread ctl <verb> [args]   (see the module docs for verbs)\n  \
         iwannaread run [--window TITLE] [--region dialogue|X,Y,W,H] [--translator opus-mt|llama|openrouter] ...\n  \
         iwannaread download-models [--models DIR] [--all]\n  \
         iwannaread probe\n  \
         iwannaread --version | --licence | --credits"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    // Windows: print to the terminal this was started from, if any.
    #[cfg(windows)]
    console::attach_parent();
    // Test runs: a native crash's stack to IWR_CRASH_LOG.
    #[cfg(windows)]
    crash_log::install();
    #[cfg(target_os = "linux")]
    STARTED.get_or_init(std::time::Instant::now);
    // A start from Finder has nowhere to print: the log file (mac.rs).
    #[cfg(target_os = "macos")]
    let colours = !(mac::bundle().is_some() && mac::log_to_file());
    #[cfg(not(target_os = "macos"))]
    let colours = true;
    {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::util::SubscriberInitExt as _;
        // The log's filter applies to the log only: `IWR_SPAN_LOG=FILE` records
        // every pipeline span whatever RUST_LOG says (docs/phase2/quality.md).
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "warn,iwannaread=info".into());
        let registry = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(colours && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()))
                .with_filter(filter),
        );
        let registry = registry.with(iwr_pipeline::span_log::from_env());
        registry.init();
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    // Finder starts an app with no arguments: that is `run`.
    #[cfg(target_os = "macos")]
    let args = mac::arguments(args, mac::bundle().is_some());
    // The GPL's notices (about.rs), before anything starts.
    if let Some(notice) = args.first().and_then(|a| about::for_flag(a)) {
        // Not `print!`: `iwannaread --credits | head` closes the pipe early,
        // which is not an error worth a panic.
        use std::io::Write;
        let _ = std::io::stdout().lock().write_all(notice.as_bytes());
        return ExitCode::SUCCESS;
    }
    match args.first().map(String::as_str) {
        Some("overlay") => run_overlay(&args[1..]),
        Some("ctl") => ctl(&args[1..]),
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        Some("run") => {
            if let Some(code) = hand_over() {
                return code;
            }
            #[cfg(target_os = "linux")]
            {
                // A renamed Flatpak: bring the old app id's files over once.
                id_move::move_once();
                // The overlay's graphics API, while no other thread runs (gpu.rs).
                let gpu = gpu::choose_backend();
                tracing::info!(%gpu, "graphics");
            }
            // First run of a package: fetch the models before the pipeline
            // looks for them.
            if let Err(e) = first_run::prepare(&args[1..]) {
                eprintln!("iwannaread run: {e}");
                return ExitCode::FAILURE;
            }
            run::run(&args[1..])
        }
        Some("download-models") => first_run::download(&args[1..]),
        // Known verbs that this platform does not have: say so, rather than
        // print the usage as if the verb were mistyped.
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        Some(verb @ "run") => {
            eprintln!(
                "iwannaread {verb}: {}",
                iwr_core::NotYetImplemented::on_current_platform("translating a game")
            );
            ExitCode::from(3)
        }
        Some("probe") => {
            let detection = iwr_surface::detect::detect();
            let mut out = serde_json::to_value(&detection).unwrap_or_default();
            // The probe names the backend this platform uses; whether this
            // build has it yet is a separate question (Win32 is phase 3).
            if let Some(o) = out.as_object_mut() {
                o.insert(
                    "implemented".into(),
                    detection.backend.is_some_and(|b| b.implemented()).into(),
                );
                // What the backend promises: stacking, input regions, the
                // sheet, capture exclusion (the frozen surface API).
                if let Some(b) = detection.backend {
                    o.insert(
                        "surface".into(),
                        serde_json::to_value(iwr_surface::for_backend(b).capabilities())
                            .unwrap_or_default(),
                    );
                }
            }
            // What draws the overlay here (gpu.rs): on NVIDIA, whether its
            // Vulkan surfaces can be transparent.
            #[cfg(target_os = "linux")]
            if let Some(o) = out.as_object_mut() {
                o.insert("gpu".into(), gpu::choose_backend());
                // Where OCR would run, as `run` decides it.
                let wanted = iwr_store::settings::Settings::load_default_location()
                    .map(|r| r.settings.advanced.ocr_gpu)
                    .unwrap_or(true);
                o.insert("ocr".into(), gpu::ocr_on_gpu(wanted).1);
            }
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            if detection.backend.is_some() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        _ => usage(),
    }
}

/// Started again (the menu entry, a desktop icon) while it runs: a second
/// instance would find the capture card busy and draw a second overlay, so
/// the running one opens its settings instead. `None`: nothing answers on the
/// control socket, so this is the only instance.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn hand_over() -> Option<ExitCode> {
    let path = iwr_bus::control::socket_path();
    match iwr_bus::control::send(&path, &Command::OpenSettings) {
        Ok(Reply::Error { message }) => {
            // Something answers on the socket, so a second overlay would
            // still clash with it; say what happened instead of "open".
            tracing::warn!(%message, path = %path.display(), "already running, but it did not open its settings");
            eprintln!("iwannaread is already running, but it did not open its settings: {message}");
            Some(ExitCode::FAILURE)
        }
        Ok(reply) => {
            tracing::info!(?reply, path = %path.display(), "already running: opened its settings");
            eprintln!("iwannaread is already running; its settings are open");
            Some(ExitCode::SUCCESS)
        }
        Err(_) => None,
    }
}

/// `iwannaread overlay`: the overlay alone, on the backend detection picks
/// (layer-shell or X11 on Linux, Win32 on Windows, AppKit on macOS).
fn run_overlay(args: &[String]) -> ExitCode {
    #[cfg(target_os = "linux")]
    {
        id_move::move_once();
        // The overlay's graphics API, while no other thread runs (gpu.rs).
        let gpu = gpu::choose_backend();
        tracing::info!(%gpu, "graphics");
    }
    let options = match overlay::Options::parse(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return usage();
        }
    };
    let detection = iwr_surface::detect::detect();
    // Test hook: skip detection so iced_layershell itself meets a compositor
    // without layer-shell (verifies the vendored no-panic patch).
    let forced = std::env::var_os("IWR_FORCE_LAYER_SHELL").is_some();
    let backend = if forced {
        Some(iwr_surface::Backend::WaylandLayerShell)
    } else {
        detection.backend
    };
    let Some(backend) = backend else {
        eprintln!("no overlay backend here: {}", detection.reason);
        return ExitCode::from(3);
    };
    if let Err(e) = overlay::use_backend(backend) {
        eprintln!(
            "no implemented overlay backend here: {e} ({})",
            detection.reason
        );
        return ExitCode::from(3);
    }
    overlay_result(overlay::run(
        overlay::Options {
            compositor_blur: overlay::compositor_blur(&detection),
            watch_blur: overlay::watch_blur(&detection),
            ..options
        },
        None,
    ))
}

fn rect4(a: &[String]) -> Option<(f32, f32, f32, f32)> {
    match a {
        [x, y, w, h] => Some((
            x.parse().ok()?,
            y.parse().ok()?,
            w.parse().ok()?,
            h.parse().ok()?,
        )),
        _ => None,
    }
}

/// Parse `iwannaread ctl <verb> [args]`. `ctl json '<command json>'` sends any
/// command verbatim.
fn parse_ctl(args: &[String]) -> Option<Command> {
    let (verb, rest) = args.split_first()?;
    Some(match (verb.as_str(), rest) {
        ("arrange", []) => Command::Arrange,
        ("read", []) => Command::Read,
        ("read-now", []) => Command::ReadNow,
        ("toggle", []) => Command::Toggle,
        ("status", []) => Command::Status,
        ("quit", []) => Command::Quit,
        ("settings", []) => Command::OpenSettings,
        ("setup", []) => Command::Setup,
        ("over-source", []) => Command::OverSource,
        ("text", [t]) => Command::SetText { text: t.clone() },
        ("move", [x, y]) => Command::MovePanel {
            x: x.parse().ok()?,
            y: y.parse().ok()?,
        },
        ("nudge", [dx, dy]) => Command::Nudge {
            dx: dx.parse().ok()?,
            dy: dy.parse().ok()?,
        },
        ("panel", r) => {
            let (x, y, width, height) = rect4(r)?;
            Command::SetPanel {
                x,
                y,
                width,
                height,
            }
        }
        ("external", [off]) if off == "off" => Command::External {
            width: 0.0,
            height: 0.0,
        },
        ("external", [w, h]) => Command::External {
            width: w.parse().ok()?,
            height: h.parse().ok()?,
        },
        ("game-rect", r) => {
            let (x, y, width, height) = rect4(r)?;
            Command::GameRect {
                x,
                y,
                width,
                height,
            }
        }
        ("source-rect", r) => {
            let (x, y, width, height) = rect4(r)?;
            Command::SourceRect {
                x,
                y,
                width,
                height,
            }
        }
        ("grid", [c, r]) => Command::Grid {
            col: c.parse().ok()?,
            row: r.parse().ok()?,
        },
        ("anchor", [m]) => Command::Anchor { mode: m.clone() },
        ("text-size", [s]) => Command::TextSize {
            steps: s.parse().ok()?,
        },
        ("line", [g, src]) => Command::Line {
            generation: g.parse().ok()?,
            source: src.clone(),
            speaker: None,
        },
        ("line", [g, src, spk]) => Command::Line {
            generation: g.parse().ok()?,
            source: src.clone(),
            speaker: Some(spk.clone()),
        },
        ("delta", [g, t]) => Command::Delta {
            generation: g.parse().ok()?,
            text: t.clone(),
        },
        ("done", [g]) => Command::Done {
            generation: g.parse().ok()?,
        },
        ("error", [m]) => Command::Error { message: m.clone() },
        ("game-unplaced", [m]) => Command::GameUnplaced {
            message: m.clone(),
            away: false,
        },
        ("mirror-unplaced", []) => Command::MirrorUnplaced,
        ("select", []) => Command::Select,
        ("pause", []) => Command::Pause { paused: true },
        ("game", [id]) => Command::Game {
            executable: None,
            window_class: None,
            app_id: Some(id.clone()),
        },
        ("resume", []) => Command::Pause { paused: false },
        ("peek", [on]) if on == "on" || on == "off" => Command::Peek { on: on == "on" },
        ("setting", [k, v]) => Command::Setting {
            key: k.clone(),
            value: v.clone(),
        },
        ("clear-area", []) => Command::ClearArea,
        ("area", r) if r.len() == 4 || r.len() == 5 => {
            let (x, y, width, height) = rect4(&r[..4])?;
            let display = match r.get(4) {
                Some(d) => Some(Display::parse(d)?),
                None => None,
            };
            Command::SetArea {
                x,
                y,
                width,
                height,
                display,
            }
        }
        ("display", [d]) => Command::SetDisplay {
            display: Display::parse(d)?,
        },
        ("frame", [p]) => Command::Frame {
            path: p.into(),
            rect: None,
        },
        ("frame", [p, r @ ..]) => {
            let (x, y, width, height) = rect4(r)?;
            Command::Frame {
                path: p.into(),
                rect: Some(iwr_core::Rect::new(x, y, width, height)),
            }
        }
        ("block-delta", [g, i, t]) => Command::BlockDelta {
            generation: g.parse().ok()?,
            index: i.parse().ok()?,
            text: t.clone(),
        },
        ("json", [j]) => serde_json::from_str(j).ok()?,
        _ => return None,
    })
}

fn ctl(args: &[String]) -> ExitCode {
    let Some(cmd) = parse_ctl(args) else {
        return usage();
    };
    match iwr_bus::control::send(&iwr_bus::control::socket_path(), &cmd) {
        Ok(reply) => {
            println!("{}", serde_json::to_string(&reply).unwrap_or_default());
            if matches!(reply, Reply::Error { .. }) {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("ctl failed: {e}");
            ExitCode::FAILURE
        }
    }
}

/// When this process started: a run that lasted [`STEADY_RUN`] resets the
/// compositor-restart count.
#[cfg(target_os = "linux")]
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// How long a run must last for its compositor loss to count as the first
/// in a row again.
#[cfg(target_os = "linux")]
const STEADY_RUN: std::time::Duration = std::time::Duration::from_secs(180);

/// The compositor losses in a row before this one: `IWR_RECONNECTS` (set by
/// the previous start), or none when this run lasted [`STEADY_RUN`], so a
/// KWin crash once a day never uses up the limit.
#[cfg(target_os = "linux")]
fn losses_in_a_row(env: Option<&str>, lasted: std::time::Duration) -> u32 {
    if lasted >= STEADY_RUN {
        return 0;
    }
    env.and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// The compositor went away: KWin's wrapper restarts a crashed KWin within a
/// second, on the same socket (the real-card PC), and Qt apps
/// reconnect. Wait for it to answer again (30 s at most), then start this
/// program again with the same arguments, at most 5 times in a row (a run
/// of [`STEADY_RUN`] starts the count again). Returns only when that cannot
/// be done.
#[cfg(target_os = "linux")]
fn start_again_after_compositor_loss() -> ExitCode {
    use std::os::unix::process::CommandExt;
    const TIMES: u32 = 5;
    let lasted = STARTED.get().map(|t| t.elapsed()).unwrap_or_default();
    let done = losses_in_a_row(std::env::var("IWR_RECONNECTS").ok().as_deref(), lasted);
    if done >= TIMES {
        eprintln!("the compositor went away {TIMES} times in a row; not starting again");
        return ExitCode::FAILURE;
    }
    let display = std::env::var("WAYLAND_DISPLAY")
        .or_else(|_| std::env::var("IWR_WAYLAND_DISPLAY"))
        .unwrap_or_default();
    let socket = if display.starts_with('/') {
        std::path::PathBuf::from(&display)
    } else {
        match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(dir) if !display.is_empty() => std::path::Path::new(&dir).join(&display),
            _ => {
                eprintln!("the compositor went away, and there is no socket to wait for");
                return ExitCode::FAILURE;
            }
        }
    };
    eprintln!(
        "the compositor went away; waiting for it at {}",
        socket.display()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        if std::time::Instant::now() > deadline {
            eprintln!("the compositor did not come back within 30 s");
            return ExitCode::FAILURE;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    // A moment for the new compositor to set up its globals.
    std::thread::sleep(std::time::Duration::from_secs(1));
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::FAILURE;
    };
    eprintln!("the compositor is back: starting again");
    let err = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env("IWR_RECONNECTS", (done + 1).to_string())
        .exec();
    eprintln!("cannot start again: {err}");
    ExitCode::FAILURE
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn compositor_losses_count_in_a_row_and_a_steady_run_resets_them() {
        // The first loss: nothing counted yet.
        assert_eq!(losses_in_a_row(None, Duration::from_secs(2)), 0);
        // Crashing again soon after a restart: the count goes on.
        assert_eq!(losses_in_a_row(Some("4"), Duration::from_secs(10)), 4);
        assert_eq!(
            losses_in_a_row(Some("4"), STEADY_RUN - Duration::from_secs(1)),
            4
        );
        // A run that lasted: the next loss is the first in a row again.
        assert_eq!(losses_in_a_row(Some("4"), STEADY_RUN), 0);
        assert_eq!(losses_in_a_row(Some("5"), Duration::from_secs(3600)), 0);
        // A garbled value counts as none.
        assert_eq!(losses_in_a_row(Some("x"), Duration::from_secs(1)), 0);
    }
}

/// The exit code for the overlay's result.
fn overlay_result(result: Result<(), iced_layershell::Error>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // A lost Wayland or X connection (Linux only).
        #[cfg(target_os = "linux")]
        Err(iced_layershell::Error::ConnectionLost(_)) => start_again_after_compositor_loss(),
        Err(e) => {
            let mut msg = format!("overlay failed: {e}");
            let mut source = std::error::Error::source(&e);
            while let Some(s) = source {
                msg.push_str(&format!(": {s}"));
                source = s.source();
            }
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
