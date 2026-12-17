//! Rung 2 of the hotkey ladder: the xdg-desktop-portal GlobalShortcuts
//! interface (KDE, Hyprland, GNOME 48+), through `ashpd`.
//!
//! The flow, per the portal spec and xdg-desktop-portal 1.22:
//!
//! 1. Register the host app id (`org.freedesktop.host.portal.Registry.Register`)
//!    on our own D-Bus connection. The frontend refuses GlobalShortcuts to
//!    apps without an id.
//! 2. `CreateSession`, then `BindShortcuts` with each action's id,
//!    description and `preferred_trigger`. The desktop may show a confirmation
//!    dialog the first time (KDE does, for shortcuts it has not seen; it binds
//!    returning shortcuts silently).
//! 3. The `Activated` signal names the shortcut id on every press.
//!
//! [`PortalHotkeys`] runs all of that on a private thread with its own tokio
//! runtime and D-Bus connection, so it fits the synchronous [`HotkeyProvider`]
//! trait and never shares a portal connection with the capture code (each
//! connection registers its app id once).
//!
//! When the portal or the interface is missing, [`PortalHotkeys::connect`]
//! fails with [`HotkeyError::Unavailable`], and [`crate::hotkey::detect_provider`]
//! falls back to CLI verbs. COSMIC's portal lists no GlobalShortcuts
//! (`cosmic.portal`); neither does xdg-desktop-portal-wlr (sway, river) nor a
//! niri session without a GNOME backend.

use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use ashpd::desktop::Session;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures::StreamExt;
use tokio::sync::mpsc;

use crate::clock::monotonic_ns;
use crate::hotkey::{Hotkey, HotkeyError, HotkeyProvider, PortalOptions, Trigger};

const DESKTOP_DEST: &str = "org.freedesktop.portal.Desktop";
const DESKTOP_PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";

/// One press of a bound shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    /// The [`Hotkey::id`] that fired.
    pub id: String,
    /// The portal's own timestamp (ms, the compositor's input clock).
    pub portal_timestamp_ms: u64,
    /// When the signal arrived here, in ns on [`crate::clock::CLOCK_NAME`].
    pub received_ns: u64,
}

type BindReply = std_mpsc::Sender<Result<Vec<(String, String)>, HotkeyError>>;

enum Cmd {
    Bind(Vec<Hotkey>, BindReply),
    Shutdown,
}

/// Global hotkeys through the GlobalShortcuts portal.
pub struct PortalHotkeys {
    cmds: mpsc::UnboundedSender<Cmd>,
    activations: std_mpsc::Receiver<Activation>,
    version: u32,
    bind_timeout: Duration,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for PortalHotkeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortalHotkeys")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl PortalHotkeys {
    /// Connect to the portal and register the app id. Fails with
    /// [`HotkeyError::Unavailable`] when there is no portal or it lacks
    /// GlobalShortcuts, so callers can fall back to CLI verbs.
    pub fn connect(options: PortalOptions) -> Result<Self, HotkeyError> {
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (act_tx, act_rx) = std_mpsc::channel();
        let connect_timeout = options.connect_timeout;
        let bind_timeout = options.bind_timeout;
        let thread = std::thread::Builder::new()
            .name("iwr-portal-hotkeys".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = ready_tx.send(Err(HotkeyError::Backend(err.to_string())));
                        return;
                    }
                };
                rt.block_on(portal_main(options, ready_tx, cmd_rx, act_tx));
            })
            .map_err(|e| HotkeyError::Backend(e.to_string()))?;
        let version = match ready_rx.recv_timeout(connect_timeout) {
            Ok(Ok(v)) => v,
            Ok(Err(err)) => {
                let _ = thread.join();
                return Err(err);
            }
            Err(_) => {
                let _ = cmd_tx.send(Cmd::Shutdown);
                return Err(HotkeyError::Unavailable(format!(
                    "the portal did not answer within {connect_timeout:?}"
                )));
            }
        };
        Ok(Self {
            cmds: cmd_tx,
            activations: act_rx,
            version,
            bind_timeout,
            thread: Some(thread),
        })
    }

    /// The GlobalShortcuts interface version the portal reported.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The next activation, waiting up to `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Activation> {
        self.activations.recv_timeout(timeout).ok()
    }

    /// The next activation, if one is queued.
    pub fn try_recv(&self) -> Option<Activation> {
        self.activations.try_recv().ok()
    }
}

