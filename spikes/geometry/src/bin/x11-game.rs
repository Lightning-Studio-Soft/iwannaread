//! X11 "game" (stands in for a Wine/Proton game under XWayland): the same test
//! scene as wl-game, drawn with PutImage.
//!
//!   DISPLAY=:N x11-game [--size 800x500] [--pos 200,150] [--fullscreen] [--name iwr-game-x11]
//!
//! Prints one JSON line per ConfigureNotify with the window's own root
//! coordinates, as a game would see them.
use s5_geometry::{Args, render_game};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

fn main() {
    s5_geometry::require_nested_x_display();
    let args = Args::from_env();
    let size = args.get("--size").unwrap_or_else(|| "800x500".into());
    let (w, h) = size.split_once('x').expect("--size WxH");
    let (mut w, mut h) = (w.parse::<u16>().unwrap(), h.parse::<u16>().unwrap());
    let pos = args.get("--pos").unwrap_or_else(|| "200,150".into());
    let (px, py) = pos.split_once(',').expect("--pos X,Y");
    let (px, py) = (px.parse::<i16>().unwrap(), py.parse::<i16>().unwrap());
    let name = args.get("--name").unwrap_or_else(|| "iwr-game-x11".into());

    // libxcb, not the pure-Rust connection: x11rb's own transport ignores abstract
    // sockets, and nested XWayland in the sandbox is reachable only through one.
    let (conn, screen_num) = x11rb::xcb_ffi::XCBConnection::connect(None).expect("connect to X");
    let screen = &conn.setup().roots[screen_num];
    assert_eq!(screen.root_depth, 24, "expects a 24-bit root visual");
    let root = screen.root;
    let win = conn.generate_id().unwrap();
    conn.create_window(
        24,
        win,
        root,
        px,
        py,
        w,
        h,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(0)
            .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
    )
    .unwrap();
    let atom = |n: &str| {
        conn.intern_atom(false, n.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    };
    let utf8 = atom("UTF8_STRING");
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        name.as_bytes(),
    )
    .unwrap();
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atom("_NET_WM_NAME"),
        utf8,
        name.as_bytes(),
    )
    .unwrap();
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"iwr-game\0iwr-game\0",
    )
    .unwrap();
    // WM_NORMAL_HINTS: USPosition | PPosition | PSize with the requested geometry.
    let mut hints = [0u32; 18];
    hints[0] = 1 | 4 | 8; // USPosition | PPosition | PSize
    hints[1] = px as u32;
    hints[2] = py as u32;
    hints[3] = w as u32;
    hints[4] = h as u32;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &hints,
    )
    .unwrap();
    if args.flag("--fullscreen") {
        let fs = atom("_NET_WM_STATE_FULLSCREEN");
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atom("_NET_WM_STATE"),
            AtomEnum::ATOM,
            &[fs],
        )
        .unwrap();
    }
    let gc = conn.generate_id().unwrap();
    conn.create_gc(gc, win, &CreateGCAux::new()).unwrap();
    conn.map_window(win).unwrap();
    if args.flag("--fullscreen") {
        // EWMH: a mapped window asks the WM with a _NET_WM_STATE client message
        // (the pre-map property alone is ignored by some WMs, e.g. xwayland-satellite).
        let ev = ClientMessageEvent::new(
            32,
            win,
            atom("_NET_WM_STATE"),
            [1, atom("_NET_WM_STATE_FULLSCREEN"), 0, 1, 0],
        );
        conn.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        )
        .unwrap();
    }
    conn.flush().unwrap();

    let draw = |w: u16, h: u16| {
        let px = render_game(w as i32, h as i32, 0);
        let rows_per_req = (200_000 / (w as usize * 4)).max(1);
        for y0 in (0..h as usize).step_by(rows_per_req) {
            let rows = rows_per_req.min(h as usize - y0);
            let mut data = Vec::with_capacity(rows * w as usize * 4);
            for p in &px[y0 * w as usize..(y0 + rows) * w as usize] {
                data.extend_from_slice(&p.to_le_bytes()); // BGRX on little-endian servers
            }
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                win,
                gc,
                w,
                rows as u16,
                0,
                y0 as i16,
                0,
                24,
                &data,
            )
            .unwrap();
        }
        conn.flush().unwrap();
    };

    let mut resent = false;
    loop {
        match conn.wait_for_event().expect("X connection lost") {
            Event::Expose(e) if e.count == 0 => {
                draw(w, h);
                if !resent {
                    // Some WMs map without a ConfigureNotify; report the first expose too.
                    let t = conn
                        .translate_coordinates(win, root, 0, 0)
                        .unwrap()
                        .reply()
                        .unwrap();
                    println!(
                        "{{\"event\":\"expose\",\"root_x\":{},\"root_y\":{},\"w\":{w},\"h\":{h}}}",
                        t.dst_x, t.dst_y
                    );
                }
                if args.flag("--fullscreen") && !resent {
                    // Ask again once the window is really mapped: xwayland-satellite
                    // drops a request that arrives before its Wayland toplevel exists.
                    let ev = ClientMessageEvent::new(
                        32,
                        win,
                        atom("_NET_WM_STATE"),
                        [1, atom("_NET_WM_STATE_FULLSCREEN"), 0, 1, 0],
                    );
                    conn.send_event(
                        false,
                        root,
                        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                        ev,
                    )
                    .unwrap();
                    conn.flush().unwrap();
                }
                resent = true;
            }
            Event::ConfigureNotify(e) if e.window == win => {
                if (e.width, e.height) != (w, h) {
                    w = e.width;
                    h = e.height;
                    draw(w, h);
                }
                let t = conn
                    .translate_coordinates(win, root, 0, 0)
                    .unwrap()
                    .reply()
                    .unwrap();
                println!(
                    "{{\"event\":\"configure\",\"root_x\":{},\"root_y\":{},\"w\":{},\"h\":{}}}",
                    t.dst_x, t.dst_y, w, h
                );
            }
            _ => {}
        }
    }
}
