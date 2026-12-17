//! Outputs and their global logical rectangles (`wl_output` + `xdg_output`),
//! kept current for as long as the connection lives: the compositor sends
//! every change to an output that was bound, outputs plugged in later are
//! bound as their globals appear, and unplugged ones are dropped when their
//! globals go ([`OutputSet`], shared with COSMIC's provider).

use std::os::fd::{AsFd, BorrowedFd};

use iwr_core::Rect;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1 as xom, zxdg_output_v1 as xo,
};

use crate::geometry::{GeometryError, OutputInfo};
use crate::linux::wl::dispatch_until;

/// One output as heard so far. Its index in [`OutputSet::outs`] is the user
/// data of its `wl_output` and `xdg_output`, and never changes: a removed
/// output stays in the list with `output: None`.
pub(crate) struct Out {
    /// The `wl_registry` global name.
    global: u32,
    pub output: Option<wl_output::WlOutput>,
    xdg: Option<xo::ZxdgOutputV1>,
    pub name: String,
    /// Logical position and size (`xdg_output`).
    pub pos: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    /// Current mode, physical pixels, as the panel reports it (not rotated).
    pub mode: Option<(i32, i32)>,
    /// Integer `wl_output.scale`.
    pub scale: i32,
}

impl Out {
    /// The output's logical size, or its mode over its integer scale when
    /// `xdg_output` has not said.
    pub fn logical_size(&self) -> Option<(i32, i32)> {
        let scale = self.scale.max(1);
        self.size
            .or_else(|| self.mode.map(|(w, h)| (w / scale, h / scale)))
    }

    /// The output, unless it was removed or nothing is known about it yet.
    pub fn info(&self) -> Option<OutputInfo> {
        self.output.as_ref()?;
        let (w, h) = self.logical_size()?;
        let (x, y) = self.pos.unwrap_or((0, 0));
        Some(OutputInfo {
            name: self.name.clone(),
            logical: Rect::new(x as f32, y as f32, w as f32, h as f32),
            mode: self.mode.unwrap_or((0, 0)),
            scale: self.scale.max(1),
        })
    }
}

/// Every output of a connection, hotplug included. A state type embeds one
/// and forwards its `wl_registry`, `wl_output` and `xdg_output` events.
#[derive(Default)]
pub(crate) struct OutputSet {
    pub outs: Vec<Out>,
    xom: Option<xom::ZxdgOutputManagerV1>,
}

impl OutputSet {
    /// Bind every output the registry lists now (and `xdg_output` for each).
    pub fn bind_all<D>(globals: &GlobalList, qh: &QueueHandle<D>) -> Self
    where
        D: Dispatch<wl_output::WlOutput, usize>
            + Dispatch<xo::ZxdgOutputV1, usize>
            + Dispatch<xom::ZxdgOutputManagerV1, ()>
            + 'static,
    {
        let mut s = Self {
            outs: vec![],
            xom: globals.bind(qh, 1..=3, ()).ok(),
        };
        for g in globals.contents().clone_list() {
            if g.interface == wl_output::WlOutput::interface().name {
                s.add(globals.registry(), g.name, g.version, qh);
            }
        }
        s
    }

    fn add<D>(
        &mut self,
        registry: &wl_registry::WlRegistry,
        global: u32,
        version: u32,
        qh: &QueueHandle<D>,
    ) where
        D: Dispatch<wl_output::WlOutput, usize> + Dispatch<xo::ZxdgOutputV1, usize> + 'static,
    {
        let i = self.outs.len();
        let output: wl_output::WlOutput = registry.bind(global, version.min(4), qh, i);
        let xdg = self.xom.as_ref().map(|m| m.get_xdg_output(&output, qh, i));
        self.outs.push(Out {
            global,
            output: Some(output),
            xdg,
            name: String::new(),
            pos: None,
            size: None,
            mode: None,
            scale: 1,
        });
    }

    /// Drop the output whose global went away.
    pub fn remove(&mut self, global: u32) {
        if let Some(o) = self
            .outs
            .iter_mut()
            .find(|o| o.global == global && o.output.is_some())
        {
            if let Some(x) = o.xdg.take() {
                x.destroy();
            }
            if let Some(w) = o.output.take()
                && w.version() >= 3
            {
                w.release();
            }
        }
    }

    /// A `wl_registry` event: bind an output that appeared, drop one that went.
    pub fn registry_event<D>(
        &mut self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        qh: &QueueHandle<D>,
    ) where
        D: Dispatch<wl_output::WlOutput, usize> + Dispatch<xo::ZxdgOutputV1, usize> + 'static,
    {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == wl_output::WlOutput::interface().name => {
                self.add(registry, name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } => self.remove(name),
            _ => {}
        }
    }

    pub fn output_event(&mut self, i: usize, e: wl_output::Event) {
        let Some(o) = self.outs.get_mut(i) else {
            return;
        };
        match e {
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Scale { factor } => o.scale = factor,
            wl_output::Event::Mode {
                flags: wayland_client::WEnum::Value(f),
                width,
                height,
                ..
            } if f.contains(wl_output::Mode::Current) => o.mode = Some((width, height)),
            _ => {}
        }
    }

