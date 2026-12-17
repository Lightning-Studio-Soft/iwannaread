//! Geometry source "XWayland": find an X11 window by name and print its
//! client-area rectangle in X root coordinates, the way the overlay would for a
//! Wine/Proton game.
//!
//!   DISPLAY=:N x11-geom [--name iwr-game-x11]
use s5_geometry::Args;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

fn name_of(conn: &impl Connection, win: Window, net_wm_name: Atom, _utf8: Atom) -> Option<String> {
    // AnyPropertyType: xwayland-satellite stores _NET_WM_NAME as STRING, not UTF8_STRING.
    for prop in [net_wm_name, AtomEnum::WM_NAME.into()] {
        let reply = conn
            .get_property(false, win, prop, AtomEnum::ANY, 0, 1024)
            .ok()?
            .reply();
        if let Ok(r) = reply
            && !r.value.is_empty()
        {
            return Some(String::from_utf8_lossy(&r.value).into_owned());
        }
    }
    None
}

fn find(conn: &impl Connection, win: Window, want: &str, a: Atom, u: Atom) -> Option<Window> {
    if name_of(conn, win, a, u).as_deref() == Some(want) {
        return Some(win);
    }
    let tree = conn.query_tree(win).ok()?.reply().ok()?;
    tree.children
        .iter()
        .rev()
        .find_map(|&c| find(conn, c, want, a, u))
}

fn main() {
    s5_geometry::require_nested_x_display();
    let args = Args::from_env();
    let want = args.get("--name").unwrap_or_else(|| "iwr-game-x11".into());
    // libxcb, not the pure-Rust connection: x11rb's own transport ignores abstract
    // sockets, and nested XWayland in the sandbox is reachable only through one.
    let (conn, screen_num) = x11rb::xcb_ffi::XCBConnection::connect(None).expect("connect to X");
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let atom = |n: &str| {
        conn.intern_atom(false, n.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let (a, u) = (atom("_NET_WM_NAME"), atom("UTF8_STRING"));
    let t0 = std::time::Instant::now();
    let Some(win) = find(&conn, root, &want, a, u) else {
        eprintln!("no window named {want:?}");
        std::process::exit(1);
    };
    let g = conn.get_geometry(win).unwrap().reply().unwrap();
    // Which X window manager is this? (xwayland-satellite cannot report real
    // positions, so the overlay must recognise it.) EWMH: root._NET_SUPPORTING_WM_CHECK
    // names a window whose _NET_WM_NAME is the WM's name.
    let check = atom("_NET_SUPPORTING_WM_CHECK");
    let wm_name = conn
        .get_property(false, root, check, AtomEnum::WINDOW, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().and_then(|mut v| v.next()))
        .and_then(|w| name_of(&conn, w, a, u))
        .unwrap_or_default();
    let t = conn
        .translate_coordinates(win, root, 0, 0)
        .unwrap()
        .reply()
        .unwrap();
    let us = t0.elapsed().as_micros();
    println!(
        "{{\"source\":\"xwayland\",\"window\":\"0x{win:x}\",\"x\":{},\"y\":{},\"w\":{},\"h\":{},\"root_w\":{},\"root_h\":{},\"wm_name\":{:?},\"query_us\":{us}}}",
        t.dst_x,
        t.dst_y,
        g.width,
        g.height,
        screen.width_in_pixels,
        screen.height_in_pixels,
        wm_name
    );
}
