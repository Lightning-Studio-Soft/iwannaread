//! KWin: a one-shot KWin script, loaded over the session bus, reports every
//! window's geometry back to us through `callDBus()` (the kdotool approach;
//! KWin has no "list windows" D-Bus call). A round trip took 3–4 ms in S5.
//! `clientGeometry` is the content, `frameGeometry` includes the decoration.
//!
//! KWin's own window capture (the ScreenCast portal's window streams) shows
//! the window's `frameGeometry`, title bar included, at its `targetScale`
//! (KWin 6.7 `WindowScreenCastSource::textureSize`). So the content is
//! whichever of the two the frame's size fits ([`find`]).

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use iwr_core::Rect;
use serde_json::Value;
use tokio::sync::mpsc;

use super::{rect_from, run};
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

const PATH: &str = "/io/github/iwannaread/Geometry";
const IFACE: &str = "io.github.iwannaread.Geometry";

struct Receiver(mpsc::UnboundedSender<String>);

#[zbus::interface(name = "io.github.iwannaread.Geometry")]
impl Receiver {
    fn report(&self, json: String) {
        let _ = self.0.send(json);
    }
}

/// Is KWin on the session bus?
pub(crate) fn kwin_on_bus() -> bool {
    run(async {
        let Ok(conn) = zbus::Connection::session().await else {
            return false;
        };
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from("org.kde.KWin") else {
            return false;
        };
        dbus.name_has_owner(name).await.unwrap_or(false)
    })
    .unwrap_or(false)
}

pub struct KwinScriptProvider {
    conn: zbus::Connection,
    // Taken by each query's task and put back.
    rx: Option<mpsc::UnboundedReceiver<String>>,
    script_path: std::path::PathBuf,
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn script(service: &str) -> String {
    format!(
        r#"const out = [];
for (const w of workspace.windowList()) {{
    if (w.deleted || !(w.normalWindow || w.fullScreen)) continue;
    const c = w.clientGeometry, f = w.frameGeometry, o = w.output ? w.output.geometry : null;
    out.push({{caption: String(w.caption), resourceClass: String(w.resourceClass),
        resourceName: String(w.resourceName), desktopFileName: String(w.desktopFileName),
        pid: w.pid, internalId: String(w.internalId), minimized: w.minimized,
        client: [c.x, c.y, c.width, c.height], frame: [f.x, f.y, f.width, f.height],
        output: w.output ? String(w.output.name) : null,
        scale: w.output ? w.output.devicePixelRatio : 1,
        outputGeometry: o ? [o.x, o.y, o.width, o.height] : null, fullScreen: w.fullScreen}});
}}
callDBus("{service}", "{PATH}", "{IFACE}", "Report", JSON.stringify(out));
"#
    )
}

impl KwinScriptProvider {
    pub fn new() -> Result<Self, GeometryError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let conn = run(async {
            let conn = zbus::Connection::session()
                .await
                .map_err(|e| GeometryError::Unavailable(format!("session bus: {e}")))?;
            conn.object_server()
                .at(PATH, Receiver(tx))
                .await
                .map_err(|e| GeometryError::Failed(format!("serving {PATH}: {e}")))?;
            Ok::<_, GeometryError>(conn)
        })
        .map_err(GeometryError::Unavailable)??;
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let script_path = dir.join(format!("iwr-kwin-geometry-{}.js", std::process::id()));
        let unique = conn
            .unique_name()
            .map(|n| n.to_string())
            .ok_or_else(|| GeometryError::Failed("no unique bus name".into()))?;
        std::fs::write(&script_path, script(&unique))
            .map_err(|e| GeometryError::Failed(format!("writing the KWin script: {e}")))?;
        Ok(Self {
            conn,
            rx: Some(rx),
            script_path,
        })
    }

