//! Portal ScreenCast of one WINDOW with persist_mode=2 and a restore token,
//! for the KDE, COSMIC and GNOME portal backends.
//!
//! ```text
//! iwr-portal-window --token-file PATH --app-id ID [--types window|monitor]
//!                   [--frames STEM] [--buffers N] [--grab-timeout SECONDS] [--hold SECONDS]
//! ```
//!
//! 1. Registers the host app id (so persistent permissions have an owner).
//! 2. CreateSession, SelectSources(types, persist_mode=2, cursor hidden,
//!    restore_token from --token-file when present), Start.
//! 3. Prints one JSON line on stdout with the Start result and its timing, and
//!    writes the fresh restore token back to --token-file.
//! 4. With --frames: OpenPipeWireRemote, then GStreamer's pipewiresrc on the
//!    fd the portal hands out pulls N buffers to STEM-bufNN.png.
//! 5. Holds the session for --hold seconds, then closes it.
//!
//! Progress goes to stderr with a monotonic timestamp, so a driver script can
//! tell when Start was sent (the picker, if any, appears after that line).
//!
//! Safety: refuses to run unless XDG_RUNTIME_DIR is a harness runtime dir
//! (a path containing `/iwr-rt`, such as `/tmp/iwr-<uid>/iwr-rt<N>`) and the
//! session bus is not the live one.
use ashpd::desktop::{
    PersistMode,
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::time::{Duration, Instant};

fn arg(key: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == key)
        .and_then(|i| a.get(i + 1).cloned())
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn log(t0: Instant, msg: &str) {
    eprintln!("[{:8.3}] {msg}", t0.elapsed().as_secs_f64());
}

fn refuse_live_session() {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if !rt.contains("/iwr-rt") || bus.is_empty() || bus.contains("/run/user/") {
        eprintln!(
            "refusing to run: XDG_RUNTIME_DIR={rt:?} DBUS_SESSION_BUS_ADDRESS={bus:?} look like the live session"
        );
        std::process::exit(2);
    }
}

/// Pull `n` buffers from the portal's PipeWire remote with gst-launch,
/// passing the fd to the child (it is O_CLOEXEC in this process).
fn grab(t0: Instant, fd: &OwnedFd, node: u32, stem: &str, n: u32, timeout: f64) -> i32 {
    let gst = std::env::var("GST_LAUNCH").unwrap_or_else(|_| "gst-launch-1.0".into());
    let raw = fd.as_raw_fd();
    let mut cmd = std::process::Command::new(gst);
    cmd.args([
        "-q",
        "pipewiresrc",
        &format!("fd={raw}"),
        &format!("path={node}"),
        "always-copy=true",
        &format!("num-buffers={n}"),
        "!",
        "videoconvert",
        "!",
        "video/x-raw,format=RGB",
        "!",
        "pngenc",
        "!",
        "multifilesink",
        &format!("location={stem}-buf%02d.png"),
    ]);
    // SAFETY: fcntl is async-signal-safe; it only clears FD_CLOEXEC on the
    // portal fd in the forked child so gst-launch inherits it.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(raw, libc::F_SETFD, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    log(
        t0,
        &format!("gst: pipewiresrc fd={raw} path={node} num-buffers={n}"),
    );
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(t0, &format!("gst: spawn failed: {e}"));
            return -1;
        }
    };
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                log(t0, &format!("gst: exit {st}"));
                return st.code().unwrap_or(-1);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                log(
                    t0,
                    &format!(
                        "gst: timeout after {timeout} s, killed (fewer than {n} buffers: the source sent no new frames)"
                    ),
                );
                return -2;
            }
        }
    }
}

