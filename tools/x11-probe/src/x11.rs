//! What the X server says about the overlay and the game, as JSON, for the
//! X11 overlay e2e (`scripts/e2e/x11-overlay.sh`).
//!
//! ```text
//! iwr-x11-probe [CLASS...]
//! ```
//!
//! Connects to `$DISPLAY` (through libxcb, which also reaches abstract-only
//! sockets such as Xvfb's and XWayland's here) and prints:
//! - `root`: the active window (`_NET_ACTIVE_WINDOW`), the input focus, the
//!   window manager's name, and the stacking order bottom to top (the root's
//!   children, with the `WM_CLASS` of each managed client inside a frame);
//! - `windows`: every window whose `WM_CLASS` contains one of `CLASS`
//!   (default `iwannaread`): its depth and visual class, override-redirect,
//!   map state, root geometry, `_NET_WM_STATE`, `_NET_WM_WINDOW_TYPE`,
//!   `WM_HINTS` input, `WM_PROTOCOLS` and the XShape input rectangles.
//!
//! - `cursor`: the pointer shape on screen now (XFixes): its size, hot spot
//!   and a checksum of its pixels, so tests tell shapes apart. With
//!   `IWR_X11_PROBE_CURSOR=FILE` its pixels are also written there as a PAM
//!   image (`magick FILE out.png`).
//!
//! It only reads; it never changes a window.

use std::error::Error;

use serde_json::{Value, json};
use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::xcb_ffi::XCBConnection;

type Res<T> = Result<T, Box<dyn Error>>;

fn atom(c: &XCBConnection, name: &str) -> Res<u32> {
    Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

fn name_of(c: &XCBConnection, a: u32) -> String {
    c.get_atom_name(a)
        .ok()
        .and_then(|r| r.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.name).into_owned())
        .unwrap_or_default()
}

