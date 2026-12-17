//! COSMIC: `zcosmic_toplevel_info_v1` (v2+) geometry, per output, through
//! `ext_foreign_toplevel_list_v1` handles. cosmic-comp 1.9 reports the window
//! **including its server-side header** (36 px here), output-local, so the
//! content rectangle needs the content size: the window capture's size, in
//! buffer pixels, divided by the output's scale (mode over logical size) to
//! match COSMIC's logical geometry. When
//! the query carries no `frame_size`, the provider opens an
//! ext-image-copy-capture session for the window just to read its buffer
//! size (no frame is copied).
//!
//! cosmic-comp sends geometry from its refresh loop, about 100 ms after
//! `get_cosmic_toplevel`, and only at the end of a move or resize (S5).
//!
//! A window on several outputs gets one geometry event per output, each
//! relative to that output; the provider keeps them all (dropping one on
//! `output_leave`) and answers with the output holding most of the window
//! ([`pick_output`]): the client renders at that output's scale, and that is
//! the scale the content size is divided by.
//!
//! Outputs plugged in after the provider was made are bound as they appear
//! (COSMIC can only name an output in a geometry event once it is bound),
//! and removed ones are dropped ([`OutputSet`]).

use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant};

use iwr_core::Rect;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_callback, wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as eh, ext_foreign_toplevel_list_v1 as el,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1 as tsm, ext_image_capture_source_v1 as src,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_manager_v1 as cm, ext_image_copy_capture_session_v1 as cs,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1 as xom, zxdg_output_v1 as xo,
};

use super::outputs::OutputSet;
use crate::geometry::{GeometryError, GeometryProvider, WindowGeometry, WindowQuery};
use crate::linux::cosmic_proto::toplevel_info::{
    zcosmic_toplevel_handle_v1 as ch, zcosmic_toplevel_info_v1 as ci,
};
use crate::linux::wl::dispatch_while;

const STATE_FULLSCREEN: u32 = 3;
/// How long one query waits for COSMIC to answer a sync.
const SYNC_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a query waits for a just-attached toplevel's first geometry
/// (sent from cosmic-comp's refresh loop, about 100 ms later).
const FIRST_GEOMETRY_WAIT: Duration = Duration::from_millis(600);

/// A geometry event: `(x, y, width, height)` relative to `output`, logical,
/// with the server-side header.
type OutputGeometry = (wl_output::WlOutput, (i32, i32, i32, i32));

struct Top {
    ext: eh::ExtForeignToplevelHandleV1,
    identifier: String,
    title: String,
    app_id: String,
    cosmic: Option<ch::ZcosmicToplevelHandleV1>,
    /// The latest geometry on each output the window is on.
    geometry: Vec<OutputGeometry>,
    fullscreen: bool,
    closed: bool,
}

#[derive(Default)]
struct State {
    tops: Vec<Top>,
    outputs: OutputSet,
    measure: Option<(u32, u32)>,
    measure_done: bool,
    synced: bool,
}

pub struct CosmicToplevelProvider {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    info: ci::ZcosmicToplevelInfoV1,
    capture: Option<(
        cm::ExtImageCopyCaptureManagerV1,
        tsm::ExtForeignToplevelImageCaptureSourceManagerV1,
    )>,
    _list: el::ExtForeignToplevelListV1,
}

fn failed(e: impl std::fmt::Display) -> GeometryError {
    GeometryError::Failed(format!("wayland: {e}"))
}

