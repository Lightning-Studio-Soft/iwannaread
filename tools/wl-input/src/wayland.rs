use std::io::{BufRead, Write};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_pointer::{Axis, AxisSource, ButtonState};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

struct State;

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
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ignore ZwlrVirtualPointerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardV1);
delegate_noop!(State: ignore OrgKdeKwinFakeInput);

/// An include-based US keymap; the compositor's xkbcommon resolves the includes.
const KEYMAP: &str = "xkb_keymap {\n\
    xkb_keycodes { include \"evdev+aliases(qwerty)\" };\n\
    xkb_types { include \"complete\" };\n\
    xkb_compat { include \"complete\" };\n\
    xkb_symbols { include \"pc+us+inet(evdev)\" };\n\
};\n";

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// Linux evdev keycode for a key name in a `combo`.
fn named_key(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let code = match lower.as_str() {
        "ctrl" | "control" => 29,
        "shift" => 42,
        "alt" => 56,
        "super" | "logo" | "meta" => 125,
        "esc" | "escape" => 1,
        "enter" | "return" => 28,
        "tab" => 15,
        "space" => 57,
        _ => {
            if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                return match n {
                    1..=10 => Some(58 + n),
                    11 => Some(87),
                    12 => Some(88),
                    _ => None,
                };
            }
            let mut chars = lower.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) if c != ' ' => evdev_key(c),
                _ => None,
            };
        }
    };
    Some(code)
}

/// Linux evdev keycode for a US-layout character.
fn evdev_key(c: char) -> Option<u32> {
    const LETTERS: [u32; 26] = [
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
        45, 21, 44,
    ];
    match c {
        'a'..='z' => Some(LETTERS[(c as u8 - b'a') as usize]),
        '1'..='9' => Some(2 + (c as u8 - b'1') as u32),
        '0' => Some(11),
        ' ' => Some(57),
        _ => None,
    }
}

enum Device {
    Wlr {
        pointer: ZwlrVirtualPointerV1,
        keyboard: Option<ZwpVirtualKeyboardV1>,
        extent: (u32, u32),
    },
    Kde(OrgKdeKwinFakeInput),
    /// Only `zwp_virtual_keyboard_v1` (a live COSMIC session): keys work,
    /// pointer commands are reported and ignored.
    Keyboard(ZwpVirtualKeyboardV1),
}

