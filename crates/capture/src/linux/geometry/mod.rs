//! Geometry providers for Linux compositors (spike S5).

mod cosmic;
mod fullscreen;
mod hyprland;
mod kwin;
mod niri;
mod outputs;
mod sway;
pub(crate) mod xwayland;

use std::sync::OnceLock;
use std::time::Duration;

pub use crate::geometry::OutputInfo;
pub use cosmic::CosmicToplevelProvider;
pub use fullscreen::FullscreenProvider;
pub use hyprland::HyprlandProvider;
pub use kwin::KwinScriptProvider;
pub use niri::NiriProvider;
pub(crate) use outputs::OutputTracker;
pub use outputs::list_outputs;
pub use sway::SwayProvider;
pub use xwayland::XWaylandProvider;

use crate::geometry::{ChainProvider, Compositor, GeometryError, GeometryProvider, OutputList};
use iwr_core::Rect;

/// One small tokio runtime for all D-Bus work (zbus with its tokio feature
/// needs one; its worker keeps connections alive between calls).
pub(crate) fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RT: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("iwr-capture-dbus")
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Run `fut` on the crate's runtime and wait for it on this thread. Unlike
/// `Runtime::block_on`, this works from any thread, including one inside the
/// caller's own tokio runtime (a `spawn_blocking` thread, say).
pub(crate) fn run<F>(fut: F) -> Result<F::Output, String>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let rt = runtime()?;
    let (tx, rx) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx.recv()
        .map_err(|_| "the D-Bus task was dropped".to_string())
}

fn socket_answers(path: &std::path::Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

/// Which compositor runs this session, probed (not guessed from
/// `XDG_CURRENT_DESKTOP`, which a nested session may inherit from its host).
pub fn detect_compositor() -> Compositor {
    if hyprland::socket_path().is_some_and(|p| socket_answers(&p)) {
        return Compositor::Hyprland;
    }
    if std::env::var_os("SWAYSOCK").is_some_and(|p| socket_answers(p.as_ref())) {
        return Compositor::Sway;
    }
    if std::env::var_os("NIRI_SOCKET").is_some_and(|p| socket_answers(p.as_ref())) {
        return Compositor::Niri;
    }
    if outputs::has_global("zcosmic_toplevel_info_v1") {
        return Compositor::Cosmic;
    }
    if kwin::kwin_on_bus() {
        return Compositor::Kwin;
    }
    Compositor::Unknown
}

/// The chain for the running compositor ([`assemble`]).
pub(crate) fn detect() -> ChainProvider {
    let comp = detect_compositor();
    let ipc: Result<Box<dyn GeometryProvider>, GeometryError> = match comp {
        Compositor::Cosmic => CosmicToplevelProvider::new().map(|p| Box::new(p) as _),
        Compositor::Sway => SwayProvider::new().map(|p| Box::new(p) as _),
        Compositor::Kwin => KwinScriptProvider::new().map(|p| Box::new(p) as _),
        Compositor::Hyprland => HyprlandProvider::new().map(|p| Box::new(p) as _),
        Compositor::Niri => NiriProvider::new().map(|p| Box::new(p) as _),
        Compositor::Unknown => Err(GeometryError::Unavailable("unknown compositor".into())),
    };
    let ipc = ipc
        .inspect_err(|e| tracing::debug!(error = %e, "no compositor IPC geometry"))
        .ok();
    let xwayland = std::env::var_os("DISPLAY")
        .and_then(|_| {
            XWaylandProvider::new()
                .inspect_err(|e| tracing::debug!(error = %e, "no XWayland geometry"))
                .ok()
        })
        .map(|p| Box::new(p) as Box<dyn GeometryProvider>);
    let outputs = FullscreenProvider::new()
        .inspect_err(|e| tracing::debug!(error = %e, "no fullscreen detection"))
        .ok()
        .map(|p| Box::new(p) as Box<dyn OutputList>);
    assemble(comp, ipc, xwayland, outputs)
}

/// The chain's order (agent-notes/capture.md "Window geometry"): the
/// compositor's IPC first, since only it knows its own fullscreen state and
/// it answers in logical units; XWayland only where the IPC cannot answer
/// (no IPC, a failed query, a window it cannot see); image search last.
/// Fullscreen detection by size, from `outputs`, checks the answer
/// (`crate::geometry`'s `fullscreen.rs`).
pub(crate) fn assemble(
    comp: Compositor,
    ipc: Option<Box<dyn GeometryProvider>>,
    xwayland: Option<Box<dyn GeometryProvider>>,
    outputs: Option<Box<dyn OutputList>>,
) -> ChainProvider {
    let chain = ChainProvider::new(comp, ipc.into_iter().chain(xwayland).collect());
    match outputs {
        Some(o) => chain.with_fullscreen(o),
        None => chain,
    }
}

/// The output containing the point, and the point made output-local.
pub(crate) fn to_output_local(
    outputs: &[OutputInfo],
    global: Rect,
) -> (Rect, Option<String>, Option<Rect>) {
    let (cx, cy) = (global.x + 1.0, global.y + 1.0);
    match outputs.iter().find(|o| {
        cx >= o.logical.x && cy >= o.logical.y && cx < o.logical.right() && cy < o.logical.bottom()
    }) {
        Some(o) => (
            global.translate(-o.logical.x, -o.logical.y),
            Some(o.name.clone()),
            Some(o.logical),
        ),
        None => (global, None, None),
    }
}

/// An IPC failure as a [`GeometryError`].
pub(crate) fn json_err(what: &str, e: impl std::fmt::Display) -> GeometryError {
    GeometryError::Failed(format!("{what}: {e}"))
}

pub(crate) const IPC_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn rect_from(v: &serde_json::Value) -> Option<Rect> {
    // Accepts {"x","y","width","height"} objects and [x, y, w, h] arrays.
    if let Some(a) = v.as_array() {
        let n: Vec<f64> = a.iter().filter_map(serde_json::Value::as_f64).collect();
        return (n.len() == 4)
            .then(|| Rect::new(n[0] as f32, n[1] as f32, n[2] as f32, n[3] as f32));
    }
    let f = |k: &str| v.get(k).and_then(serde_json::Value::as_f64);
    Some(Rect::new(
        f("x")? as f32,
        f("y")? as f32,
        f("width")? as f32,
        f("height")? as f32,
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn run_works_from_inside_another_runtime() {
        // The app may call a backend from a spawn_blocking thread of its own
        // tokio runtime, where Runtime::block_on would panic.
        let outer = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let v = outer.block_on(async {
            tokio::task::spawn_blocking(|| super::run(async { 40 + 2 }))
                .await
                .unwrap()
        });
        assert_eq!(v, Ok(42));
    }

    #[test]
    fn rects_parse_from_objects_and_arrays() {
        let r = iwr_core::Rect::new(1.0, 2.0, 3.0, 4.0);
        assert_eq!(super::rect_from(&serde_json::json!([1, 2, 3, 4])), Some(r));
        assert_eq!(
            super::rect_from(&serde_json::json!({"x": 1, "y": 2, "width": 3, "height": 4})),
            Some(r)
        );
        assert_eq!(super::rect_from(&serde_json::json!([1, 2])), None);
    }
}