impl CosmicToplevelProvider {
    pub fn new() -> Result<Self, GeometryError> {
        let conn = Connection::connect_to_env()
            .map_err(|e| GeometryError::Unavailable(format!("no Wayland display: {e}")))?;
        let (globals, queue) = registry_queue_init::<State>(&conn).map_err(failed)?;
        let qh = queue.handle();
        let list: el::ExtForeignToplevelListV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| GeometryError::Unavailable("no ext_foreign_toplevel_list_v1".into()))?;
        let info: ci::ZcosmicToplevelInfoV1 = globals.bind(&qh, 2..=3, ()).map_err(|_| {
            GeometryError::Unavailable("no zcosmic_toplevel_info_v1 v2+ (not COSMIC?)".into())
        })?;
        let capture = match (globals.bind(&qh, 1..=1, ()), globals.bind(&qh, 1..=1, ())) {
            (Ok(a), Ok(b)) => Some((a, b)),
            _ => None,
        };
        let state = State {
            outputs: OutputSet::bind_all(&globals, &qh),
            ..State::default()
        };
        let mut p = Self {
            conn,
            queue,
            qh,
            state,
            info,
            capture,
            _list: list,
        };
        for _ in 0..2 {
            p.sync()?;
        }
        p.attach();
        Ok(p)
    }

    /// A roundtrip that gives up after [`SYNC_TIMEOUT`]: every event COSMIC
    /// sent before it is applied.
    fn sync(&mut self) -> Result<(), GeometryError> {
        self.state.synced = false;
        self.conn.display().sync(&self.qh, ());
        let done = dispatch_while(
            &self.conn,
            &mut self.queue,
            &mut self.state,
            SYNC_TIMEOUT,
            |s| s.synced,
        )
        .map_err(GeometryError::Failed)?;
        if done {
            Ok(())
        } else {
            Err(GeometryError::Failed(format!(
                "COSMIC did not answer within {SYNC_TIMEOUT:?}"
            )))
        }
    }

    /// Ask for COSMIC info on toplevels that have none yet.
    fn attach(&mut self) {
        for i in 0..self.state.tops.len() {
            let t = &mut self.state.tops[i];
            if t.cosmic.is_none() && !t.closed {
                t.cosmic = Some(self.info.get_cosmic_toplevel(&t.ext, &self.qh, i));
            }
        }
    }

    fn find(&self, q: &WindowQuery) -> Option<usize> {
        let live = |t: &Top| !t.closed && !t.identifier.is_empty();
        if let Some(h) = &q.handle
            && let Some(i) = self
                .state
                .tops
                .iter()
                .position(|t| live(t) && t.identifier == *h)
        {
            return Some(i);
        }
        self.state
            .tops
            .iter()
            .position(|t| live(t) && q.matches(&t.title, &t.app_id, None))
    }

    /// The window's buffer size from an ext-image-copy-capture session.
    fn measure(&mut self, i: usize) -> Result<Option<(u32, u32)>, GeometryError> {
        let Some((mgr, sources)) = &self.capture else {
            return Ok(None);
        };
        self.state.measure = None;
        self.state.measure_done = false;
        let source = sources.create_source(&self.state.tops[i].ext, &self.qh, ());
        let session = mgr.create_session(&source, cm::Options::empty(), &self.qh, ());
        let r = dispatch_while(
            &self.conn,
            &mut self.queue,
            &mut self.state,
            Duration::from_secs(2),
            |s| s.measure_done,
        );
        session.destroy();
        source.destroy();
        let _ = self.conn.flush();
        r.map_err(GeometryError::Failed)?;
        Ok(self.state.measure)
    }
}

impl GeometryProvider for CosmicToplevelProvider {
    fn id(&self) -> &'static str {
        "cosmic-toplevel-info"
    }

    fn window_geometry(
        &mut self,
        window: &WindowQuery,
    ) -> Result<Option<WindowGeometry>, GeometryError> {
        self.sync()?;
        self.attach();
        let Some(i) = self.find(window) else {
            return Ok(None);
        };
        // The first geometry event comes from the compositor's refresh loop.
        let deadline = Instant::now() + FIRST_GEOMETRY_WAIT;
        while self.state.tops[i].geometry.is_empty() && Instant::now() < deadline {
            dispatch_while(
                &self.conn,
                &mut self.queue,
                &mut self.state,
                Duration::from_millis(50),
                |s| !s.tops[i].geometry.is_empty(),
            )
            .map_err(GeometryError::Failed)?;
        }
        // Each live output's entry, with that output's logical size.
        let live: Vec<_> = self.state.tops[i]
            .geometry
            .iter()
            .filter_map(|(o, r)| self.state.outputs.find(o).map(|out| (out, *r)))
            .collect();
        let sizes: Vec<_> = live.iter().map(|(o, r)| (*r, o.logical_size())).collect();
        let Some((out, (x, y, w, h))) = pick_output(&sizes).and_then(|k| live.get(k).copied())
        else {
            return Ok(None);
        };
        let scale = output_scale(out.mode, out.size, out.scale);
        let (name, output_rect) = (out.name.clone(), out.info().map(|o| o.logical));
        let fullscreen = self.state.tops[i].fullscreen;
        let content_size = match window.frame_size {
            Some(s) => Some(s),
            None => self.measure(i)?,
        };
        let content = content_rect((x, y, w, h), content_size, scale);
        Ok(Some(WindowGeometry {
            rect: content,
            decorated: Some(Rect::new(x as f32, y as f32, w as f32, h as f32)),
            output: Some(name),
            output_rect,
            fullscreen,
            source: "cosmic-toplevel-info",
        }))
    }

    fn event_fds(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.conn.as_fd()]
    }
}

