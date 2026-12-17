//! The XGrabKey provider on a nested Xvfb: register, press the key with XTEST,
//! see the action; a key another client holds is refused; dropping lets go.
//!
//! The display is `IWR_X11_TEST_DISPLAY` (default `:286`; never the live
//! `:0`). The test starts and stops its own Xvfb there. Xvfb is in the flake's
//! default shell. Commands and output: docs/verification/phase2/x11-hotkeys/.
#![cfg(target_os = "linux")]
// Helpers outside #[test] fns unwrap too; clippy.toml only exempts test fns.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use iwr_bus::hotkey::{Hotkey, HotkeyError, HotkeyProvider};
use iwr_bus::x11::X11Hotkeys;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::xcb_ffi::XCBConnection;

const WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(300);

/// The display number in `:286`, `:286.0`, `unix:286`, `host:286.1`.
fn display_number(display: &str) -> Option<u32> {
    let after = display.rsplit_once(':')?.1;
    after.split('.').next()?.parse().ok()
}

/// A display number with no server, no lock file and no socket, drawn from
/// 900 up, far from the numbers any lane reserves.
fn absent_display() -> String {
    let unix = std::fs::read_to_string("/proc/net/unix").unwrap_or_default();
    (900..1000)
        .find(|n| {
            !std::path::Path::new(&format!("/tmp/.X{n}-lock")).exists()
                && !std::path::Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
                && !unix.contains(&format!("/tmp/.X11-unix/X{n}\n"))
        })
        .map(|n| format!(":{n}"))
        .expect("a free display number")
}

#[test]
fn the_live_display_guard_reads_the_number() {
    for live in [":0", ":0.0", "unix:0", "unix:0.1", "localhost:0", ":00"] {
        assert_eq!(display_number(live), Some(0), "{live}");
    }
    assert_eq!(display_number(":286"), Some(286));
    assert_eq!(display_number("unix:287.0"), Some(287));
    for odd in ["", "286", ":x", ":"] {
        assert_eq!(display_number(odd), None, "{odd:?}");
    }
}

fn connect(display: &str) -> Result<(XCBConnection, usize), x11rb::errors::ConnectError> {
    let name = std::ffi::CString::new(display).unwrap();
    XCBConnection::connect(Some(&name))
}