#[tokio::main]
async fn main() -> ashpd::Result<()> {
    refuse_live_session();
    let t0 = Instant::now();
    let token_file = arg("--token-file").expect("--token-file PATH");
    let types: ashpd::enumflags2::BitFlags<SourceType> =
        match arg("--types").as_deref().unwrap_or("window") {
            "monitor" => SourceType::Monitor.into(),
            "window" => SourceType::Window.into(),
            t => panic!("unknown --types {t}"),
        };
    let hold: f64 = arg("--hold").map_or(0.0, |s| s.parse().expect("--hold SECONDS"));
    let frames = arg("--frames");
    let buffers: u32 = arg("--buffers").map_or(6, |s| s.parse().expect("--buffers N"));
    let grab_timeout: f64 =
        arg("--grab-timeout").map_or(30.0, |s| s.parse().expect("--grab-timeout SECONDS"));
    let old_token = std::fs::read_to_string(&token_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(id) = arg("--app-id") {
        let app_id: ashpd::AppID = id.as_str().try_into().expect("valid app id");
        match ashpd::register_host_app(app_id).await {
            Ok(()) => log(t0, &format!("registered host app id {id}")),
            Err(e) => log(t0, &format!("host app registration failed: {e}")),
        }
    }

    let proxy = Screencast::new().await?;
    let version = proxy.version();
    let avail = proxy.available_source_types().await?;
    let session = proxy.create_session(Default::default()).await?;
    log(t0, "CreateSession ok");
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::Hidden)
                .set_sources(types)
                .set_multiple(false)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(old_token.as_deref()),
        )
        .await?;
    log(
        t0,
        &format!(
            "SelectSources ok (persist_mode=2, restore_token={})",
            old_token.as_deref().unwrap_or("none")
        ),
    );
    let t_start = Instant::now();
    log(t0, "Start sent");
    let started = proxy.start(&session, None, Default::default()).await;
    let start_ms = t_start.elapsed().as_millis();
    let response = match started.and_then(|r| r.response()) {
        Ok(r) => r,
        Err(e) => {
            log(t0, &format!("Start failed after {start_ms} ms: {e}"));
            println!(
                "{{\"portal_version\":{version},\"used_restore_token\":{},\"start_ms\":{start_ms},\"error\":{}}}",
                old_token.as_deref().map_or("null".into(), json_str),
                json_str(&e.to_string())
            );
            let _ = std::fs::remove_file(&token_file);
            std::process::exit(3);
        }
    };
    log(t0, &format!("Start answered after {start_ms} ms"));

    let streams: Vec<String> = response
        .streams()
        .iter()
        .map(|s| {
            let pair =
                |p: Option<(i32, i32)>| p.map_or("null".to_string(), |(a, b)| format!("[{a},{b}]"));
            format!(
                "{{\"node_id\":{},\"size\":{},\"position\":{},\"source_type\":{},\"id\":{}}}",
                s.pipe_wire_node_id(),
                pair(s.size()),
                pair(s.position()),
                s.source_type()
                    .map_or("null".to_string(), |t| json_str(&format!("{t:?}"))),
                s.id().map_or("null".into(), json_str)
            )
        })
        .collect();
    let new_token = response.restore_token().map(str::to_string);
    println!(
        "{{\"portal_version\":{version},\"available_source_types\":{},\"used_restore_token\":{},\"start_ms\":{start_ms},\"streams\":[{}],\"new_restore_token\":{}}}",
        json_str(&format!("{avail:?}")),
        old_token.as_deref().map_or("null".into(), json_str),
        streams.join(","),
        new_token.as_deref().map_or("null".into(), json_str),
    );
    match &new_token {
        Some(t) => std::fs::write(&token_file, t).expect("write token"),
        None => {
            let _ = std::fs::remove_file(&token_file);
        }
    }

    if let (Some(stem), Some(stream)) = (frames, response.streams().first()) {
        let fd = proxy
            .open_pipe_wire_remote(&session, Default::default())
            .await?;
        log(t0, &format!("OpenPipeWireRemote fd {}", fd.as_raw_fd()));
        let node = stream.pipe_wire_node_id();
        let st = tokio::task::block_in_place(|| grab(t0, &fd, node, &stem, buffers, grab_timeout));
        log(t0, &format!("frames done (status {st})"));
    }
    if hold > 0.0 {
        log(t0, &format!("holding the session for {hold} s"));
        tokio::time::sleep(Duration::from_secs_f64(hold)).await;
    }
    session.close().await?;
    log(t0, "session closed");
    Ok(())
}