/// A window rectangle relative to an output, and that output's logical size.
type OnOutput = ((i32, i32, i32, i32), Option<(i32, i32)>);

/// Of the outputs COSMIC reports a window on (`(x, y, w, h)` relative to
/// each, and that output's logical size), the one holding the largest part
/// of it; the first reported wins a tie, and an output of unknown size holds
/// nothing. The client renders at that output's scale.
fn pick_output(entries: &[OnOutput]) -> Option<usize> {
    let overlap = |&((x, y, w, h), size): &OnOutput| {
        let (ow, oh) = size.unwrap_or((0, 0));
        let span = |a: i32, len: i32, max: i32| (a + len).min(max) - a.max(0);
        i64::from(span(x, w, ow).max(0)) * i64::from(span(y, h, oh).max(0))
    };
    let mut best: Option<(usize, i64)> = None;
    for (k, e) in entries.iter().enumerate() {
        let a = overlap(e);
        if best.is_none_or(|(_, b)| a > b) {
            best = Some((k, a));
        }
    }
    best.map(|(k, _)| k)
}

// ---- events ----

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        s: &mut Self,
        registry: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        s.outputs.registry_event(registry, e, qh);
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        s: &mut Self,
        _: &wl_callback::WlCallback,
        e: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = e {
            s.synced = true;
        }
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(
    ci::ZcosmicToplevelInfoV1,
    xom::ZxdgOutputManagerV1,
    cm::ExtImageCopyCaptureManagerV1,
    tsm::ExtForeignToplevelImageCaptureSourceManagerV1,
    src::ExtImageCaptureSourceV1
);

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        e: wl_output::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.outputs.output_event(*i, e);
    }
}

impl Dispatch<xo::ZxdgOutputV1, usize> for State {
    fn event(
        s: &mut Self,
        _: &xo::ZxdgOutputV1,
        e: xo::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        s.outputs.xdg_event(*i, e);
    }
}

impl Dispatch<el::ExtForeignToplevelListV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &el::ExtForeignToplevelListV1,
        e: el::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let el::Event::Toplevel { toplevel } = e {
            s.tops.push(Top {
                ext: toplevel,
                identifier: String::new(),
                title: String::new(),
                app_id: String::new(),
                cosmic: None,
                geometry: vec![],
                fullscreen: false,
                closed: false,
            });
        }
    }
    event_created_child!(State, el::ExtForeignToplevelListV1, [
        el::EVT_TOPLEVEL_OPCODE => (eh::ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<eh::ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        s: &mut Self,
        h: &eh::ExtForeignToplevelHandleV1,
        e: eh::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(t) = s.tops.iter_mut().find(|t| t.ext == *h) else {
            return;
        };
        match e {
            eh::Event::Identifier { identifier } => t.identifier = identifier,
            eh::Event::Title { title } => t.title = title,
            eh::Event::AppId { app_id } => t.app_id = app_id,
            eh::Event::Closed => t.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<ch::ZcosmicToplevelHandleV1, usize> for State {
    fn event(
        s: &mut Self,
        _: &ch::ZcosmicToplevelHandleV1,
        e: ch::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(t) = s.tops.get_mut(*i) else { return };
        match e {
            ch::Event::Geometry {
                output,
                x,
                y,
                width,
                height,
            } => {
                let r = (x, y, width, height);
                match t.geometry.iter_mut().find(|(o, _)| *o == output) {
                    Some(entry) => entry.1 = r,
                    None => t.geometry.push((output, r)),
                }
            }
            ch::Event::OutputLeave { output } => t.geometry.retain(|(o, _)| *o != output),
            ch::Event::State { state } => {
                t.fullscreen = state
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|c| u32::from_ne_bytes(*c) == STATE_FULLSCREEN);
            }
            _ => {}
        }
    }
}

impl Dispatch<cs::ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &cs::ExtImageCopyCaptureSessionV1,
        e: cs::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            cs::Event::BufferSize { width, height } => s.measure = Some((width, height)),
            cs::Event::Done | cs::Event::Stopped => s.measure_done = true,
            _ => {}
        }
    }
}

