//! The GlobalShortcuts provider on a private session bus.
//!
//! - No portal at all, and a portal without GlobalShortcuts (COSMIC, wlr):
//!   `detect_provider` falls back to CLI verbs.
//! - A mock portal that speaks the spec'd protocol (Registry.Register,
//!   CreateSession, BindShortcuts with Request/Response, the Activated signal):
//!   the full client flow, without a desktop. The real thing is verified on KDE
//!   by `scripts/e2e/bus-portal-hotkeys-kde.sh`.
#![cfg(target_os = "linux")]
// Helpers outside #[test] fns unwrap too; clippy.toml only exempts test fns.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iwr_bus::hotkey::{Hotkey, HotkeyError, HotkeyProvider, PortalOptions, Rung, detect_provider};
use iwr_bus::portal::PortalHotkeys;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const DESKTOP: &str = "/org/freedesktop/portal/desktop";

fn options(bus: &common::PrivateBus) -> PortalOptions {
    let mut o = PortalOptions::new("io.github.iwannaread.Test");
    o.bus_address = Some(bus.address.clone());
    o.connect_timeout = Duration::from_secs(5);
    o.bind_timeout = Duration::from_secs(5);
    o
}

fn keys() -> Vec<Hotkey> {
    vec![
        Hotkey::new("toggle-arrange", "Enter or leave Arrange", "Ctrl+Alt+Y"),
        Hotkey::new("reread", "Read the text again", "Ctrl+Alt+Shift+R"),
    ]
}

#[derive(Default)]
struct MockState {
    registered: Vec<String>,
    sessions: Vec<String>,
    binds: Vec<Vec<(String, String, Option<String>)>>,
    /// Sessions that already had BindShortcuts (GNOME refuses a second one).
    bound_sessions: Vec<String>,
    closed: Vec<String>,
    last_sender: String,
}

#[derive(Clone)]
struct Registry(Arc<Mutex<MockState>>);

#[zbus::interface(name = "org.freedesktop.host.portal.Registry")]
impl Registry {
    async fn register(&self, app_id: String, _options: HashMap<String, OwnedValue>) {
        self.0.lock().unwrap().registered.push(app_id);
    }
}

#[derive(Clone)]
struct Shortcuts {
    state: Arc<Mutex<MockState>>,
    cancel: bool,
}

struct MockSession {
    state: Arc<Mutex<MockState>>,
    path: String,
}

#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl MockSession {
    async fn close(&self) {
        self.state.lock().unwrap().closed.push(self.path.clone());
    }
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        1
    }
}

fn munged(header: &zbus::message::Header<'_>) -> (String, String) {
    let sender = header.sender().unwrap().to_string();
    let munged = sender.trim_start_matches(':').replace('.', "_");
    (sender, munged)
}

fn token(options: &HashMap<String, OwnedValue>, key: &str) -> String {
    String::try_from(options[key].try_clone().unwrap()).unwrap()
}

/// Emit Request.Response shortly after the method returned, like a real portal.
fn respond(
    conn: &zbus::Connection,
    sender: String,
    path: String,
    code: u32,
    results: HashMap<String, OwnedValue>,
) {
    let conn = conn.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        conn.emit_signal(
            Some(sender.as_str()),
            path.as_str(),
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .await
        .unwrap();
    });
}

#[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
impl Shortcuts {
    #[zbus(property, name = "version")]
    async fn version(&self) -> u32 {
        2
    }

    async fn create_session(
        &self,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let (sender, munged) = munged(&header);
        let request = format!(
            "{DESKTOP}/request/{munged}/{}",
            token(&options, "handle_token")
        );
        let session = format!(
            "{DESKTOP}/session/{munged}/{}",
            token(&options, "session_handle_token")
        );
        conn.object_server()
            .at(
                session.as_str(),
                MockSession {
                    state: self.state.clone(),
                    path: session.clone(),
                },
            )
            .await?;
        {
            let mut s = self.state.lock().unwrap();
            s.sessions.push(session.clone());
            s.last_sender = sender.clone();
        }
        let mut results = HashMap::new();
        results.insert(
            "session_handle".to_owned(),
            OwnedValue::try_from(Value::from(session)).unwrap(),
        );
        respond(conn, sender, request.clone(), 0, results);
        Ok(OwnedObjectPath::try_from(request).unwrap())
    }

