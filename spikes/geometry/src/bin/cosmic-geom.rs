//! Geometry source "COSMIC toplevel info": bind ext_foreign_toplevel_list_v1
//! and zcosmic_toplevel_info_v1 (v2+ sends `geometry` per output) and print
//! every toplevel's rectangle as JSON lines.
//!
//!   cosmic-geom [--app-id iwr-game] [--watch SECONDS]
//!
//! The geometry event is output-local; we add the output's xdg-output logical
//! position to get global coordinates.
use cosmic_protocols::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1 as ch, zcosmic_toplevel_info_v1 as ci,
};
use s5_geometry::Args;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_registry},
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as eh, ext_foreign_toplevel_list_v1 as el,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1 as xom, zxdg_output_v1 as xo,
};

#[derive(Default)]
struct Top {
    title: String,
    app_id: String,
    cosmic: Option<ch::ZcosmicToplevelHandleV1>,
    geometry: Option<(u32, i32, i32, i32, i32)>, // output id, x, y, w, h
}

#[derive(Default)]
struct Out {
    name: String,
    pos: (i32, i32),
}

struct State {
    tops: Vec<(eh::ExtForeignToplevelHandleV1, Top)>,
    outputs: Vec<(wl_output::WlOutput, Out)>,
    start: Instant,
    watch: bool,
    filter: Option<String>,
}

impl State {
    fn print(&self, idx: usize, why: &str) {
        let t = &self.tops[idx].1;
        if self.filter.as_ref().is_some_and(|f| *f != t.app_id) {
            return;
        }
        let Some((oid, x, y, w, h)) = t.geometry else {
            return;
        };
        let out = self
            .outputs
            .iter()
            .find(|(o, _)| o.id().protocol_id() == oid);
        let (ox, oy) = out.map_or((0, 0), |(_, o)| o.pos);
        let oname = out.map_or("?", |(_, o)| o.name.as_str());
        println!(
            "{{\"source\":\"cosmic-toplevel-info\",\"why\":\"{why}\",\"t_ms\":{},\"app_id\":\"{}\",\"title\":\"{}\",\"output\":\"{oname}\",\"local\":[{x},{y},{w},{h}],\"x\":{},\"y\":{},\"w\":{w},\"h\":{h}}}",
            self.start.elapsed().as_millis(),
            t.app_id,
            t.title,
            x + ox,
            y + oy
        );
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        s: &mut Self,
        o: &wl_output::WlOutput,
        e: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = e
            && let Some((_, out)) = s.outputs.iter_mut().find(|(x, _)| x == o)
        {
            out.name = name;
        }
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
impl Dispatch<xo::ZxdgOutputV1, wl_output::WlOutput> for State {
    fn event(
        s: &mut Self,
        _: &xo::ZxdgOutputV1,
        e: xo::Event,
        o: &wl_output::WlOutput,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xo::Event::LogicalPosition { x, y } = e
            && let Some((_, out)) = s.outputs.iter_mut().find(|(x, _)| x == o)
        {
            out.pos = (x, y);
        }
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
            s.tops.push((toplevel, Top::default()));
        }
    }
    event_created_child!(State, el::ExtForeignToplevelListV1, [el::EVT_TOPLEVEL_OPCODE => (eh::ExtForeignToplevelHandleV1, ())]);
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
        let Some((_, t)) = s.tops.iter_mut().find(|(x, _)| x == h) else {
            return;
        };
        match e {
            eh::Event::Title { title } => t.title = title,
            eh::Event::AppId { app_id } => t.app_id = app_id,
            _ => {}
        }
    }
}
impl Dispatch<ci::ZcosmicToplevelInfoV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ci::ZcosmicToplevelInfoV1,
        _: ci::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ch::ZcosmicToplevelHandleV1, usize> for State {
    fn event(
        s: &mut Self,
        _: &ch::ZcosmicToplevelHandleV1,
        e: ch::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ch::Event::Geometry {
            output,
            x,
            y,
            width,
            height,
        } = e
        {
            s.tops[*idx].1.geometry = Some((output.id().protocol_id(), x, y, width, height));
            if s.watch {
                s.print(*idx, "geometry-event");
            }
        }
    }
}

fn main() {
    s5_geometry::require_nested_session();
    let args = Args::from_env();
    let watch = args.get("--watch").map(|s| s.parse::<f64>().unwrap());
    let conn = Connection::connect_to_env().expect("no Wayland display");
    let (globals, mut q) = registry_queue_init::<State>(&conn).unwrap();
    let qh = q.handle();
    let list: el::ExtForeignToplevelListV1 = globals
        .bind(&qh, 1..=1, ())
        .expect("ext_foreign_toplevel_list_v1 missing");
    let info: ci::ZcosmicToplevelInfoV1 = globals
        .bind(&qh, 2..=3, ())
        .expect("zcosmic_toplevel_info_v1 v2+ missing");
    let xom: Option<xom::ZxdgOutputManagerV1> = globals.bind(&qh, 2..=3, ()).ok();
    let mut st = State {
        tops: vec![],
        outputs: vec![],
        start: Instant::now(),
        watch: watch.is_some(),
        filter: args.get("--app-id"),
    };
    for g in globals.contents().clone_list() {
        if g.interface == "wl_output" {
            let o: wl_output::WlOutput = globals.registry().bind(g.name, g.version.min(4), &qh, ());
            if let Some(m) = &xom {
                m.get_xdg_output(&o, &qh, o.clone());
            }
            st.outputs.push((o, Out::default()));
        }
    }
    let _ = &list;
    q.roundtrip(&mut st).unwrap();
    q.roundtrip(&mut st).unwrap();
    for i in 0..st.tops.len() {
        let c = info.get_cosmic_toplevel(&st.tops[i].0, &qh, i);
        st.tops[i].1.cosmic = Some(c);
    }
    // cosmic-comp sends geometry from its refresh loop, ~100 ms after
    // get_cosmic_toplevel, not within the next roundtrip.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && st.tops.iter().any(|(_, t)| t.geometry.is_none()) {
        q.roundtrip(&mut st).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    if !st.watch {
        for i in 0..st.tops.len() {
            if st.tops[i].1.geometry.is_none() {
                eprintln!(
                    "no geometry for {:?} ({:?})",
                    st.tops[i].1.app_id, st.tops[i].1.title
                );
            }
            st.print(i, "snapshot");
        }
        return;
    }
    let until = Instant::now() + Duration::from_secs_f64(watch.unwrap());
    for i in 0..st.tops.len() {
        st.print(i, "snapshot");
    }
    while Instant::now() < until {
        conn.flush().unwrap();
        if let Some(guard) = q.prepare_read() {
            let _ = guard.read();
        }
        q.dispatch_pending(&mut st).unwrap();
    }
}
