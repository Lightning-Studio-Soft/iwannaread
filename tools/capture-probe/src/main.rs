//! Drive `iwr-capture` inside an isolated harness session and record what it
//! delivers: frames as PNG, per-frame JSON lines (damage, timestamps,
//! latency, geometry) and a JSON summary on stdout.
//!
//! ```text
//! iwr-capture-probe globals
//! iwr-capture-probe list [--backend x11]
//! iwr-capture-probe window (--title T | --app-id A | --handle H) [--backend x11] [capture options]
//! iwr-capture-probe output [--name N] [--backend x11 [--own-window X,Y,W,H[,RRGGBB]] [--mask-pid P]...] [capture options]
//! iwr-capture-probe portal --restore-key K --token-dir D [--app-id ID] [--window-only]
//!                          [--window-title T] [--window-app-id A] [capture options]
//! iwr-capture-probe geometry [--title T] [--app-id A] [--handle H] [--pid P]
//!                            [--frame-size WxH] [--provider auto|fullscreen|xwayland|cosmic|sway|kwin|hyprland|niri]
//!                            [--repeat N]
//! iwr-capture-probe v4l2 list [--show-serial]          # sysfs only: opens nothing
//! iwr-capture-probe v4l2 info --device D [--allow-hardware]
//! iwr-capture-probe v4l2 capture --device D [--allow-hardware] [--format yuyv|uyvy|nv12|mjpeg]
//!                    [--size WxH] [--device-fps N] [--min-raw-fps N] [--range limited|full]
//!                    [--matrix 709|601] [--change-threshold T] [--change-cell C] [--noise-stats]
//!                    [--lines sim.jsonl] [--png-changed DIR [--png-changed-max N]] [capture options]
//! iwr-capture-probe locate --screen S.png --window W.png [--repeat N]
//! iwr-capture-probe compare --a A.png --b B.png [--region X,Y,W,H]
//!
//! capture options:
//!   --frames N --duration S --max-fps F --idle-ms M (0: no idle frames)
//!   --png-first P --png-last P --png-dir D [--png-every K]
//!   --log frames.jsonl --ticks game.jsonl --reference ref.png [--reference-region X,Y,W,H]
//!   --region X,Y,W,H (window capture: CaptureTarget::WindowRegion) --no-geometry
//!   --map-box X,Y,W,H (frame pixels: Frame::to_logical of the last frame, in the summary)
//!   --timeout S (per next_frame call, default 2) --geometry-interval-ms M (window: cadence, default 250)
//! ```
//!
//! `--ticks` decodes the stimulus' tick strip (`iwr-stimulus --animate-fps`)
//! from every frame and, with the game's log, measures how old each frame's
//! content is when it is delivered. `--reference` counts, per frame, the
//! pixels that differ from a reference PNG (the overlay-exclusion check).
//!
//! It refuses to run outside a harness runtime dir (a path containing `/iwr-rt`)
//! (except in the KDE test VM with `IWR_PROBE_IN_KDE_VM=1`),
//! on the live session bus, or on the live X display `:0`. `v4l2 info` and
//! `v4l2 capture` never open `/dev/video0` or `/dev/video1` (a webcam on the
//! development host), and open only v4l2loopback nodes unless
//! `--allow-hardware` is given. `--lines` matches the changed frames with an
//! `iwr-hdmi-sim` (or `iwr-stimulus`) log's `line_shown` events.

#[cfg(target_os = "linux")]
mod probe;

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(probe::main());
}

#[cfg(windows)]
mod win;

/// Windows: `list`, `monitors`, `window`, `output`, `follow` on a real
/// desktop (`win.rs`; the harness is `windows/desktop.ps1`).
#[cfg(windows)]
fn main() {
    std::process::exit(win::main());
}

#[cfg(target_os = "macos")]
mod mac;

/// macOS: `game`, `list`, `displays`, `window`, `output` on a real desktop
/// (`mac.rs`; docs/phase4/platform.md).
#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(mac::main());
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn main() {
    eprintln!("iwr-capture-probe runs only on Linux, Windows and macOS");
    std::process::exit(2);
}
