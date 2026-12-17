//! A fake fullscreen X11 game for spike S1 (Wine/Proton games are XWayland
//! clients): a normal, focusable window with `_NET_WM_STATE_FULLSCREEN`, a
//! checkerboard pattern, and a JSON-lines log of clicks, keys and focus changes
//! on stdout. Its title is "iwr-game", like the Wayland fake game.
//!
//!   x11-game

use std::io::Write;
use std::time::Instant;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        UTF8_STRING,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_STATE,
        _NET_WM_STATE_FULLSCREEN,
    }
}

fn log(t0: Instant, mut v: Value) {
    v["t_ms"] = json!(t0.elapsed().as_millis() as u64);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn main() -> Result<()> {
    let t0 = Instant::now();
    let (conn, screen_num) = RustConnection::connect(None).context("connecting to X")?;
    let atoms = Atoms::new(&conn)?.reply()?;
    let screen = conn.setup().roots[screen_num].clone();
    let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
    let win = conn.generate_id()?;
    let events = EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::KEY_PRESS
        | EventMask::FOCUS_CHANGE;
    let aux = CreateWindowAux::new()
        .background_pixel(screen.black_pixel)
        .event_mask(events);
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        0,
        0,
        w,
        h,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &aux,
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"iwr-game",
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_NAME,
        atoms.UTF8_STRING,
        b"iwr-game",
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"iwr-x11-game\0IwrX11Game\0",
    )?;
    // A normal, focusable application window: WM_HINTS input = True.
    conn.change_property32(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_HINTS,
        AtomEnum::WM_HINTS,
        &[1, 1, 1, 0, 0, 0, 0, 0, 0],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms.WM_PROTOCOLS,
        AtomEnum::ATOM,
        &[atoms.WM_DELETE_WINDOW],
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_STATE,
        AtomEnum::ATOM,
        &[atoms._NET_WM_STATE_FULLSCREEN],
    )?;

    // Two GCs for a 64-pixel checkerboard (true-colour root visual assumed).
    let (ga, gb) = (conn.generate_id()?, conn.generate_id()?);
    conn.create_gc(ga, win, &CreateGCAux::new().foreground(0x0050_6a2a))?;
    conn.create_gc(gb, win, &CreateGCAux::new().foreground(0x00c8_5a1e))?;
    conn.map_window(win)?;
    conn.flush()?;
    log(
        t0,
        json!({"event": "ready", "window": format!("0x{win:x}"), "size": [w, h]}),
    );

    let (mut cw, mut ch) = (w, h);
    loop {
        match conn.wait_for_event()? {
            Event::Expose(e) if e.count == 0 => {
                let (mut a, mut b) = (vec![], vec![]);
                for y in (0..ch).step_by(64) {
                    for x in (0..cw).step_by(64) {
                        let r = Rectangle {
                            x: x as i16,
                            y: y as i16,
                            width: 64,
                            height: 64,
                        };
                        if ((x / 64) + (y / 64)) % 2 == 0 {
                            a.push(r)
                        } else {
                            b.push(r)
                        }
                    }
                }
                conn.poly_fill_rectangle(win, ga, &a)?;
                conn.poly_fill_rectangle(win, gb, &b)?;
                conn.flush()?;
            }
            Event::ConfigureNotify(e) => {
                (cw, ch) = (e.width, e.height);
                log(
                    t0,
                    json!({"event": "configure", "x": e.x, "y": e.y, "width": e.width, "height": e.height}),
                );
            }
            Event::ButtonPress(e) => log(
                t0,
                json!({"event": "button-press", "button": e.detail, "x": e.event_x, "y": e.event_y}),
            ),
            Event::KeyPress(e) => log(t0, json!({"event": "key-press", "keycode": e.detail})),
            Event::FocusIn(e) => log(
                t0,
                json!({"event": "focus-in", "mode": format!("{:?}", e.mode), "detail": format!("{:?}", e.detail)}),
            ),
            Event::FocusOut(e) => log(
                t0,
                json!({"event": "focus-out", "mode": format!("{:?}", e.mode), "detail": format!("{:?}", e.detail)}),
            ),
            Event::ClientMessage(e) if e.type_ == atoms.WM_PROTOCOLS => return Ok(()),
            _ => {}
        }
    }
}