/// Buffer pixels per logical unit on an output: its mode over its logical
/// size (so fractional scales count; the longer sides are compared, so a
/// rotated output works), else the integer `wl_output.scale`.
fn output_scale(mode: Option<(i32, i32)>, logical: Option<(i32, i32)>, int_scale: i32) -> f32 {
    let long = |(a, b): (i32, i32)| a.max(b);
    match (mode, logical) {
        (Some(m), Some(l)) if long(m) > 0 && long(l) > 0 => long(m) as f32 / long(l) as f32,
        _ => int_scale.max(1) as f32,
    }
}

/// The content rectangle (output-local, logical) of a window COSMIC reports
/// at `(x, y, w, h)` with its header (logical), from the content's size in
/// buffer pixels (`content_px`, at `scale` pixels per logical unit). The
/// header is on top; any width difference (not seen) is split evenly.
fn content_rect(
    (x, y, w, h): (i32, i32, i32, i32),
    content_px: Option<(u32, u32)>,
    scale: f32,
) -> Rect {
    let (w, h) = (w as f32, h as f32);
    let (cw, ch) = content_px.map_or((w, h), |(cw, ch)| (cw as f32 / scale, ch as f32 / scale));
    Rect::new(
        x as f32 + ((w - cw).max(0.0) / 2.0).floor(),
        y as f32 + (h - ch).max(0.0),
        cw,
        ch,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windowed_game_on_a_scaled_output_is_sized_in_logical_units() {
        // 4K at 200%: COSMIC says 800x636 logical with a 36 px header; the
        // capture's content is 1600x1200 buffer pixels.
        let s = output_scale(Some((3840, 2160)), Some((1920, 1080)), 2);
        assert_eq!(s, 2.0);
        assert_eq!(
            content_rect((100, 50, 800, 636), Some((1600, 1200)), s),
            Rect::new(100.0, 86.0, 800.0, 600.0)
        );
    }

    #[test]
    fn a_window_across_two_outputs_is_on_the_one_holding_most_of_it() {
        // COSMIC sends one geometry event per output, relative to each. An
        // 800x636 window at x=1500 on a 1707-wide DP-1 pokes 1707-1500 = 207
        // px into DP-1; relative to HDMI-A-1 (1920x1080, right of DP-1) it
        // is at x=-207, so 593 px are on HDMI-A-1.
        let dp = ((1500, 100, 800, 636), Some((1707, 960)));
        let hdmi = ((-207, 100, 800, 636), Some((1920, 1080)));
        assert_eq!(pick_output(&[dp, hdmi]), Some(1));
        assert_eq!(pick_output(&[hdmi, dp]), Some(0));
        // Mostly on DP-1, whichever order the events came in.
        let dp = ((1000, 100, 800, 636), Some((1707, 960)));
        let hdmi = ((-707, 100, 800, 636), Some((1920, 1080)));
        assert_eq!(pick_output(&[hdmi, dp]), Some(1));
        // A tie keeps the first reported; an unknown size holds nothing.
        let a = ((0, 0, 100, 100), Some((1920, 1080)));
        assert_eq!(pick_output(&[a, a]), Some(0));
        assert_eq!(pick_output(&[((0, 0, 100, 100), None), a]), Some(1));
        assert_eq!(pick_output(&[]), None);
        // On one output only: that one, even when it hangs off the edge.
        assert_eq!(
            pick_output(&[((-50, -50, 10, 10), Some((1920, 1080)))]),
            Some(0)
        );
    }

    #[test]
    fn scale_one_is_unchanged() {
        let s = output_scale(Some((1920, 1080)), Some((1920, 1080)), 1);
        assert_eq!(
            content_rect((10, 20, 800, 636), Some((800, 600)), s),
            Rect::new(10.0, 56.0, 800.0, 600.0)
        );
        // No content size: the reported rectangle as it is.
        assert_eq!(
            content_rect((10, 20, 800, 636), None, s),
            Rect::new(10.0, 20.0, 800.0, 636.0)
        );
    }

    #[test]
    fn fractional_and_rotated_outputs_scale_by_mode_over_logical_size() {
        // 2560x1440 at 150%: logical 1707x960 (wl_output.scale says 2).
        let s = output_scale(Some((2560, 1440)), Some((1707, 960)), 2);
        assert!((s - 1.5).abs() < 0.001, "{s}");
        // Rotated: mode 3840x2160, logical 1080x1920.
        assert_eq!(output_scale(Some((3840, 2160)), Some((1080, 1920)), 2), 2.0);
        // No xdg_output: the integer scale.
        assert_eq!(output_scale(Some((3840, 2160)), None, 2), 2.0);
    }
}