fn virtual_keyboard(
    globals: &GlobalList,
    qh: &QueueHandle<State>,
    seat: &WlSeat,
) -> Result<ZwpVirtualKeyboardV1, Box<dyn std::error::Error>> {
    let m = globals.bind::<ZwpVirtualKeyboardManagerV1, _, _>(qh, 1..=1, ())?;
    let kb = m.create_virtual_keyboard(seat, qh, ());
    let fd = rustix::fs::memfd_create("iwr-keymap", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut file = std::fs::File::from(fd);
    file.write_all(KEYMAP.as_bytes())?;
    file.write_all(&[0])?;
    kb.keymap(1, file.as_fd(), (KEYMAP.len() + 1) as u32);
    Ok(kb)
}

impl Device {
    fn connect(
        globals: &GlobalList,
        qh: &QueueHandle<State>,
        extent: (u32, u32),
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if let Ok(manager) = globals.bind::<ZwlrVirtualPointerManagerV1, _, _>(qh, 1..=2, ()) {
            let seat: WlSeat = globals.bind(qh, 1..=7, ())?;
            let pointer = manager.create_virtual_pointer(Some(&seat), qh, ());
            let keyboard = virtual_keyboard(globals, qh, &seat).ok();
            eprintln!(
                "backend: wlr virtual pointer (keyboard: {})",
                keyboard.is_some()
            );
            return Ok(Self::Wlr {
                pointer,
                keyboard,
                extent,
            });
        }
        let Ok(fake) = globals.bind::<OrgKdeKwinFakeInput, _, _>(qh, 4..=5, ()) else {
            let seat: WlSeat = globals.bind(qh, 1..=7, ())?;
            let kb = virtual_keyboard(globals, qh, &seat)?;
            eprintln!("backend: virtual keyboard only (no pointer)");
            return Ok(Self::Keyboard(kb));
        };
        fake.authenticate(
            "iwannaread tests".into(),
            "drive the e2e overlay tests".into(),
        );
        eprintln!("backend: org_kde_kwin_fake_input");
        Ok(Self::Kde(fake))
    }

    fn motion(&self, t: u32, x: u32, y: u32) {
        match self {
            Self::Wlr {
                pointer, extent, ..
            } => {
                pointer.motion_absolute(t, x, y, extent.0, extent.1);
                pointer.frame();
            }
            Self::Kde(f) => f.pointer_motion_absolute(x as f64, y as f64),
            Self::Keyboard(_) => eprintln!("no virtual pointer: motion ignored"),
        }
    }

    /// Turn the wheel `notches` (positive: towards the user, down; as
    /// `wl_pointer.axis` counts), 15 units a notch.
    fn scroll(&self, t: u32, notches: i32) {
        let value = 15.0 * f64::from(notches);
        match self {
            Self::Wlr { pointer, .. } => {
                pointer.axis_source(AxisSource::Wheel);
                pointer.axis_discrete(t, Axis::VerticalScroll, value, notches);
                pointer.frame();
            }
            Self::Kde(f) => f.axis(0, value),
            Self::Keyboard(_) => eprintln!("no virtual pointer: scroll ignored"),
        }
    }

    fn button(&self, t: u32, pressed: bool) {
        self.button_code(t, BTN_LEFT, pressed);
    }

    fn button_code(&self, t: u32, code: u32, pressed: bool) {
        match self {
            Self::Wlr { pointer, .. } => {
                let state = if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                pointer.button(t, code, state);
                pointer.frame();
            }
            Self::Kde(f) => f.button(code, pressed as u32),
            Self::Keyboard(_) => eprintln!("no virtual pointer: button ignored"),
        }
    }

    fn key(&self, t: u32, code: u32, pressed: bool) -> Result<(), &'static str> {
        match self {
            Self::Wlr {
                keyboard: Some(kb), ..
            } => kb.key(t, code, pressed as u32),
            Self::Wlr { keyboard: None, .. } => return Err("no virtual keyboard"),
            Self::Kde(f) => f.keyboard_key(code, pressed as u32),
            Self::Keyboard(kb) => kb.key(t, code, pressed as u32),
        }
        Ok(())
    }
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let extent: (u32, u32) = match &args[..] {
        [w, h] => (w.parse()?, h.parse()?),
        _ => return Err("usage: iwr-wl-input WIDTH HEIGHT".into()),
    };

    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let device = Device::connect(&globals, &qh, extent)?;
    queue.roundtrip(&mut State)?;

    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u32;
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("move") => {
                let x: u32 = parts.next().ok_or("move X Y")?.parse()?;
                let y: u32 = parts.next().ok_or("move X Y")?.parse()?;
                device.motion(now(), x, y);
            }
            Some("scroll") => {
                let n: i32 = parts.next().ok_or("scroll NOTCHES")?.parse()?;
                device.scroll(now(), n);
            }
            Some("press" | "release") => {
                // `press KEY` ... `release KEY`: a key held down (hold-to-peek).
                let down = line.starts_with("press");
                let name = parts.next().ok_or("press KEY")?;
                match named_key(name) {
                    Some(code) => device.key(now(), code, down)?,
                    None => eprintln!("cannot parse key {name:?}"),
                }
            }
            Some("down") => device.button(now(), true),
            Some("up") => device.button(now(), false),
            Some("click") => {
                device.button(now(), true);
                conn.flush()?;
                pause(30);
                device.button(now(), false);
            }
            Some("rclick") => {
                device.button_code(now(), BTN_RIGHT, true);
                conn.flush()?;
                pause(30);
                device.button_code(now(), BTN_RIGHT, false);
            }
            Some("key") => {
                let code: u32 = parts.next().ok_or("key CODE")?.parse()?;
                device.key(now(), code, true)?;
                conn.flush()?;
                pause(25);
                device.key(now(), code, false)?;
            }
            Some("combo") => {
                let spec = parts.next().ok_or("combo A+B+KEY")?;
                let Some(codes) = spec.split('+').map(named_key).collect::<Option<Vec<u32>>>()
                else {
                    eprintln!("cannot parse combo {spec:?}");
                    continue;
                };
                for &code in &codes {
                    device.key(now(), code, true)?;
                    conn.flush()?;
                    pause(25);
                }
                for &code in codes.iter().rev() {
                    device.key(now(), code, false)?;
                    conn.flush()?;
                    pause(25);
                }
            }
            Some("type") => {
                let text = line.split_once(' ').map(|(_, t)| t).unwrap_or("");
                for c in text.chars() {
                    let Some(code) = evdev_key(c) else {
                        eprintln!("cannot type {c:?}");
                        continue;
                    };
                    device.key(now(), code, true)?;
                    conn.flush()?;
                    pause(25);
                    device.key(now(), code, false)?;
                    conn.flush()?;
                    pause(25);
                }
            }
            Some("sync") => {
                queue.roundtrip(&mut State)?;
                writeln!(stdout.lock(), "ok")?;
            }
            Some(other) => eprintln!("unknown command {other:?}"),
            None => {}
        }
        conn.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{evdev_key, named_key};

    #[test]
    fn maps_us_layout_keys() {
        assert_eq!(evdev_key('a'), Some(30));
        assert_eq!(evdev_key('z'), Some(44));
        assert_eq!(evdev_key('1'), Some(2));
        assert_eq!(evdev_key('0'), Some(11));
        assert_eq!(evdev_key('!'), None);
    }

    #[test]
    fn maps_combo_key_names() {
        assert_eq!(named_key("ctrl"), Some(29));
        assert_eq!(named_key("Alt"), Some(56));
        assert_eq!(named_key("shift"), Some(42));
        assert_eq!(named_key("super"), Some(125));
        assert_eq!(named_key("y"), Some(21));
        assert_eq!(named_key("F7"), Some(65));
        assert_eq!(named_key("f12"), Some(88));
        assert_eq!(named_key("hyper"), None);
        assert_eq!(named_key("f13"), None);
        assert_eq!(named_key(""), None);
    }
}
