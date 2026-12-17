use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as eh, ext_foreign_toplevel_list_v1 as el,
};

mod proto {
    #![allow(
        dead_code,
        non_camel_case_types,
        unused_unsafe,
        unused_variables,
        non_upper_case_globals,
        non_snake_case,
        unused_imports,
        missing_docs,
        clippy::all
    )]

    pub mod toplevel_info {
        mod wayland_client {
            pub use ::wayland_client::backend::ObjectId;
            pub use ::wayland_client::*;
        }
        use wayland_client::protocol::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;

        pub mod __interfaces {
            use wayland_client::protocol::__interfaces::*;
            use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
            wayland_scanner::generate_interfaces!("protocols/cosmic-toplevel-info-unstable-v1.xml");
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!("protocols/cosmic-toplevel-info-unstable-v1.xml");
    }

    pub mod toplevel_management {
        mod wayland_client {
            pub use ::wayland_client::backend::ObjectId;
            pub use ::wayland_client::*;
        }
        use super::toplevel_info::*;
        use wayland_client::protocol::*;

        pub mod __interfaces {
            use super::super::toplevel_info::__interfaces::*;
            use wayland_client::protocol::__interfaces::*;
            wayland_scanner::generate_interfaces!(
                "protocols/cosmic-toplevel-management-unstable-v1.xml"
            );
        }
        use self::__interfaces::*;

        wayland_scanner::generate_client_code!(
            "protocols/cosmic-toplevel-management-unstable-v1.xml"
        );
    }
}

use proto::toplevel_info::{zcosmic_toplevel_handle_v1 as ch, zcosmic_toplevel_info_v1 as ci};
use proto::toplevel_management::zcosmic_toplevel_manager_v1 as cm;

struct Top {
    ext: eh::ExtForeignToplevelHandleV1,
    title: String,
    app_id: String,
    closed: bool,
}

#[derive(Default)]
struct State {
    tops: Vec<Top>,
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

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(
    ci::ZcosmicToplevelInfoV1,
    ch::ZcosmicToplevelHandleV1,
    cm::ZcosmicToplevelManagerV1,
    wl_seat::WlSeat
);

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
                title: String::new(),
                app_id: String::new(),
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
            eh::Event::Title { title } => t.title = title,
            eh::Event::AppId { app_id } => t.app_id = app_id,
            eh::Event::Closed => t.closed = true,
            _ => {}
        }
    }
}

pub fn main() {
    if let Err(e) = run() {
        println!("{{\"activated\":false,\"error\":{:?}}}", e.to_string());
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let title = args
        .next()
        .ok_or("usage: iwr-cosmic-activate <title> [--timeout-ms N]")?;
    let mut timeout = Duration::from_millis(3000);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--timeout-ms" => {
                timeout = Duration::from_millis(args.next().ok_or("--timeout-ms N")?.parse()?)
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let _list: el::ExtForeignToplevelListV1 = globals.bind(&qh, 1..=1, ())?;
    let info: ci::ZcosmicToplevelInfoV1 = globals
        .bind(&qh, 2..=3, ())
        .map_err(|_| "no zcosmic_toplevel_info_v1 v2+: not COSMIC?")?;
    let manager: cm::ZcosmicToplevelManagerV1 = globals
        .bind(&qh, 1..=4, ())
        .map_err(|_| "no zcosmic_toplevel_manager_v1: not COSMIC?")?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
    let mut state = State::default();
    let start = Instant::now();
    loop {
        queue.roundtrip(&mut state)?;
        if let Some(t) = state.tops.iter().find(|t| !t.closed && t.title == title) {
            let handle = info.get_cosmic_toplevel(&t.ext, &qh, ());
            manager.activate(&handle, &seat);
            queue.roundtrip(&mut state)?;
            println!("{{\"activated\":true,\"title\":{title:?}}}");
            return Ok(());
        }
        if start.elapsed() > timeout {
            // Name only test windows, never the user's own.
            let ours: Vec<&str> = state
                .tops
                .iter()
                .map(|t| t.title.as_str())
                .filter(|t| t.contains("IWR") || t.contains("Stimulus") || t.contains("iwr"))
                .collect();
            return Err(format!(
                "no window titled {title:?} ({} windows; test windows: {ours:?}; title lengths and app ids: {:?})",
                state.tops.len(),
                state.tops.iter().map(|t| (t.title.chars().count(), t.app_id.as_str())).collect::<Vec<_>>()
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
