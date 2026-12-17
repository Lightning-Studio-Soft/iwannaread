//! sway (and i3-IPC wlroots compositors): `GET_TREE` over `$SWAYSOCK`.
//! The content origin is `rect + window_rect`: `rect` is the container with
//! border and title bar, `window_rect` is relative to it (S5). Works for
//! tiled and floating, Wayland and X11 windows.
//!
//! A second connection subscribes to `window`, `output` and `workspace`
//! events; it is the provider's event descriptor, so the geometry thread
//! asks again at once when one arrives. sway 1.12 sends a window event for
//! a window that is created, closed, focused, turned fullscreen or
//! floating, moved to another workspace or output, or, tiled, moved with
//! `move <direction>`. **None for a floating window moved (`move position`,
//! `move <direction>`, a drag) or for a resize**: those wait for the next
//! cadence query, or XWayland's ConfigureNotify for an X11 window
//! (`docs/phase2/geometry.md` "Live: a move is seen at once").

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{IPC_TIMEOUT, json_err, rect_from};
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

const SUBSCRIBE: u32 = 2;
const GET_TREE: u32 = 4;
/// The events that can move, show or hide a window.
const EVENTS: &[u8] = br#"["window","output","workspace"]"#;

pub struct SwayProvider {
    socket: PathBuf,
    /// The subscribed connection, non-blocking; `None` until the first
    /// query, and again after sway closed it.
    events: Option<UnixStream>,
    /// sway refused the subscription: don't ask again.
    no_events: bool,
}

/// Send one i3-IPC message: "i3-ipc", payload length, type, payload.
fn send(s: &mut UnixStream, kind: u32, payload: &[u8]) -> Result<(), GeometryError> {
    let mut msg = b"i3-ipc".to_vec();
    msg.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    msg.extend_from_slice(&kind.to_ne_bytes());
    msg.extend_from_slice(payload);
    s.write_all(&msg).map_err(|e| json_err("sway IPC write", e))
}

/// Read one i3-IPC message's payload.
fn receive(s: &mut UnixStream) -> Result<Value, GeometryError> {
    let mut header = [0u8; 14];
    s.read_exact(&mut header)
        .map_err(|e| json_err("sway IPC read", e))?;
    if &header[..6] != b"i3-ipc" {
        return Err(GeometryError::Failed("sway IPC: bad reply magic".into()));
    }
    let len = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let mut body = vec![0u8; len];
    s.read_exact(&mut body)
        .map_err(|e| json_err("sway IPC read", e))?;
    serde_json::from_slice(&body).map_err(|e| json_err("sway IPC JSON", e))
}

fn connect(socket: &Path) -> Result<UnixStream, GeometryError> {
    let s = UnixStream::connect(socket)
        .map_err(|e| GeometryError::Unavailable(format!("sway IPC socket: {e}")))?;
    s.set_read_timeout(Some(IPC_TIMEOUT))
        .and_then(|()| s.set_write_timeout(Some(IPC_TIMEOUT)))
        .map_err(|e| json_err("sway IPC", e))?;
    Ok(s)
}

impl SwayProvider {
    pub fn new() -> Result<Self, GeometryError> {
        let socket = std::env::var_os("SWAYSOCK")
            .map(PathBuf::from)
            .ok_or_else(|| GeometryError::Unavailable("SWAYSOCK is not set".into()))?;
        Ok(Self::at(socket))
    }

    /// The provider for the sway IPC socket at `socket`.
    pub(crate) fn at(socket: PathBuf) -> Self {
        Self {
            socket,
            events: None,
            no_events: false,
        }
    }

    /// One request on a connection of its own.
    fn request(&self, kind: u32, payload: &[u8]) -> Result<Value, GeometryError> {
        let mut s = connect(&self.socket)?;
        send(&mut s, kind, payload)?;
        receive(&mut s)
    }

    /// Subscribe a new connection to [`EVENTS`].
    fn subscribe(&mut self) {
        let subscribed = connect(&self.socket).and_then(|mut s| {
            send(&mut s, SUBSCRIBE, EVENTS)?;
            let ok = receive(&mut s)?
                .get("success")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            s.set_nonblocking(true)
                .map_err(|e| json_err("sway IPC", e))?;
            Ok(ok.then_some(s))
        });
        match subscribed {
            Ok(Some(s)) => self.events = Some(s),
            Ok(None) => {
                tracing::debug!("sway refused the event subscription; cadence only");
                self.no_events = true;
            }
            Err(e) => tracing::debug!(error = %e, "no sway event subscription"),
        }
    }