/// An Xvfb that dies with the test. `-noreset`: without it the server resets
/// when its last client leaves, and refuses connections for a moment.
struct Server {
    child: Child,
    display: String,
    /// The tests share one display: they run one after the other.
    _turn: std::sync::MutexGuard<'static, ()>,
}

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Server {
    fn start() -> Self {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
        let display = std::env::var("IWR_X11_TEST_DISPLAY").unwrap_or_else(|_| ":286".into());
        assert!(
            display_number(&display).is_some_and(|n| n != 0),
            "{display:?} is the live display or not a display name"
        );
        let child = Command::new("Xvfb")
            .args([
                &display,
                "-screen",
                "0",
                "800x600x24",
                "-nolisten",
                "tcp",
                "-noreset",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb is in the flake's default shell (nix develop)");
        let server = Self {
            child,
            display,
            _turn: turn,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while connect(&server.display).is_err() {
            assert!(Instant::now() < deadline, "Xvfb did not come up");
            std::thread::sleep(Duration::from_millis(50));
        }
        server
    }

    fn provider(&self) -> X11Hotkeys {
        X11Hotkeys::connect(Some(&self.display)).unwrap()
    }

    /// Press and release keys by keysym, in order, held together: modifiers
    /// first, as a person types a chord. Goes through XTEST, so it takes the
    /// same path as hardware input (and triggers passive grabs).
    fn chord(&self, keysyms: &[u32]) {
        self.keys(keysyms, true, true);
    }

    /// Press (`down`) and/or release (`up`) keys by keysym through XTEST.
    fn keys(&self, keysyms: &[u32], down: bool, up: bool) {
        let (conn, screen) = connect(&self.display).unwrap();
        let root = conn.setup().roots[screen].root;
        let min = conn.setup().min_keycode;
        let map = conn
            .get_keyboard_mapping(min, conn.setup().max_keycode - min + 1)
            .unwrap()
            .reply()
            .unwrap();
        let per = usize::from(map.keysyms_per_keycode);
        let keycode = |sym: u32| {
            let i = map.keysyms.chunks(per).position(|r| r.contains(&sym));
            u8::try_from(usize::from(min) + i.unwrap_or_else(|| panic!("no key for {sym:#x}")))
                .unwrap()
        };
        let codes: Vec<u8> = keysyms.iter().map(|s| keycode(*s)).collect();
        for c in codes.iter().filter(|_| down) {
            conn.xtest_fake_input(2, *c, 0, root, 0, 0, 0).unwrap();
        }
        for c in codes.iter().rev().filter(|_| up) {
            conn.xtest_fake_input(3, *c, 0, root, 0, 0, 0).unwrap();
        }
        conn.sync().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const ALT: u32 = 0xffe9;
const SHIFT: u32 = 0xffe1;
const CTRL: u32 = 0xffe3;
const SUPER: u32 = 0xffeb;
const CAPS: u32 = 0xffe5;
const T: u32 = 0x74;
const F7: u32 = 0xffc4;

fn keys() -> Vec<Hotkey> {
    vec![
        Hotkey::new("toggle-arrange", "Enter or leave Arrange", "Alt+Shift+T"),
        Hotkey::new("snapshot", "Select an area", "F7"),
        Hotkey::new("unbound", "No trigger", ""),
    ]
}

/// Hold-to-peek: a `hold-` hotkey reports its press once while the key is
/// held (through the server's autorepeat, which sends release + press pairs),
/// then `hold-peek:released` when it is let go. Other hotkeys report no
/// release.
#[test]
fn a_held_hotkey_reports_its_release() {
    let server = Server::start();
    let mut p = server.provider();
    let bound = p
        .register(&[
            Hotkey::new("hold-peek", "Hold to hide the translations", "Alt+Shift+P"),
            Hotkey::new("snapshot", "Select an area", "F7"),
        ])
        .unwrap();
    assert_eq!(bound[0], ("hold-peek".to_owned(), "Alt+Shift+P".to_owned()));
    const P: u32 = 0x70;
    let t = Instant::now();
    server.keys(&[ALT, SHIFT, P], true, false);
    assert_eq!(p.wait(WAIT).as_deref(), Some("hold-peek"));
    // Held for 1.5 s, past the autorepeat delay (660 ms by default):
    // nothing more, neither a release nor a second press.
    assert_eq!(p.wait(Duration::from_millis(1500)), None, "still held");
    server.keys(&[ALT, SHIFT, P], false, true);
    assert_eq!(p.wait(WAIT).as_deref(), Some("hold-peek:released"));
    eprintln!("held for {:?}", t.elapsed());
    assert_eq!(p.wait(QUIET), None, "one release");
    // A plain hotkey reports its press only.
    server.chord(&[F7]);
    assert_eq!(p.wait(WAIT).as_deref(), Some("snapshot"));
    assert_eq!(p.wait(QUIET), None, "no release for a plain hotkey");
    // Held again: pressed, then released.
    server.keys(&[ALT, SHIFT, P], true, false);
    assert_eq!(p.wait(WAIT).as_deref(), Some("hold-peek"));
    server.keys(&[ALT, SHIFT, P], false, true);
    assert_eq!(p.wait(WAIT).as_deref(), Some("hold-peek:released"));
}

#[test]
fn x11_hotkeys_on_a_nested_xvfb() {
    let server = Server::start();

    // No server on a display that is not there: unavailable, not a panic and
    // not a silent success.
    let err = X11Hotkeys::connect(Some(&absent_display())).unwrap_err();
    assert!(matches!(err, HotkeyError::Unavailable(_)), "{err:?}");

    let mut first = server.provider();
    assert_eq!(first.id(), "x11-xgrabkey");
    let bound = first.register(&keys()).unwrap();
    assert_eq!(
        bound,
        vec![
            ("toggle-arrange".to_owned(), "Alt+Shift+T".to_owned()),
            ("snapshot".to_owned(), "F7".to_owned()),
            ("unbound".to_owned(), String::new()),
        ]
    );
    assert_eq!(first.wait(QUIET), None, "nothing fires before a key");

    // The chord fires its action, once.
    server.chord(&[ALT, SHIFT, T]);
    assert_eq!(first.wait(WAIT).as_deref(), Some("toggle-arrange"));
    assert_eq!(first.wait(QUIET), None, "one press, one action");
    server.chord(&[F7]);
    assert_eq!(first.wait(WAIT).as_deref(), Some("snapshot"));

    // Caps Lock and Num Lock states do not change the grab.
    server.chord(&[CAPS]);
    server.chord(&[F7]);
    assert_eq!(
        first.wait(WAIT).as_deref(),
        Some("snapshot"),
        "caps lock on"
    );
    server.chord(&[CAPS]);

    // Other chords do not fire: wrong modifiers, extra modifiers, no key.
    server.chord(&[ALT, T]);
    server.chord(&[ALT, SHIFT, CTRL, T]);
    server.chord(&[SUPER, F7]);
    server.chord(&[T]);
    assert_eq!(first.wait(QUIET), None, "no chord but ours fires");

    // A second client asking for a held key does not lose its free keys: the
    // held one comes back keyless with the reason, the free one is grabbed.
    let mut second = server.provider();
    let bound = second
        .register(&[
            Hotkey::new("a", "free key", "Ctrl+F8"),
            Hotkey::new("b", "held key", "F7"),
            Hotkey::new("c", "free key", "Ctrl+F9"),
        ])
        .unwrap();
    assert_eq!(
        bound,
        vec![
            ("a".to_owned(), "Ctrl+F8".to_owned()),
            ("b".to_owned(), String::new()),
            ("c".to_owned(), "Ctrl+F9".to_owned()),
        ]
    );
    let held = second.held();
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].contains("F7") && held[0].contains('b'), "{held:?}");
    server.chord(&[CTRL, 0xffc5 /* F8 */]);
    assert_eq!(second.wait(WAIT).as_deref(), Some("a"));
    server.chord(&[CTRL, 0xffc6 /* F9 */]);
    assert_eq!(second.wait(WAIT).as_deref(), Some("c"));
    // The holder keeps F7: the press goes to it, not to the second client.
    server.chord(&[F7]);
    assert_eq!(first.wait(WAIT).as_deref(), Some("snapshot"));
    assert_eq!(second.wait(QUIET), None);
    // Registering again with only the held key: nothing granted, still no error.
    let bound = second
        .register(&[Hotkey::new("b", "held key", "F7")])
        .unwrap();
    assert_eq!(bound, vec![("b".to_owned(), String::new())]);
    assert_eq!(second.held().len(), 1);
    server.chord(&[CTRL, 0xffc5]);
    assert_eq!(second.wait(QUIET), None, "the old grabs were let go");

    // A trigger asked for twice in one call is refused before X is asked.
    let err = second
        .register(&[
            Hotkey::new("x", "one", "Ctrl+F9"),
            Hotkey::new("y", "two", "ctrl+f9"),
        ])
        .unwrap_err();
    assert!(matches!(err, HotkeyError::Conflict(_)), "{err:?}");
    // A bad trigger is InvalidTrigger.
    let err = second
        .register(&[Hotkey::new("z", "bad", "Ctrl+Hyper+Q")])
        .unwrap_err();
    assert!(matches!(err, HotkeyError::InvalidTrigger(_)), "{err:?}");

    // Re-registering replaces: the old keys let go.
    first.register(&[keys().remove(1)]).unwrap();
    server.chord(&[ALT, SHIFT, T]);
    assert_eq!(first.wait(QUIET), None, "toggle-arrange was let go");
    server.chord(&[F7]);
    assert_eq!(first.wait(WAIT).as_deref(), Some("snapshot"));

    // The held list is per call: a clean register empties it.
    second
        .register(&[Hotkey::new("a", "free key", "Ctrl+F8")])
        .unwrap();
    assert!(second.held().is_empty());

    // Dropping the holder lets go of the key: the second client gets it now.
    let started = Instant::now();
    drop(first);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "drop joins fast"
    );
    let bound = second
        .register(&[Hotkey::new("b", "was held", "F7")])
        .unwrap();
    assert_eq!(bound, vec![("b".to_owned(), "F7".to_owned())]);
    server.chord(&[F7]);
    assert_eq!(second.wait(WAIT).as_deref(), Some("b"));

    // A Super chord, for the Logo modifier.
    second
        .register(&[Hotkey::new("super", "Logo", "Super+F7")])
        .unwrap();
    server.chord(&[SUPER, F7]);
    assert_eq!(second.wait(WAIT).as_deref(), Some("super"));
    drop(second);
}

/// Voluntary context switches of the reader thread, from /proc: a thread that
/// polls on a timer adds one per wake-up.
fn reader_switches() -> u64 {
    let mut total = 0;
    let mut threads = 0;
    for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let comm = std::fs::read_to_string(task.path().join("comm")).unwrap_or_default();
        if comm.trim() != "iwr-x11-hotkeys" {
            continue;
        }
        threads += 1;
        let status = std::fs::read_to_string(task.path().join("status")).unwrap_or_default();
        total += status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
    }
    assert_eq!(threads, 1, "the reader thread is not there to measure");
    total
}

/// `wait` sleeps until its timeout, and the reader thread does not wake on a
/// timer: a 50 ms poll (what `global-hotkey` does) would be about 40 switches in 2 s.
#[test]
fn waiting_does_not_poll() {
    let server = Server::start();
    let mut p = server.provider();
    p.register(&keys()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let before = reader_switches();
    let started = Instant::now();
    assert_eq!(p.wait(Duration::from_secs(2)), None);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(1950),
        "returned early: {took:?}"
    );
    assert!(took < Duration::from_millis(3500), "overslept: {took:?}");
    let woke = reader_switches() - before;
    eprintln!("reader thread wake-ups in 2 s idle: {woke}");
    assert!(woke <= 2, "the reader woke {woke} times in 2 s");
}