impl HotkeyProvider for PortalHotkeys {
    fn id(&self) -> &'static str {
        "portal-global-shortcuts"
    }

    /// Bind `keys` in a fresh portal session (closing the previous one). Returns each bound id with
    /// the desktop's description of its trigger (e.g. `Ctrl+Alt+Y`, or empty if
    /// the user left it unassigned). Blocks while a confirmation dialog is open,
    /// up to [`PortalOptions::bind_timeout`].
    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        // Fail fast on a bad trigger, before the user sees any dialog.
        for k in keys {
            if !k.preferred_trigger.is_empty() {
                Trigger::parse(&k.preferred_trigger)?;
            }
        }
        let (tx, rx) = std_mpsc::channel();
        self.cmds
            .send(Cmd::Bind(keys.to_vec(), tx))
            .map_err(|_| HotkeyError::Backend("portal thread has stopped".into()))?;
        rx.recv_timeout(self.bind_timeout).map_err(|_| {
            HotkeyError::Backend(format!(
                "BindShortcuts got no answer within {:?}",
                self.bind_timeout
            ))
        })?
    }

    fn poll(&mut self) -> Option<String> {
        self.try_recv().map(|a| a.id)
    }

    /// A real wait on the activation channel: the caller's thread sleeps
    /// until a shortcut fires or `timeout` passes.
    fn wait(&mut self, timeout: Duration) -> Option<String> {
        match self.activations.recv_timeout(timeout) {
            Ok(a) => Some(a.id),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            // The portal thread is gone: nothing can arrive any more. Sleep the
            // timeout anyway, so a caller looping on `wait` does not spin.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(timeout);
                None
            }
        }
    }
}

