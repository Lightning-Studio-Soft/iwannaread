//! Hyprland: `hyprctl clients -j`, spoken directly on Hyprland's request
//! socket (`$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`,
//! request `j/clients`). `at`/`size` are the window's goal rectangle and the
//! content origin, since Hyprland draws borders outside it (S5).

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use iwr_core::Rect;
use serde_json::Value;

use super::{IPC_TIMEOUT, json_err};
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};

pub(crate) fn socket_path() -> Option<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let rt = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .map(|d| d.join("hypr").join(&sig).join(".socket.sock"));
    let tmp = PathBuf::from("/tmp/hypr").join(&sig).join(".socket.sock");
    rt.filter(|p| p.exists()).or(Some(tmp))
}

pub struct HyprlandProvider {
    socket: PathBuf,
}

impl HyprlandProvider {
    pub fn new() -> Result<Self, GeometryError> {
        let socket = socket_path().ok_or_else(|| {
            GeometryError::Unavailable("HYPRLAND_INSTANCE_SIGNATURE is not set".into())
        })?;
        Ok(Self { socket })
    }

    fn request(&self, cmd: &str) -> Result<Value, GeometryError> {
        let mut s = UnixStream::connect(&self.socket)
            .map_err(|e| GeometryError::Unavailable(format!("Hyprland socket: {e}")))?;
        s.set_read_timeout(Some(IPC_TIMEOUT))
            .map_err(|e| json_err("Hyprland socket", e))?;
        s.write_all(cmd.as_bytes())
            .map_err(|e| json_err("Hyprland write", e))?;
        let mut body = vec![];
        s.read_to_end(&mut body)
            .map_err(|e| json_err("Hyprland read", e))?;
        serde_json::from_slice(&body).map_err(|e| json_err("Hyprland JSON", e))
    }
}

/// A `j/monitors` entry's global logical rectangle. `x`/`y` are logical
/// already; `width`/`height` are the mode in pixels, unrotated: a monitor
/// turned 90° or 270° (`transform` 1, 3, 5, 7: `wl_output_transform`) is
/// as wide as its mode is tall. Then divided by `scale`.
fn monitor_rect(m: &Value) -> Option<Rect> {
    let f = |k: &str| m.get(k).and_then(Value::as_f64);
    let scale = f("scale").unwrap_or(1.0).max(0.01);
    let (mut w, mut h) = (f("width")?, f("height")?);
    if m.get("transform").and_then(Value::as_i64).unwrap_or(0) % 2 == 1 {
        std::mem::swap(&mut w, &mut h);
    }
    Some(Rect::new(
        f("x")? as f32,
        f("y")? as f32,
        (w / scale) as f32,
        (h / scale) as f32,
    ))
}

fn pair(v: &Value, k: &str) -> Option<(f32, f32)> {
    let a = v.get(k)?.as_array()?;
    Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))
}

impl GeometryProvider for HyprlandProvider {
    fn id(&self) -> &'static str {
        "hyprctl"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        let clients = self.request("j/clients")?;
        if find_client(&clients, window).is_none() {
            return Ok(None);
        }
        let monitors = self.request("j/monitors")?;
        Ok(geometry_from(&clients, &monitors, window))
    }
}

fn find_client<'a>(clients: &'a Value, window: &WindowQuery) -> Option<&'a Value> {
    clients.as_array()?.iter().find(|c| {
        let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
        let pid = c.get("pid").and_then(Value::as_i64).map(|p| p as u32);
        c.get("mapped").and_then(Value::as_bool) != Some(false)
            && (window.matches(s("title"), s("class"), pid)
                || window.matches(s("title"), s("initialClass"), pid))
    })
}