    /// Every normal window, as the script reports it.
    pub fn windows(&mut self) -> Result<Vec<Value>, GeometryError> {
        let plugin = format!(
            "iwr-geometry-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let path = self.script_path.to_string_lossy().into_owned();
        let conn = self.conn.clone();
        let mut rx = self
            .rx
            .take()
            .ok_or_else(|| GeometryError::Failed("a KWin query is already running".into()))?;
        let (result, rx) = run(async move {
            while rx.try_recv().is_ok() {}
            let r = query(&conn, &path, &plugin, &mut rx).await;
            (r, rx)
        })
        .map_err(GeometryError::Unavailable)?;
        self.rx = Some(rx);
        result
    }
}

/// Every D-Bus call to KWin gives up after this long (a stuck KWin only ever
/// holds up the geometry thread, and only this long).
const CALL_TIMEOUT: Duration = Duration::from_secs(2);

/// `fut` within [`CALL_TIMEOUT`].
async fn within<T, E: std::fmt::Display>(
    what: &str,
    fut: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, String> {
    match tokio::time::timeout(CALL_TIMEOUT, fut).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(format!("KWin {what}: {e}")),
        Err(_) => Err(format!("KWin {what}: no answer within {CALL_TIMEOUT:?}")),
    }
}

async fn query(
    conn: &zbus::Connection,
    path: &str,
    plugin: &str,
    rx: &mut mpsc::UnboundedReceiver<String>,
) -> Result<Vec<Value>, GeometryError> {
    let scripting = within(
        "scripting",
        zbus::Proxy::new(conn, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting"),
    )
    .await
    .map_err(GeometryError::Unavailable)?;
    let id: i32 = within("loadScript", scripting.call("loadScript", &(path, plugin)))
        .await
        .map_err(GeometryError::Unavailable)?;
    let result = async {
        let s = within(
            "script object",
            zbus::Proxy::new(
                conn,
                "org.kde.KWin",
                format!("/Scripting/Script{id}"),
                "org.kde.kwin.Script",
            ),
        )
        .await
        .map_err(GeometryError::Failed)?;
        within("script run", s.call::<_, _, ()>("run", &()))
            .await
            .map_err(GeometryError::Failed)?;
        tokio::time::timeout(CALL_TIMEOUT, rx.recv())
            .await
            .ok()
            .flatten()
            .ok_or_else(|| GeometryError::Failed("no report from the KWin script".into()))
    }
    .await;
    // Unload even when the run failed, so scripts never pile up in KWin.
    let _: Result<bool, _> =
        within("unloadScript", scripting.call("unloadScript", &(plugin,))).await;
    let json = result?;
    serde_json::from_str::<Value>(&json)
        .map_err(|e| GeometryError::Failed(format!("KWin script JSON: {e}")))
        .map(|v| v.as_array().cloned().unwrap_or_default())
}

impl Drop for KwinScriptProvider {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.script_path);
    }
}

impl GeometryProvider for KwinScriptProvider {
    fn id(&self) -> &'static str {
        "kwin-script"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let windows = self.windows()?;
        let Some((w, shows_frame)) = find(&windows, window) else {
            return Ok(None);
        };
        let (Some(client), Some(frame)) = (
            w.get("client").and_then(rect_from),
            w.get("frame").and_then(rect_from),
        ) else {
            return Ok(None);
        };
        let content = if shows_frame { frame } else { client };
        let output_rect = w.get("outputGeometry").and_then(rect_from);
        let (ox, oy) = output_rect.map_or((0.0, 0.0), |r: Rect| (r.x, r.y));
        Ok(Some(WindowGeometry {
            rect: content.translate(-ox, -oy),
            decorated: Some(frame.translate(-ox, -oy)),
            output: w.get("output").and_then(Value::as_str).map(str::to_string),
            output_rect,
            fullscreen: w.get("fullScreen").and_then(Value::as_bool) == Some(true),
            source: "kwin-script",
        }))
    }
}

/// Does a frame of `size` buffer pixels show this window's frame (title bar
/// included: `Some(true)`), its client area (`Some(false)`), or neither?
fn fits(w: &Value, size: (u32, u32)) -> Option<bool> {
    let scale = w.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
    let near = |r: Rect| {
        ((r.width * scale).round() - size.0 as f32).abs() <= 1.0
            && ((r.height * scale).round() - size.1 as f32).abs() <= 1.0
    };
    if w.get("frame").and_then(rect_from).is_some_and(near) {
        Some(true)
    } else if w.get("client").and_then(rect_from).is_some_and(near) {
        Some(false)
    } else {
        None
    }
}

