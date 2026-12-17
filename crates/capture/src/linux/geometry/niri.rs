//! niri: the `Windows` request on `$NIRI_SOCKET`. Only **floating** windows
//! have a screen position: tiled windows report `tile_pos_in_workspace_view:
//! null` and niri does not expose the view's scroll offset (S5). For tiled
//! windows this returns `None` and the chain falls through to image search.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use iwr_core::Rect;
use serde_json::Value;

use super::{IPC_TIMEOUT, json_err};
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

pub struct NiriProvider {
    socket: PathBuf,
}

impl NiriProvider {
    pub fn new() -> Result<Self, GeometryError> {
        let socket = std::env::var_os("NIRI_SOCKET")
            .map(PathBuf::from)
            .ok_or_else(|| GeometryError::Unavailable("NIRI_SOCKET is not set".into()))?;
        Ok(Self { socket })
    }

    /// One request; the reply is `{"Ok": {<name>: ...}}` or `{"Err": ...}`.
    fn request(&self, name: &str) -> Result<Value, GeometryError> {
        let mut s = UnixStream::connect(&self.socket)
            .map_err(|e| GeometryError::Unavailable(format!("niri socket: {e}")))?;
        s.set_read_timeout(Some(IPC_TIMEOUT))
            .map_err(|e| json_err("niri socket", e))?;
        s.write_all(format!("\"{name}\"\n").as_bytes())
            .map_err(|e| json_err("niri write", e))?;
        let mut line = String::new();
        BufReader::new(s)
            .read_line(&mut line)
            .map_err(|e| json_err("niri read", e))?;
        let v: Value = serde_json::from_str(&line).map_err(|e| json_err("niri JSON", e))?;
        if let Some(err) = v.get("Err") {
            return Err(GeometryError::Failed(format!("niri: {err}")));
        }
        v.get("Ok")
            .and_then(|o| o.get(name))
            .cloned()
            .ok_or_else(|| GeometryError::Failed(format!("niri: unexpected reply {line}")))
    }
}

fn xy(v: Option<&Value>) -> Option<(f32, f32)> {
    let a = v?.as_array()?;
    Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))
}

impl GeometryProvider for NiriProvider {
    fn id(&self) -> &'static str {
        "niri-ipc"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let windows = self.request("Windows")?;
        let Some(w) = windows.as_array().and_then(|a| {
            a.iter().find(|w| {
                let s = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or("");
                let pid = w.get("pid").and_then(Value::as_i64).map(|p| p as u32);
                window.matches(s("title"), s("app_id"), pid)
            })
        }) else {
            return Ok(None);
        };
        let layout = w.get("layout");
        let tile = xy(layout.and_then(|l| l.get("tile_pos_in_workspace_view")));
        let offset = xy(layout.and_then(|l| l.get("window_offset_in_tile"))).unwrap_or((0.0, 0.0));
        let size = xy(layout.and_then(|l| l.get("window_size")));
        let tile_size = xy(layout.and_then(|l| l.get("tile_size")));
        let (Some((tx, ty)), Some((ww, wh))) = (tile, size) else {
            // Tiled: no position in the IPC.
            return Ok(None);
        };
        // The workspace's output, and that output's logical rectangle.
        let ws_id = w.get("workspace_id").and_then(Value::as_u64);
        let output = self.request("Workspaces").ok().and_then(|ws| {
            ws.as_array()?
                .iter()
                .find(|x| x.get("id").and_then(Value::as_u64) == ws_id)?
                .get("output")?
                .as_str()
                .map(str::to_string)
        });
        let output_rect = output.as_ref().and_then(|name| {
            let outs = self.request("Outputs").ok()?;
            let l = outs.get(name)?.get("logical")?;
            let f = |k: &str| l.get(k).and_then(Value::as_f64);
            Some(Rect::new(
                f("x")? as f32,
                f("y")? as f32,
                f("width")? as f32,
                f("height")? as f32,
            ))
        });
        let rect = Rect::new((tx + offset.0).floor(), (ty + offset.1).floor(), ww, wh);
        Ok(Some(WindowGeometry {
            rect,
            decorated: tile_size.map(|(w, h)| Rect::new(tx.floor(), ty.floor(), w, h)),
            output,
            output_rect,
            fullscreen: false,
            source: "niri-ipc",
        }))
    }
}