    async fn bind_shortcuts(
        &self,
        session_handle: OwnedObjectPath,
        shortcuts: Vec<(String, HashMap<String, OwnedValue>)>,
        _parent_window: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        let (sender, munged) = munged(&header);
        let request = format!(
            "{DESKTOP}/request/{munged}/{}",
            token(&options, "handle_token")
        );
        // Like xdg-desktop-portal-gnome: one BindShortcuts per session.
        {
            let mut s = self.state.lock().unwrap();
            if s.bound_sessions
                .iter()
                .any(|b| b == session_handle.as_str())
            {
                respond(conn, sender, request.clone(), 2, HashMap::new());
                return Ok(OwnedObjectPath::try_from(request).unwrap());
            }
            s.bound_sessions.push(session_handle.to_string());
        }
        let mut seen = Vec::new();
        let mut bound: Vec<(String, HashMap<String, Value<'static>>)> = Vec::new();
        for (id, info) in shortcuts {
            let desc = String::try_from(info["description"].try_clone().unwrap()).unwrap();
            let trigger = info
                .get("preferred_trigger")
                .map(|t| String::try_from(t.try_clone().unwrap()).unwrap());
            // A desktop renders the trigger its own way, e.g. "Ctrl+Alt+Y".
            let rendered = trigger
                .clone()
                .unwrap_or_default()
                .split('+')
                .map(|p| {
                    let mut c = p.chars();
                    match c.next() {
                        Some(f) => f
                            .to_uppercase()
                            .chain(c.flat_map(|x| x.to_lowercase()))
                            .collect::<String>(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join("+");
            let mut d = HashMap::new();
            d.insert("description".to_owned(), Value::from(desc.clone()));
            d.insert("trigger_description".to_owned(), Value::from(rendered));
            bound.push((id.clone(), d));
            seen.push((id, desc, trigger));
        }
        self.state.lock().unwrap().binds.push(seen);
        let mut results = HashMap::new();
        if !self.cancel {
            results.insert(
                "shortcuts".to_owned(),
                OwnedValue::try_from(Value::from(bound)).unwrap(),
            );
        }
        respond(
            conn,
            sender,
            request.clone(),
            if self.cancel { 1 } else { 0 },
            results,
        );
        Ok(OwnedObjectPath::try_from(request).unwrap())
    }

    #[zbus(signal)]
    async fn activated(
        emitter: &SignalEmitter<'_>,
        session_handle: ObjectPath<'_>,
        shortcut_id: &str,
        timestamp: u64,
        options: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<()>;
}

async fn mock_portal(
    bus: &common::PrivateBus,
    global_shortcuts: Option<bool>,
) -> (zbus::Connection, Arc<Mutex<MockState>>) {
    let state = Arc::new(Mutex::new(MockState::default()));
    let mut builder = zbus::connection::Builder::address(bus.address.as_str())
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .serve_at(DESKTOP, Registry(state.clone()))
        .unwrap();
    if let Some(cancel) = global_shortcuts {
        builder = builder
            .serve_at(
                DESKTOP,
                Shortcuts {
                    state: state.clone(),
                    cancel,
                },
            )
            .unwrap();
    }
    (builder.build().await.unwrap(), state)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_portal_falls_back_to_cli_verbs() {
    let bus = common::PrivateBus::start();
    let opts = options(&bus);
    let detected = tokio::task::spawn_blocking(move || detect_provider(&opts))
        .await
        .unwrap();
    assert_eq!(detected.rung, Rung::CliVerbs, "{detected:?}");
    assert_eq!(detected.provider.id(), "cli-verbs");
    assert!(
        detected
            .reason
            .contains("no org.freedesktop.portal.Desktop"),
        "{}",
        detected.reason
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn portal_without_global_shortcuts_falls_back_to_cli_verbs() {
    let bus = common::PrivateBus::start();
    let (_conn, _state) = mock_portal(&bus, None).await;
    let opts = options(&bus);
    let detected = tokio::task::spawn_blocking(move || detect_provider(&opts))
        .await
        .unwrap();
    assert_eq!(detected.rung, Rung::CliVerbs, "{detected:?}");
    assert!(
        detected
            .reason
            .contains("has no org.freedesktop.portal.GlobalShortcuts"),
        "{}",
        detected.reason
    );
    // And the fallback works as before.
    let mut p = detected.provider;
    assert_eq!(
        p.register(&keys()).unwrap()[0],
        (
            "toggle-arrange".to_owned(),
            "iwannaread ctl toggle-arrange".to_owned()
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_flow_against_a_mock_portal() {
    let mut bus = common::PrivateBus::start();
    let evidence = common::evidence_dir();
    if let Some(dir) = &evidence {
        bus.monitor_to(&dir.join("bus-portal-mock.dbus-monitor.txt"));
    }
    let (conn, state) = mock_portal(&bus, Some(false)).await;
    let opts = options(&bus);
    let (hotkeys, bound) = tokio::task::spawn_blocking(move || {
        let mut h = PortalHotkeys::connect(opts).expect("portal available");
        let bound = h.register(&keys()).expect("bound");
        (h, bound)
    })
    .await
    .unwrap();
    assert_eq!(hotkeys.version(), 2);
    assert_eq!(
        bound,
        vec![
            ("toggle-arrange".to_owned(), "Ctrl+Alt+Y".to_owned()),
            ("reread".to_owned(), "Ctrl+Alt+Shift+R".to_owned()),
        ]
    );
    let (session, sender) = {
        let s = state.lock().unwrap();
        assert_eq!(s.registered, ["io.github.iwannaread.Test"]);
        assert_eq!(s.sessions.len(), 1);
        // preferred_trigger went out in the XDG shortcuts syntax.
        assert_eq!(
            s.binds[0],
            vec![
                (
                    "toggle-arrange".to_owned(),
                    "Enter or leave Arrange".to_owned(),
                    Some("CTRL+ALT+y".to_owned())
                ),
                (
                    "reread".to_owned(),
                    "Read the text again".to_owned(),
                    Some("CTRL+ALT+SHIFT+r".to_owned())
                ),
            ]
        );
        (s.sessions[0].clone(), s.last_sender.clone())
    };
    assert!(sender.starts_with(':'));

    // The desktop reports a press.
    let emitter = SignalEmitter::new(&conn, DESKTOP).unwrap();
    Shortcuts::activated(
        &emitter,
        ObjectPath::try_from(session.as_str()).unwrap(),
        "reread",
        123_456,
        HashMap::new(),
    )
    .await
    .unwrap();
    let a = tokio::task::spawn_blocking(move || {
        let a = hotkeys.recv_timeout(Duration::from_secs(5));
        (a, hotkeys)
    })
    .await
    .unwrap();
    let (activation, mut hotkeys) = a;
    let activation = activation.expect("Activated reached the provider");
    assert_eq!(activation.id, "reread");
    assert_eq!(activation.portal_timestamp_ms, 123_456);
    assert!(hotkeys.poll().is_none());

    // Re-registering works although the mock, like GNOME, refuses a second
    // BindShortcuts per session: the provider closes the old session and
    // binds in a new one. Dropping the provider closes that one too.
    let rebound = tokio::task::spawn_blocking(move || {
        let r = hotkeys.register(&keys()[..1]);
        drop(hotkeys);
        r
    })
    .await
    .unwrap()
    .expect("re-register in a fresh session");
    assert_eq!(
        rebound,
        vec![("toggle-arrange".to_owned(), "Ctrl+Alt+Y".to_owned())]
    );
    let (sessions, closed) = {
        let s = state.lock().unwrap();
        (s.sessions.clone(), s.closed.clone())
    };
    assert_eq!(sessions.len(), 2);
    assert_eq!(closed, sessions, "both sessions closed, in order");
    if let Some(dir) = &evidence {
        std::fs::write(
            dir.join("bus-portal-mock.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "bound": bound,
                "session": session,
                "activation": {"id": activation.id, "portal_timestamp_ms": activation.portal_timestamp_ms},
                "rebound_in_fresh_session": rebound,
                "sessions": sessions,
                "closed": closed,
            }))
            .unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_dialog_is_reported() {
    let bus = common::PrivateBus::start();
    let (_conn, _state) = mock_portal(&bus, Some(true)).await;
    let opts = options(&bus);
    let result = tokio::task::spawn_blocking(move || {
        let mut h = PortalHotkeys::connect(opts).unwrap();
        h.register(&keys())
    })
    .await
    .unwrap();
    assert_eq!(result, Err(HotkeyError::Cancelled));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_trigger_fails_before_any_dialog() {
    let bus = common::PrivateBus::start();
    let (_conn, state) = mock_portal(&bus, Some(false)).await;
    let opts = options(&bus);
    let result = tokio::task::spawn_blocking(move || {
        let mut h = PortalHotkeys::connect(opts).unwrap();
        h.register(&[Hotkey::new("x", "X", "Hyper+Q")])
    })
    .await
    .unwrap();
    assert!(
        matches!(result, Err(HotkeyError::InvalidTrigger(_))),
        "{result:?}"
    );
    assert!(state.lock().unwrap().binds.is_empty());
}