fn prop32(c: &XCBConnection, w: Window, a: u32) -> Option<Vec<u32>> {
    let r = c
        .get_property(false, w, a, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    r.value32().map(|v| v.collect())
}

fn prop_str(c: &XCBConnection, w: Window, a: u32) -> Option<String> {
    let r = c
        .get_property(false, w, a, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    (!r.value.is_empty()).then(|| String::from_utf8_lossy(&r.value).replace('\0', " "))
}

fn atom_names(c: &XCBConnection, w: Window, a: u32) -> Vec<String> {
    prop32(c, w, a)
        .unwrap_or_default()
        .into_iter()
        .map(|x| name_of(c, x))
        .collect()
}

/// The client inside a top-level (a frame's child with `WM_CLASS`), or the
/// top-level itself.
fn client_of(c: &XCBConnection, top: Window) -> Window {
    let class: u32 = AtomEnum::WM_CLASS.into();
    if prop_str(c, top, class).is_some() {
        return top;
    }
    c.query_tree(top)
        .ok()
        .and_then(|r| r.reply().ok())
        .and_then(|t| {
            t.children
                .into_iter()
                .find(|w| prop_str(c, *w, class).is_some())
        })
        .unwrap_or(top)
}

pub fn main() -> Res<()> {
    let wanted: Vec<String> = {
        let a: Vec<String> = std::env::args().skip(1).collect();
        if a.is_empty() {
            vec!["iwannaread".into()]
        } else {
            a
        }
    };
    let (c, screen) = XCBConnection::connect(None)?;
    let root = c.setup().roots[screen].root;
    let class: u32 = AtomEnum::WM_CLASS.into();
    let hints: u32 = AtomEnum::WM_HINTS.into();
    let net_active = atom(&c, "_NET_ACTIVE_WINDOW")?;
    let net_state = atom(&c, "_NET_WM_STATE")?;
    let net_type = atom(&c, "_NET_WM_WINDOW_TYPE")?;
    let protocols = atom(&c, "WM_PROTOCOLS")?;
    let check = atom(&c, "_NET_SUPPORTING_WM_CHECK")?;
    let net_name = atom(&c, "_NET_WM_NAME")?;

    let active = prop32(&c, root, net_active).and_then(|v| v.first().copied());
    let focus = c.get_input_focus()?.reply()?.focus;
    let wm = prop32(&c, root, check)
        .and_then(|v| v.first().copied())
        .and_then(|w| prop_str(&c, w, net_name));
    let pointer = c
        .query_pointer(root)
        .ok()
        .and_then(|r| r.reply().ok())
        .map(|p| [p.root_x, p.root_y]);
    let tops = c.query_tree(root)?.reply()?.children;
    let mut stacking = Vec::new();
    let mut matches = Vec::new();
    for top in &tops {
        let client = client_of(&c, *top);
        let cls = prop_str(&c, client, class);
        let attrs = c.get_window_attributes(*top)?.reply()?;
        if cls.is_some() && attrs.map_state == x11rb::protocol::xproto::MapState::VIEWABLE {
            stacking.push(json!({
                "top": format!("{top:#x}"),
                "client": format!("{client:#x}"),
                "class": cls,
            }));
        }
        if cls
            .as_deref()
            .is_some_and(|s| wanted.iter().any(|w| s.contains(w.as_str())))
        {
            matches.push(client);
        }
    }
    let visuals: Vec<_> = c.setup().roots[screen]
        .allowed_depths
        .iter()
        .flat_map(|d| {
            d.visuals
                .iter()
                .map(move |v| (v.visual_id, d.depth, v.class))
        })
        .collect();
    let mut windows = Vec::new();
    for w in matches {
        let attrs = c.get_window_attributes(w)?.reply()?;
        let geom = c.get_geometry(w)?.reply()?;
        let abs = c.translate_coordinates(w, root, 0, 0)?.reply()?;
        let input = c.shape_get_rectangles(w, shape::SK::INPUT)?.reply()?;
        let h = prop32(&c, w, hints);
        let visual = visuals.iter().find(|v| v.0 == attrs.visual);
        windows.push(json!({
            "window": format!("{w:#x}"),
            "class": prop_str(&c, w, class),
            "depth": geom.depth,
            "visual": format!("{:#x}", attrs.visual),
            "visual_class": visual.map(|v| format!("{:?}", v.2)),
            "override_redirect": attrs.override_redirect,
            "map_state": format!("{:?}", attrs.map_state),
            "geometry": [abs.dst_x, abs.dst_y, geom.width, geom.height],
            "net_wm_state": atom_names(&c, w, net_state),
            "net_wm_window_type": atom_names(&c, w, net_type),
            "wm_protocols": atom_names(&c, w, protocols),
            // WM_HINTS: flags, input (InputHint = bit 0).
            "wm_hints_input": h.as_ref().and_then(|h| {
                (h.first().is_some_and(|f| f & 1 == 1)).then(|| h.get(1).is_some_and(|v| *v != 0))
            }),
            "input_shape": input.rectangles.iter()
                .map(|r| [i32::from(r.x), i32::from(r.y), i32::from(r.width), i32::from(r.height)])
                .collect::<Vec<_>>(),
            "is_active": active == Some(w),
            "has_focus": focus == w,
        }));
    }
    let class_of = |w: Option<Window>| -> Value {
        w.filter(|w| *w > 1)
            .and_then(|w| prop_str(&c, client_of(&c, w), class))
            .map_or(Value::Null, Value::from)
    };
    println!(
        "{}",
        json!({
            "root": {
                "wm": wm,
                "active": active.map(|a| format!("{a:#x}")),
                "active_class": class_of(active),
                "focus": format!("{focus:#x}"),
                "focus_class": class_of(Some(focus)),
                "stacking_bottom_to_top": stacking,
                "pointer": pointer,
            },
            "cursor": cursor(&c),
            "windows": windows,
        })
    );
    Ok(())
}

/// The cursor on screen now, through XFixes (`cursor` in the module docs).
fn cursor(c: &XCBConnection) -> Value {
    use x11rb::protocol::xfixes::ConnectionExt as _;
    if c.xfixes_query_version(4, 0)
        .ok()
        .and_then(|r| r.reply().ok())
        .is_none()
    {
        return Value::Null;
    }
    let Some(img) = c
        .xfixes_get_cursor_image_and_name()
        .ok()
        .and_then(|r| r.reply().ok())
    else {
        return Value::Null;
    };
    // FNV-1a over the ARGB pixels: equal shapes, equal sums.
    let sum = img
        .cursor_image
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, p| {
            (h ^ u64::from(*p)).wrapping_mul(0x100_0000_01b3)
        });
    if let Some(path) = std::env::var_os("IWR_X11_PROBE_CURSOR") {
        let mut pam = format!(
            "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
            img.width, img.height
        )
        .into_bytes();
        for p in &img.cursor_image {
            let [a, r, g, b] = p.to_be_bytes();
            pam.extend_from_slice(&[r, g, b, a]);
        }
        let _ = std::fs::write(path, pam);
    }
    json!({
        "width": img.width,
        "height": img.height,
        "xhot": img.xhot,
        "yhot": img.yhot,
        "name": String::from_utf8_lossy(&img.name),
        "sum": format!("{sum:016x}"),
    })
}