impl Drop for PortalHotkeys {
    fn drop(&mut self) {
        let _ = self.cmds.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn backend(err: impl std::fmt::Display) -> HotkeyError {
    HotkeyError::Backend(err.to_string())
}

/// Ask the portal for GlobalShortcuts' `version` property. Missing service or
/// interface means [`HotkeyError::Unavailable`].
async fn probe(conn: &zbus::Connection) -> Result<u32, HotkeyError> {
    let props = zbus::fdo::PropertiesProxy::builder(conn)
        .destination(DESKTOP_DEST)
        .and_then(|b| b.path(DESKTOP_PATH))
        .map_err(backend)?
        .build()
        .await
        .map_err(backend)?;
    let iface = zbus::names::InterfaceName::from_static_str_unchecked(IFACE);
    match props.get(iface, "version").await {
        Ok(value) => u32::try_from(value).map_err(backend),
        Err(
            zbus::fdo::Error::ServiceUnknown(m)
            | zbus::fdo::Error::NameHasNoOwner(m)
            | zbus::fdo::Error::NoReply(m)
            | zbus::fdo::Error::TimedOut(m)
            | zbus::fdo::Error::Timeout(m),
        ) => Err(HotkeyError::Unavailable(format!("no {DESKTOP_DEST}: {m}"))),
        Err(
            zbus::fdo::Error::InvalidArgs(m)
            | zbus::fdo::Error::UnknownInterface(m)
            | zbus::fdo::Error::UnknownProperty(m)
            | zbus::fdo::Error::UnknownObject(m),
        ) => Err(HotkeyError::Unavailable(format!(
            "{DESKTOP_DEST} has no {IFACE}: {m}"
        ))),
        Err(other) => Err(HotkeyError::Unavailable(format!(
            "{IFACE} probe failed: {other}"
        ))),
    }
}

async fn open_connection(options: &PortalOptions) -> Result<zbus::Connection, HotkeyError> {
    let builder = match &options.bus_address {
        Some(addr) => zbus::connection::Builder::address(addr.as_str()),
        None => zbus::connection::Builder::session(),
    }
    .map_err(|e| HotkeyError::Unavailable(format!("no session bus: {e}")))?;
    builder
        .build()
        .await
        .map_err(|e| HotkeyError::Unavailable(format!("no session bus: {e}")))
}

async fn portal_main(
    options: PortalOptions,
    ready: std_mpsc::Sender<Result<u32, HotkeyError>>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    activations: std_mpsc::Sender<Activation>,
) {
    let setup = async {
        let conn = open_connection(&options).await?;
        let version = probe(&conn).await?;
        let app_id = ashpd::AppID::try_from(options.app_id.as_str())
            .map_err(|e| HotkeyError::Backend(format!("app id {:?}: {e}", options.app_id)))?;
        ashpd::register_host_app_with_connection(conn.clone(), app_id)
            .await
            .map_err(|e| {
                HotkeyError::Backend(format!(
                    "could not register app id {:?} (is {0}.desktop installed?): {e}",
                    options.app_id
                ))
            })?;
        let portal = GlobalShortcuts::with_connection(conn)
            .await
            .map_err(backend)?;
        // Subscribe before binding so no press is missed.
        let activated = portal.receive_activated().await.map_err(backend)?;
        let deactivated = portal.receive_deactivated().await.map_err(backend)?;
        Ok::<_, HotkeyError>((version, portal, activated, deactivated))
    };
    let (version, portal, activated, deactivated) = match setup.await {
        Ok(v) => v,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    tracing::info!(version, app_id = %options.app_id, "GlobalShortcuts portal connected");
    if ready.send(Ok(version)).is_err() {
        return;
    }
    let mut activated = std::pin::pin!(activated);
    let mut deactivated = std::pin::pin!(deactivated);
    let mut session: Option<Session<GlobalShortcuts>> = None;
    loop {
        tokio::select! {
            cmd = cmds.recv() => match cmd {
                None | Some(Cmd::Shutdown) => break,
                Some(Cmd::Bind(keys, reply)) => {
                    let result = bind(&portal, &mut session, &keys).await;
                    let _ = reply.send(result);
                }
            },
            Some(a) = activated.next() => {
                let event = Activation {
                    id: a.shortcut_id().to_owned(),
                    portal_timestamp_ms: u64::try_from(a.timestamp().as_millis()).unwrap_or(u64::MAX),
                    received_ns: monotonic_ns(),
                };
                tracing::debug!(id = %event.id, "shortcut activated");
                if activations.send(event).is_err() {
                    break;
                }
            }
            // Held hotkeys (hold-to-peek) also report their release.
            Some(d) = deactivated.next() => {
                if !crate::hotkey::is_hold(d.shortcut_id()) {
                    continue;
                }
                let event = Activation {
                    id: crate::hotkey::released(d.shortcut_id()),
                    portal_timestamp_ms: u64::try_from(d.timestamp().as_millis()).unwrap_or(u64::MAX),
                    received_ns: monotonic_ns(),
                };
                tracing::debug!(id = %event.id, "shortcut deactivated");
                if activations.send(event).is_err() {
                    break;
                }
            }
        }
    }
    if let Some(s) = session {
        let _ = s.close().await;
    }
}

async fn bind(
    portal: &GlobalShortcuts,
    session: &mut Option<Session<GlobalShortcuts>>,
    keys: &[Hotkey],
) -> Result<Vec<(String, String)>, HotkeyError> {
    let mut shortcuts = Vec::with_capacity(keys.len());
    for k in keys {
        let trigger = if k.preferred_trigger.is_empty() {
            None
        } else {
            Some(Trigger::parse(&k.preferred_trigger)?.to_xdg())
        };
        shortcuts
            .push(NewShortcut::new(&k.id, &k.description).preferred_trigger(trigger.as_deref()));
    }
    // One BindShortcuts per session: xdg-desktop-portal-gnome refuses a second
    // one ("Session already has bound shortcuts", globalshortcuts.c), so a
    // re-register closes the old session and binds in a fresh one. KDE binds
    // shortcuts it already knows without asking again.
    if let Some(old) = session.take() {
        let _ = old.close().await;
    }
    let s = session.insert(
        portal
            .create_session(Default::default())
            .await
            .map_err(backend)?,
    );
    let request = portal
        .bind_shortcuts(s, &shortcuts, None, Default::default())
        .await
        .map_err(backend)?;
    match request.response() {
        Ok(bound) => Ok(bound
            .shortcuts()
            .iter()
            .map(|s| (s.id().to_owned(), s.trigger_description().to_owned()))
            .collect()),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
            Err(HotkeyError::Cancelled)
        }
        Err(err) => Err(backend(err)),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A provider around a channel, as the portal's, but with no D-Bus.
    fn offline() -> (PortalHotkeys, std_mpsc::Sender<Activation>) {
        let (cmds, _) = mpsc::unbounded_channel();
        let (tx, activations) = std_mpsc::channel();
        let provider = PortalHotkeys {
            cmds,
            activations,
            version: 1,
            bind_timeout: Duration::from_secs(1),
            thread: None,
        };
        (provider, tx)
    }

    #[test]
    fn wait_wakes_on_an_activation_and_times_out_without_one() {
        let (mut p, tx) = offline();
        let t = Instant::now();
        assert_eq!(p.wait(Duration::from_millis(100)), None);
        assert!(
            t.elapsed() >= Duration::from_millis(90),
            "{:?}",
            t.elapsed()
        );
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            let _ = tx.send(Activation {
                id: "toggle".into(),
                portal_timestamp_ms: 1,
                received_ns: 2,
            });
        });
        let t = Instant::now();
        assert_eq!(p.wait(Duration::from_secs(10)).as_deref(), Some("toggle"));
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    }
}