    /// Discard the events received so far; their only use is to wake the
    /// thread. Drops the connection when sway closed it.
    fn drain(&mut self) {
        let Some(s) = self.events.as_mut() else {
            return;
        };
        let mut buf = [0u8; 4096];
        loop {
            match s.read(&mut buf) {
                Ok(0) => break self.events = None,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break self.events = None,
            }
        }
    }
}

struct Found {
    node: Value,
    output: Option<(String, iwr_core::Rect)>,
}

fn walk(
    node: &Value,
    output: Option<(String, iwr_core::Rect)>,
    q: &WindowQuery,
    out: &mut Vec<Found>,
) {
    let output = if node.get("type").and_then(Value::as_str) == Some("output") {
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        // __i3 holds the scratchpad: hidden windows.
        if name == "__i3" {
            return;
        }
        node.get("rect").and_then(rect_from).map(|r| (name, r))
    } else {
        output
    };
    let is_view =
        node.get("pid").is_some_and(|p| !p.is_null()) && node.get("window_rect").is_some();
    if is_view {
        let title = node.get("name").and_then(Value::as_str).unwrap_or("");
        let props = node.get("window_properties");
        let app_id = node
            .get("app_id")
            .and_then(Value::as_str)
            .or_else(|| props.and_then(|p| p.get("class")).and_then(Value::as_str))
            .unwrap_or("");
        let pid = node.get("pid").and_then(Value::as_u64).map(|p| p as u32);
        if q.matches(title, app_id, pid) {
            out.push(Found {
                node: node.clone(),
                output: output.clone(),
            });
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node.get(key).and_then(Value::as_array) {
            for c in children {
                walk(c, output.clone(), q, out);
            }
        }
    }
}

impl GeometryProvider for SwayProvider {
    fn id(&self) -> &'static str {
        "sway-ipc"
    }

    fn event_fds(&self) -> Vec<std::os::fd::BorrowedFd<'_>> {
        use std::os::fd::AsFd;
        self.events.iter().map(AsFd::as_fd).collect()
    }

    fn drain_events(&mut self) {
        self.drain();
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        // Drain before the query: an event arriving after it wakes the
        // thread for one more.
        self.drain();
        if self.events.is_none() && !self.no_events {
            self.subscribe();
        }
        let tree = self.request(GET_TREE, b"")?;
        let mut found = vec![];
        walk(&tree, None, window, &mut found);
        let Some(f) = found.into_iter().next() else {
            return Ok(None);
        };
        let (Some(rect), Some(wr)) = (
            f.node.get("rect").and_then(rect_from),
            f.node.get("window_rect").and_then(rect_from),
        ) else {
            return Ok(None);
        };
        let content = iwr_core::Rect::new(rect.x + wr.x, rect.y + wr.y, wr.width, wr.height);
        let (ox, oy) = f.output.as_ref().map_or((0.0, 0.0), |(_, r)| (r.x, r.y));
        Ok(Some(WindowGeometry {
            rect: content.translate(-ox, -oy),
            decorated: Some(rect.translate(-ox, -oy)),
            output: f.output.as_ref().map(|(n, _)| n.clone()),
            output_rect: f.output.map(|(_, r)| r),
            fullscreen: f
                .node
                .get("fullscreen_mode")
                .and_then(Value::as_u64)
                .is_some_and(|m| m > 0),
            source: "sway-ipc",
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::FrameGeometryTracker;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// A fake sway: answers GET_TREE with one floating window at `x`, and
    /// SUBSCRIBE with success, keeping the subscriber to send events to.
    struct FakeSway {
        path: PathBuf,
        x: Arc<AtomicI64>,
        subscribers: Arc<Mutex<Vec<UnixStream>>>,
    }

    fn tree(x: i64) -> Value {
        serde_json::json!({
            "type": "root", "name": "root", "rect": {"x": 0, "y": 0, "width": 1280, "height": 800},
            "nodes": [{
                "type": "output", "name": "HEADLESS-1",
                "rect": {"x": 0, "y": 0, "width": 1280, "height": 800},
                "nodes": [{"type": "workspace", "name": "1", "nodes": [], "floating_nodes": [{
                    "type": "floating_con", "name": "game", "pid": 42, "app_id": "game",
                    "fullscreen_mode": 0,
                    "rect": {"x": x, "y": 100, "width": 804, "height": 527},
                    "window_rect": {"x": 2, "y": 25, "width": 800, "height": 500},
                }]}],
            }],
        })
    }

    fn reply(s: &mut UnixStream, kind: u32, body: &Value) {
        let body = body.to_string();
        let mut msg = b"i3-ipc".to_vec();
        msg.extend_from_slice(&(body.len() as u32).to_ne_bytes());
        msg.extend_from_slice(&kind.to_ne_bytes());
        msg.extend_from_slice(body.as_bytes());
        let _ = s.write_all(&msg);
    }

    impl FakeSway {
        fn start() -> Self {
            let path =
                std::env::temp_dir().join(format!("iwr-fake-sway-{}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).unwrap();
            let x = Arc::new(AtomicI64::new(100));
            let subscribers = Arc::new(Mutex::new(vec![]));
            let (x2, subs2) = (Arc::clone(&x), Arc::clone(&subscribers));
            std::thread::spawn(move || {
                for mut s in listener.incoming().flatten() {
                    let mut header = [0u8; 14];
                    if s.read_exact(&mut header).is_err() {
                        continue;
                    }
                    let len = u32::from_ne_bytes([header[6], header[7], header[8], header[9]]);
                    let kind = u32::from_ne_bytes([header[10], header[11], header[12], header[13]]);
                    let mut payload = vec![0u8; len as usize];
                    let _ = s.read_exact(&mut payload);
                    match kind {
                        SUBSCRIBE => {
                            reply(&mut s, SUBSCRIBE, &serde_json::json!({"success": true}));
                            subs2.lock().unwrap().push(s);
                        }
                        GET_TREE => reply(&mut s, GET_TREE, &tree(x2.load(Ordering::SeqCst))),
                        _ => {}
                    }
                }
            });
            Self {
                path,
                x,
                subscribers,
            }
        }

        /// Move the window without telling anyone (sway's `move position`).
        fn move_quietly(&self, x: i64) {
            self.x.store(x, Ordering::SeqCst);
        }

        /// Move it and send a window event (a tiled `move <direction>`).
        fn move_with_event(&self, x: i64) {
            self.move_quietly(x);
            for s in self.subscribers.lock().unwrap().iter_mut() {
                reply(s, 0x8000_0003, &serde_json::json!({"change": "move"}));
            }
        }
    }

    impl Drop for FakeSway {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn content_x(t: &mut FrameGeometryTracker) -> f32 {
        t.geometry_for(800, 500).map_or(f32::NAN, |g| g.content.x)
    }

    /// Until `x` shows or `limit` passes: how long it took.
    fn time_until(t: &mut FrameGeometryTracker, x: f32, limit: Duration) -> Option<Duration> {
        let start = Instant::now();
        while start.elapsed() < limit {
            if content_x(t) == x {
                return Some(start.elapsed());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }

    #[test]
    fn a_window_event_wakes_the_thread_well_before_the_cadence() {
        let sway = FakeSway::start();
        // A cadence of 10 s: only an event can explain a quick answer.
        let mut t = FrameGeometryTracker::new(Duration::from_secs(10));
        t.set_provider(Some(Box::new(SwayProvider::at(sway.path.clone()))));
        t.reset(Some(WindowQuery::by_title("game")));
        t.prime_with(Some((800, 500)), Duration::from_secs(5));
        assert_eq!(content_x(&mut t), 102.0);

        // Without an event the move is not seen: the cadence is 10 s.
        sway.move_quietly(300);
        assert_eq!(time_until(&mut t, 302.0, Duration::from_millis(300)), None);

        // With one it is, within a few milliseconds (MIN_EVENT_GAP is 16).
        sway.move_with_event(500);
        let took = time_until(&mut t, 502.0, Duration::from_secs(2));
        eprintln!("moved with an event: seen after {took:?}");
        assert!(
            took.is_some_and(|d| d < Duration::from_millis(100)),
            "{took:?}"
        );

        // Again: the subscription stays, events keep working.
        sway.move_with_event(700);
        let took = time_until(&mut t, 702.0, Duration::from_secs(2));
        assert!(
            took.is_some_and(|d| d < Duration::from_millis(100)),
            "{took:?}"
        );
    }
}
