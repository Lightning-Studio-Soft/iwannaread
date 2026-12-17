//! Starting `iwannaread run` while it runs (the menu entry or the desktop
//! icon clicked again) must not start a second instance: the capture card
//! would be busy, and a second overlay would draw over the first. It asks
//! the running one to open its settings and exits. Headless: a fake running
//! instance answers on a private control socket, and the second start never
//! gets as far as Wayland or the graphics probe.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command as Process;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use iwr_bus::{Command, Reply};

/// `iwannaread run` cut off from the desktop: no compositor, no buses (the
/// test's own environment may point at a live session), no tray, hotkeys,
/// setup or model download.
fn isolated(socket: &std::path::Path, dir: &std::path::Path) -> Process {
    let mut p = Process::new(env!("CARGO_BIN_EXE_iwannaread"));
    p.arg("run")
        .env("IWR_CONTROL_SOCKET", socket)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            "unix:path=/nonexistent/system_bus_socket",
        )
        .env("IWR_NO_TRAY", "1")
        .env("IWR_NO_HOTKEYS", "1")
        .env("IWR_NO_SETUP", "1")
        .env("IWR_NO_MODEL_DOWNLOAD", "1")
        // The "graphics" line below marks a start that went past the hand-over.
        .env("RUST_LOG", "warn,iwannaread=info")
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_RUNTIME_DIR", dir);
    p
}

#[test]
fn a_second_start_opens_the_running_one_s_settings() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("iwannaread.sock");
    let (tx, rx) = mpsc::channel::<iwr_bus::control::Request>();
    iwr_bus::control::serve(&socket, tx).unwrap();
    let running = std::thread::spawn(move || {
        let (cmd, reply) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        reply.send(Reply::Ok).unwrap();
        cmd
    });

    let t = Instant::now();
    let out = isolated(&socket, dir.path()).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}: {stderr}", out.status);
    assert!(stderr.contains("already running"), "{stderr}");
    assert_eq!(running.join().unwrap(), Command::OpenSettings);
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    // It never started its own overlay.
    assert!(!stderr.contains("graphics"), "{stderr}");
}

#[test]
fn a_stale_socket_is_no_running_instance() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("iwannaread.sock");
    // A socket file nobody listens on (a crashed run).
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let out = isolated(&socket, dir.path()).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    // It went on to start for real (the graphics probe comes right after the
    // hand-over), and then failed for want of a desktop, or of models first:
    // the isolated data directory has none, unless IWR_MODELS_DIR names some.
    assert!(!stderr.contains("already running"), "{stderr}");
    assert!(stderr.contains("graphics"), "{stderr}");
    assert!(
        stderr.contains("no implemented overlay backend")
            || stderr.contains("the OCR models are not installed"),
        "{stderr}"
    );
    assert!(!out.status.success(), "{stderr}");
}