    pub fn xdg_event(&mut self, i: usize, e: xo::Event) {
        let Some(o) = self.outs.get_mut(i) else {
            return;
        };
        match e {
            xo::Event::LogicalPosition { x, y } => o.pos = Some((x, y)),
            xo::Event::LogicalSize { width, height } => o.size = Some((width, height)),
            xo::Event::Name { name } if o.name.is_empty() => o.name = name,
            _ => {}
        }
    }

    /// The live output bound as `output`.
    pub fn find(&self, output: &wl_output::WlOutput) -> Option<&Out> {
        self.outs.iter().find(|o| o.output.as_ref() == Some(output))
    }

    /// Every live output.
    pub fn snapshot(&self) -> Vec<OutputInfo> {
        self.outs.iter().filter_map(Out::info).collect()
    }
}

#[derive(Default)]
struct State {
    outputs: OutputSet,
}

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

impl Dispatch<xom::ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &xom::ZxdgOutputManagerV1,
        _: xom::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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

/// A connection that keeps the output list current, hotplug included
/// ([`OutputSet`]).
pub struct OutputTracker {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl OutputTracker {
    pub fn new() -> Result<Self, GeometryError> {
        let conn = Connection::connect_to_env()
            .map_err(|e| GeometryError::Unavailable(format!("no Wayland display: {e}")))?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)
            .map_err(|e| GeometryError::Failed(format!("wayland registry: {e}")))?;
        let qh = queue.handle();
        let mut state = State {
            outputs: OutputSet::bind_all(&globals, &qh),
        };
        for _ in 0..2 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| GeometryError::Failed(format!("wayland roundtrip: {e}")))?;
        }
        Ok(Self { conn, queue, state })
    }

    /// Apply pending changes and return the outputs. Waits for the
    /// compositor (two roundtrips: an output that just appeared is bound in
    /// the first and describes itself in the second).
    pub fn outputs(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
        for _ in 0..2 {
            self.queue
                .roundtrip(&mut self.state)
                .map_err(|e| GeometryError::Failed(format!("wayland roundtrip: {e}")))?;
        }
        Ok(self.state.outputs.snapshot())
    }

    /// The outputs with every change already received applied. Never waits:
    /// fit for a frame path. An output plugged in shows up a poll or two
    /// after its global (bound, then described).
    pub fn poll(&mut self) -> Result<Vec<OutputInfo>, GeometryError> {
        dispatch_until(
            &self.conn,
            &mut self.queue,
            &mut self.state,
            std::time::Instant::now(),
        )
        .map_err(GeometryError::Failed)?;
        Ok(self.state.outputs.snapshot())
    }

    /// Readable when the compositor has sent output changes.
    pub fn event_fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }
}

/// The outputs of `$WAYLAND_DISPLAY`, with their global logical rectangles.
pub fn list_outputs() -> Result<Vec<OutputInfo>, GeometryError> {
    OutputTracker::new()?.outputs()
}

/// Does `$WAYLAND_DISPLAY` offer this global?
pub fn has_global(name: &str) -> bool {
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _q)) = registry_queue_init::<State>(&conn) else {
        return false;
    };
    globals
        .contents()
        .clone_list()
        .iter()
        .any(|g| g.interface == name)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A tracker whose compositor never answers (keep the returned peer
    /// alive): a roundtrip on it would block forever.
    pub(crate) fn silent_tracker() -> (OutputTracker, std::os::unix::net::UnixStream) {
        let (ours, silent) = std::os::unix::net::UnixStream::pair().unwrap();
        let conn = Connection::from_socket(ours).unwrap();
        let queue = conn.new_event_queue();
        let t = OutputTracker {
            conn,
            queue,
            state: State::default(),
        };
        (t, silent)
    }

    #[test]
    fn poll_never_waits_for_the_compositor() {
        let (mut t, _silent) = silent_tracker();
        let t0 = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(t.poll(), Ok(vec![]));
        }
        assert!(t0.elapsed() < std::time::Duration::from_millis(500));
    }

    #[test]
    fn poll_fails_once_the_compositor_is_gone() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(theirs);
        let conn = Connection::from_socket(ours).unwrap();
        let queue = conn.new_event_queue();
        let mut t = OutputTracker {
            conn,
            queue,
            state: State::default(),
        };
        assert!(t.poll().is_err());
    }

    #[test]
    fn removed_and_undescribed_outputs_are_not_listed() {
        let mut s = OutputSet::default();
        let out = |global, name: &str, size| Out {
            global,
            output: None,
            xdg: None,
            name: name.into(),
            pos: Some((0, 0)),
            size,
            mode: Some((1920, 1080)),
            scale: 1,
        };
        // No wl_output proxy: as after remove().
        s.outs.push(out(7, "GONE-1", Some((1920, 1080))));
        assert_eq!(s.snapshot(), vec![]);
        // A described output's size falls back to its mode over its scale.
        let o = Out {
            scale: 2,
            ..out(8, "HDMI-A-1", None)
        };
        assert_eq!(o.logical_size(), Some((960, 540)));
    }
}