/// The window's geometry from `j/clients` and `j/monitors` replies.
fn geometry_from(
    clients: &Value,
    monitors: &Value,
    window: &WindowQuery,
) -> Option<WindowGeometry> {
    let c = find_client(clients, window)?;
    let ((x, y), (w, h)) = (pair(c, "at")?, pair(c, "size")?);
    let mon_id = c.get("monitor").and_then(Value::as_i64);
    let mon = monitors.as_array().and_then(|a| {
        a.iter()
            .find(|m| m.get("id").and_then(Value::as_i64) == mon_id)
    });
    let output_rect = mon.and_then(monitor_rect);
    let (ox, oy) = output_rect.map_or((0.0, 0.0), |r| (r.x, r.y));
    let content = Rect::new(x - ox, y - oy, w, h);
    // `fullscreen` is a mode number since 0.41 (0 = none), a bool before.
    let fullscreen = c
        .get("fullscreen")
        .is_some_and(|f| f.as_i64().map_or(f.as_bool() == Some(true), |n| n > 0));
    Some(WindowGeometry {
        rect: content,
        decorated: Some(content),
        output: mon
            .and_then(|m| m.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string),
        output_rect,
        fullscreen,
        source: "hyprctl",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hyprctl -j monitors` and `-j clients` recorded on nested Hyprland
    /// 0.56.2 (docs/verification/phase2/geometry/hyprland/): WAYLAND-1,
    /// mode 1280x800, unrotated and with transform 1 (90 degrees), and the
    /// game fullscreen on the rotated one.
    const MONITORS_T0: &str = include_str!("testdata/hyprland-monitors-transform-0.json");
    const MONITORS_T1: &str = include_str!("testdata/hyprland-monitors-transform-1.json");
    const CLIENTS_FS_T1: &str =
        include_str!("testdata/hyprland-clients-fullscreen-transform-1.json");

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn a_monitor_turned_90_degrees_is_as_wide_as_its_mode_is_tall() {
        let t0 = json(MONITORS_T0);
        let t1 = json(MONITORS_T1);
        // Hyprland reports the mode unrotated either way.
        assert_eq!(
            (t1[0]["width"].as_i64(), t1[0]["height"].as_i64()),
            (Some(1280), Some(800))
        );
        assert_eq!(t1[0]["transform"].as_i64(), Some(1));
        assert_eq!(
            monitor_rect(&t0[0]),
            Some(Rect::new(0.0, 0.0, 1280.0, 800.0))
        );
        assert_eq!(
            monitor_rect(&t1[0]),
            Some(Rect::new(0.0, 0.0, 800.0, 1280.0))
        );
    }

    #[test]
    fn a_fullscreen_window_on_a_rotated_monitor_fills_its_logical_rectangle() {
        let g = geometry_from(
            &json(CLIENTS_FS_T1),
            &json(MONITORS_T1),
            &WindowQuery::by_title("iwr hypr game"),
        )
        .unwrap();
        // The window Hyprland made fullscreen is exactly the output.
        assert!(g.fullscreen);
        assert_eq!(g.rect, Rect::new(0.0, 0.0, 800.0, 1280.0));
        assert_eq!(g.output_rect, Some(g.rect));
        assert_eq!(g.output.as_deref(), Some("WAYLAND-1"));
    }

    #[test]
    fn every_odd_transform_swaps_and_scale_divides() {
        // The recorded shape with a 4K mode at 200 %: 1920x1080 logical,
        // 1080x1920 turned (transforms 1, 3, 5, 7; 4-7 are flipped).
        let mut m = json(MONITORS_T1)[0].clone();
        m["width"] = 3840.into();
        m["height"] = 2160.into();
        m["scale"] = 2.0.into();
        for (t, wh) in [
            (0, (1920.0, 1080.0)),
            (2, (1920.0, 1080.0)),
            (4, (1920.0, 1080.0)),
            (6, (1920.0, 1080.0)),
        ]
        .into_iter()
        .chain([1, 3, 5, 7].map(|t| (t, (1080.0, 1920.0))))
        {
            m["transform"] = t.into();
            assert_eq!(
                monitor_rect(&m),
                Some(Rect::new(0.0, 0.0, wh.0, wh.1)),
                "transform {t}"
            );
        }
    }
}