/// The window `q` asks for among those the script reported, and whether the
/// capture shows its frame (else its client area).
///
/// - A named query (title, app id, pid) takes the first window it names,
///   preferring one the frame's size fits.
/// - A [picked](WindowQuery::picked) one (the portal's dialog names no
///   window) takes the one window the frame's size fits, among those of its
///   app id hint when any has it. Several fit: none, not even the active
///   one (after the dialog closes, any window may be active): an overlay
///   drawn over the wrong window is worse than none.
fn find<'a>(windows: &'a [Value], q: &WindowQuery) -> Option<(&'a Value, bool)> {
    fn s<'v>(w: &'v Value, k: &str) -> &'v str {
        w.get(k).and_then(Value::as_str).unwrap_or("")
    }
    let fit = |w: &Value| q.frame_size.and_then(|size| fits(w, size));
    if !q.picked {
        let named: Vec<&Value> = windows
            .iter()
            .filter(|w| {
                let pid = w.get("pid").and_then(Value::as_i64).map(|p| p as u32);
                ["resourceClass", "desktopFileName", "resourceName"]
                    .iter()
                    .any(|k| q.matches(s(w, "caption"), s(w, k), pid))
            })
            .collect();
        let w = named.iter().find(|w| fit(w).is_some()).or(named.first())?;
        return Some((w, fit(w) == Some(true)));
    }
    let shown = windows
        .iter()
        .filter(|w| w.get("minimized").and_then(Value::as_bool) != Some(true));
    let of_app = |w: &&Value| {
        q.app_id
            .as_deref()
            .is_some_and(|a| s(w, "desktopFileName") == a)
    };
    let mut candidates: Vec<(&Value, bool)> = match q.frame_size {
        Some(_) => shown.filter_map(|w| fit(w).map(|f| (w, f))).collect(),
        // No frame yet: the app's one window, if the hint names one.
        None => shown.filter(of_app).map(|w| (w, true)).collect(),
    };
    if candidates.iter().any(|(w, _)| of_app(w)) {
        candidates.retain(|(w, _)| of_app(w));
    }
    match candidates.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::picked_window_query;
    use serde_json::json;

    /// Two windows as KWin's script reports them at 100 %: the game under a
    /// 30 px title bar, and a terminal.
    fn desktop() -> Vec<Value> {
        let w = |app: &str, title: &str, frame: [f64; 4], client: [f64; 4]| {
            json!({"caption": title, "resourceClass": app, "resourceName": app,
                "desktopFileName": app, "pid": 7, "minimized": false,
                "client": client, "frame": frame, "output": "Virtual-1",
                "outputGeometry": [0, 0, 1280, 800], "scale": 1.0, "fullScreen": false})
        };
        vec![
            w(
                "org.kde.konsole",
                "Konsole",
                [10.0, 10.0, 700.0, 500.0],
                [10.0, 40.0, 700.0, 470.0],
            ),
            w(
                "iwr-novel",
                "Novel",
                [80.0, 50.0, 960.0, 570.0],
                [80.0, 80.0, 960.0, 540.0],
            ),
        ]
    }

    /// The setup's KDE run: the portal said only `kwin-screencast-iwr-novel`
    /// and the frame's size, and the frame shows the title bar. The old
    /// provider was never asked (no query), and named nothing on such a query.
    #[test]
    fn a_window_picked_in_the_portal_is_found_by_its_node_name_and_frame_size() {
        let ws = desktop();
        let q = picked_window_query(Some("kwin-screencast-iwr-novel"), Some((960, 570)));
        let (w, shows_frame) = find(&ws, &q).unwrap();
        assert_eq!(w["caption"], "Novel");
        assert!(shows_frame, "KWin's window capture includes the title bar");
        // Without the name, the size alone is enough when one window fits.
        let q = picked_window_query(None, Some((960, 570)));
        assert_eq!(find(&ws, &q).unwrap().0["caption"], "Novel");
        // No frame yet: the app's one window.
        let q = picked_window_query(Some("kwin-screencast-iwr-novel"), None);
        assert_eq!(find(&ws, &q).unwrap().0["caption"], "Novel");
    }

    #[test]
    fn a_picked_window_at_200_percent_fits_its_frame_times_the_scale() {
        let mut ws = desktop();
        for w in &mut ws {
            w["scale"] = json!(2.0);
        }
        let q = picked_window_query(None, Some((1920, 1140)));
        let (w, shows_frame) = find(&ws, &q).unwrap();
        assert_eq!(w["caption"], "Novel");
        assert!(shows_frame);
    }

    #[test]
    fn a_picked_window_is_never_guessed() {
        let mut ws = desktop();
        // Nothing of that size.
        assert!(find(&ws, &picked_window_query(None, Some((640, 480)))).is_none());
        // Two windows of the size: none.
        ws[0]["frame"] = json!([0, 0, 960, 570]);
        let q = picked_window_query(None, Some((960, 570)));
        assert!(find(&ws, &q).is_none());
        // The node's name settles it.
        let named = picked_window_query(Some("kwin-screencast-iwr-novel"), Some((960, 570)));
        assert_eq!(find(&ws, &named).unwrap().0["caption"], "Novel");
        // Two of the game's own windows of one size: none.
        let mut twins = ws.clone();
        twins[0]["desktopFileName"] = json!("iwr-novel");
        assert!(find(&twins, &named).is_none());
        // A minimized window shows nothing to capture.
        ws[0]["minimized"] = json!(true);
        assert_eq!(find(&ws, &q).unwrap().0["caption"], "Novel");
        // An app id with no window: no window has no name either.
        let q = picked_window_query(Some("kwin-screencast-"), None);
        assert!(find(&ws, &q).is_none());
    }

    #[test]
    fn a_named_window_keeps_its_client_area_unless_the_frame_shows_more() {
        let ws = desktop();
        let named = WindowQuery::by_title("Novel");
        assert!(
            !find(&ws, &named).unwrap().1,
            "no frame size: the client area"
        );
        let sized = |w, h| WindowQuery {
            frame_size: Some((w, h)),
            ..WindowQuery::by_title("Novel")
        };
        assert!(!find(&ws, &sized(960, 540)).unwrap().1);
        assert!(find(&ws, &sized(960, 570)).unwrap().1);
    }
}
