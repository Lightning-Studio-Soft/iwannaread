//! Desktop integration: the tray item and global hotkeys, two more routes
//! into Arrange (the grip pill is the first). Both only send commands to the
//! overlay through its input channel; neither can block it.
//!
//! - Tray (StatusNotifierItem; on Windows the notification area, on macOS the
//!   menu bar): click toggles Arrange; the menu has Arrange,
//!   Settings, Pause and Quit. No tray host on the desktop just means no tray.
//! - Hotkeys: the GlobalShortcuts portal where the desktop has one (KDE,
//!   GNOME); elsewhere (COSMIC, wlroots, niri) the user binds
//!   `iwannaread ctl toggle` in the compositor, which works without us. On a
//!   real X11 session with no portal, `XGrabKey` ([`with_x11_fallback`]).
//!
//! `IWR_NO_TRAY=1` / `IWR_NO_HOTKEYS=1` turn either off (tests).

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::time::Duration;

use iwr_bus::Command;
use iwr_bus::hotkey::{DetectedProvider, Hotkey, PortalOptions, detect_provider};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use iwr_bus::tray::TrayPause;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use iwr_bus::tray::{TrayAction, TrayIcon, TrayOptions};

use crate::overlay::OverlayInput;

/// The app id registered with the portal; packages install `<APP_ID>.desktop`.
pub const APP_ID: &str = "com.lightningstudiosoft.iwannaread";

/// Set when the overlay's event loop has ended: the hotkey thread stops at
/// its next wait (a send into the overlay's input channel can still succeed
/// then, as the pipeline holds the receiver's other end).
pub static OVERLAY_GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keeps the tray alive for as long as it is held.
pub struct Shell {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    tray: Option<std::sync::Arc<TrayIcon>>,
}

/// The tray's Pause checkbox, on a system with no tray: there is never one.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[derive(Debug, Clone)]
pub enum TrayPause {}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
impl TrayPause {
    pub fn set_paused(&self, _paused: bool) {
        match *self {}
    }
}

impl Shell {
    /// What keeps the tray's Pause checkbox in step with pauses from
    /// elsewhere (`ctl pause`, the phone): `None` without a tray.
    pub fn tray_pause(&self) -> Option<TrayPause> {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        return self.tray.as_ref().map(|t| t.pause_handle());
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        None
    }
}

/// What a tray action asks the overlay to do.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn tray_command(action: TrayAction) -> Command {
    match action {
        TrayAction::Activate => Command::Toggle,
        TrayAction::Arrange => Command::Arrange,
        TrayAction::Settings => Command::OpenSettings,
        TrayAction::Pause { paused } => Command::Pause { paused },
        TrayAction::Quit => Command::Quit,
    }
}

/// What a hotkey action id asks the overlay to do (`None`: not ours).
pub fn hotkey_command(id: &str) -> Option<Command> {
    match id {
        "toggle-arrange" => Some(Command::Toggle),
        "snapshot" => Some(Command::Select),
        "retranslate" => Some(Command::ReadNow),
        "hold-peek" => Some(Command::Peek { on: true }),
        "hold-peek:released" => Some(Command::Peek { on: false }),
        _ => None,
    }
}

/// The `iwannaread ctl` verb that does what a hotkey action does: what to
/// bind in a compositor that has no shortcut portal (COSMIC, sway, niri).
pub fn ctl_verb(id: &str) -> Option<&'static str> {
    match id {
        "toggle-arrange" => Some("toggle"),
        "snapshot" => Some("select"),
        "retranslate" => Some("read-now"),
        "hold-peek" => Some("peek on"),
        _ => None,
    }
}

/// Why the screen cannot be read, when macOS has not allowed it.
pub fn screen_recording_missing() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    return (!iwr_capture::screen_recording_allowed()).then_some(iwr_capture::NO_PERMISSION);
    #[cfg(not(target_os = "macos"))]
    None
}

/// Ask macOS to let iwannaread record the screen (mac.rs); nothing elsewhere.
pub fn ask_screen_recording() {
    #[cfg(target_os = "macos")]
    crate::mac::ask_screen_recording();
}

/// Read on press was turned on: ask macOS to let iwannaread see Enter in
/// another app (mac.rs); nothing elsewhere.
pub fn ask_input_monitoring() {
    #[cfg(target_os = "macos")]
    crate::mac::ask_input_monitoring();
}

fn describe(id: &str) -> &'static str {
    match id {
        "toggle-arrange" => "Move or resize the translation (Arrange)",
        "snapshot" => "Pick an area of the screen to translate",
        "retranslate" => "Read the game's text now",
        "hold-peek" => "Hold to hide the translations and see the game",
        _ => "iwannaread",
    }
}

fn off(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| v != "0")
}

/// Start the tray and the hotkeys. `hotkeys` maps action ids to triggers
/// (the saved settings); empty triggers are skipped. With `after`, the
/// hotkeys wait for it: the first-run setup is on screen, and KDE's shortcut
/// dialog opened beside it and under it, its buttons covered by the sheet
/// (Fedora 44 KDE, docs/phase2/fedora.md).
pub fn start(
    tx: mpsc::Sender<OverlayInput>,
    hotkeys: &BTreeMap<String, String>,
    after: Option<mpsc::Receiver<()>>,
) -> Shell {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let tray = if off("IWR_NO_TRAY") {
        None
    } else {
        let t = tx.clone();
        let spawned = TrayIcon::spawn(TrayOptions::default(), move |action| {
            let _ = t.send(OverlayInput::Command(tray_command(action)));
        });
        match spawned {
            Ok(icon) => {
                tracing::info!("tray item registered");
                let icon = std::sync::Arc::new(icon);
                #[cfg(target_os = "macos")]
                tray_test_hook(&icon);
                Some(icon)
            }
            Err(e) => {
                tracing::info!(%e, "no tray on this desktop");
                None
            }
        }
    };
    // Opened again from Finder, or asked to quit by macOS.
    #[cfg(target_os = "macos")]
    crate::mac::app_events(tx.clone());
    if !off("IWR_NO_HOTKEYS") {
        let keys: Vec<Hotkey> = hotkeys
            .iter()
            .filter(|(id, trigger)| !trigger.is_empty() && hotkey_command(id).is_some())
            .map(|(id, trigger)| Hotkey {
                id: id.clone(),
                description: describe(id).to_owned(),
                preferred_trigger: trigger.clone(),
            })
            .collect();
        // The portal may show a confirmation dialog: off the UI thread.
        let spawned = std::thread::Builder::new()
            .name("iwr-hotkeys".into())
            .spawn(move || {
                let Some(rx) = after else {
                    run_hotkeys(tx, keys, false);
                    return;
                };
                // No signal (the app quit during the setup): bind nothing.
                if rx.recv().is_err() {
                    return;
                }
                // Translating waits for the dialog's answer, but not forever.
                let t = tx.clone();
                let _ = std::thread::Builder::new()
                    .name("iwr-hotkeys-wait".into())
                    .spawn(move || {
                        std::thread::sleep(ANSWER_WAIT);
                        let _ = t.send(OverlayInput::HotkeysBound);
                    });
                run_hotkeys(tx, keys, true);
            });
        if let Err(e) = spawned {
            tracing::warn!(%e, "cannot start the hotkey thread");
        }
    }
    Shell {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        tray,
    }
}

/// Tests (`IWR_TRAY_TEST=FILE`, scripts/mac/run-e2e.sh): once FILE exists, log
/// where the item is in the menu bar and choose it as a click would. The menu
/// bar is the system's, and a test injects no clicks there.
#[cfg(target_os = "macos")]
fn tray_test_hook(icon: &std::sync::Arc<TrayIcon>) {
    let Some(file) = std::env::var_os("IWR_TRAY_TEST").map(std::path::PathBuf::from) else {
        return;
    };
    let icon = std::sync::Arc::downgrade(icon);
    let spawned = std::thread::Builder::new()
        .name("iwr-tray-test".into())
        .spawn(move || {
            while !file.exists() {
                std::thread::sleep(Duration::from_millis(100));
            }
            if let Some(icon) = icon.upgrade() {
                tracing::info!(rect = ?icon.icon_rect(), "tray item chosen by the test");
                icon.post_select();
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(%e, "cannot start the tray test thread");
    }
}

/// How long translating waits after the setup for the desktop's shortcut
/// dialog to be answered.
const ANSWER_WAIT: Duration = Duration::from_secs(120);

/// Is this a real X11 session, where a root-window key grab sees every key?
/// Under XWayland (`WAYLAND_DISPLAY` set) a grab sees keys only while an
/// XWayland window has focus, so those sessions keep the CLI verbs.
#[cfg(target_os = "linux")]
fn is_x11_session(d: &iwr_surface::detect::Detection) -> bool {
    d.backend == Some(iwr_surface::Backend::X11) && d.wayland_display.is_none()
}

/// The portal is the first choice; when there is none and the surface backend
/// is X11 on a real X11 session, grab the keys with `XGrabKey` instead of
/// leaving the user to bind CLI verbs.
fn with_x11_fallback(detected: DetectedProvider) -> DetectedProvider {
    #[cfg(target_os = "linux")]
    {
        use iwr_bus::hotkey::Rung;
        if detected.rung != Rung::CliVerbs || !is_x11_session(&iwr_surface::detect::detect()) {
            return detected;
        }
        match iwr_bus::x11::X11Hotkeys::connect(None) {
            Ok(p) => DetectedProvider {
                provider: Box::new(p),
                rung: Rung::X11,
                reason: format!(
                    "X11 session, no GlobalShortcuts portal ({})",
                    detected.reason
                ),
            },
            // No X server or no libxcb: the CLI verbs stay.
            Err(err) => DetectedProvider {
                reason: format!("{}; XGrabKey: {err}", detected.reason),
                ..detected
            },
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        detected
    }
}

/// The provider's `(id, sentence)` for keys another program holds, each
/// sentence followed by the `iwannaread ctl` verb that does the same.
fn held_sentences(held: Vec<(String, String)>) -> Vec<(String, String)> {
    held.into_iter()
        .map(|(id, sentence)| {
            let sentence = match ctl_verb(&id) {
                Some(verb) => format!(
                    // Plain text on screen: quotes, not Markdown backticks.
                    "{}. Or bind \"iwannaread ctl {verb}\" to a key yourself.",
                    sentence.trim_end().trim_end_matches('.')
                ),
                None => sentence,
            };
            (id, sentence)
        })
        .collect()
}

/// Bind the hotkeys, then forward them. `report`: tell the overlay once the
/// desktop has answered (registering returns when its dialog is closed).
fn run_hotkeys(tx: mpsc::Sender<OverlayInput>, keys: Vec<Hotkey>, report: bool) {
    let mut detected = with_x11_fallback(detect_provider(&PortalOptions::new(APP_ID)));
    tracing::info!(provider = detected.provider.id(), reason = %detected.reason, "hotkeys");
    let registered = detected.provider.register(&keys);
    if report {
        let _ = tx.send(OverlayInput::HotkeysBound);
    }
    // Without a shortcut portal the user binds `iwannaread ctl` commands in
    // the compositor; nothing ever arrives through the provider.
    let cli = detected.provider.id() == "cli-verbs";
    match registered {
        Ok(bound) => {
            // Keys another program holds (Windows, X11): the provider says
            // which, in a sentence, which is shown instead of the generic one.
            let held = held_sentences(detected.provider.unavailable());
            let mut keyless = Vec::new();
            for (id, how) in bound {
                let how = match ctl_verb(&id) {
                    Some(verb) if cli => format!("iwannaread ctl {verb}"),
                    _ => how,
                };
                tracing::info!(%id, %how, "hotkey");
                if let Some((_, sentence)) = held.iter().find(|(h, _)| *h == id) {
                    tracing::warn!(%id, %sentence, "hotkey taken");
                    keyless.push(id);
                } else if how.trim().is_empty() {
                    // KDE keeps a shortcut it has seen with no key when its
                    // dialog was not accepted, and never asks again (the
                    // real-card PC).
                    tracing::warn!(
                        %id,
                        "the desktop bound this shortcut to no key; set one in its shortcut settings"
                    );
                    keyless.push(id);
                }
            }
            // Settings says so, and where to set them.
            let _ = tx.send(OverlayInput::HotkeysKeyless(
                keyless,
                held.into_iter().map(|(_, s)| s).collect(),
            ));
        }
        Err(e) => {
            tracing::warn!(%e, "hotkeys unavailable");
            return;
        }
    }
    if cli {
        return;
    }
    // Block on the provider instead of polling it every 20 ms; between waits,
    // stop once the overlay is gone (its input channel closed).
    loop {
        match detected.provider.wait(Duration::from_millis(500)) {
            Some(id) => {
                if let Some(cmd) = hotkey_command(&id)
                    && tx.send(OverlayInput::Command(cmd)).is_err()
                {
                    return; // the overlay is gone
                }
            }
            None if OVERLAY_GONE.load(std::sync::atomic::Ordering::Relaxed) => return,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_and_hotkeys_map_to_overlay_commands() {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            assert_eq!(tray_command(TrayAction::Activate), Command::Toggle);
            assert_eq!(tray_command(TrayAction::Settings), Command::OpenSettings);
            assert_eq!(
                tray_command(TrayAction::Pause { paused: true }),
                Command::Pause { paused: true }
            );
        }
        assert_eq!(hotkey_command("toggle-arrange"), Some(Command::Toggle));
        assert_eq!(hotkey_command("snapshot"), Some(Command::Select));
        assert_eq!(hotkey_command("retranslate"), Some(Command::ReadNow));
        assert_eq!(ctl_verb("retranslate"), Some("read-now"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_real_x11_session_gets_key_grabs() {
        use iwr_surface::Backend;
        use iwr_surface::detect::Detection;
        let d = |backend, wayland: Option<&str>| Detection {
            backend,
            wayland_display: wayland.map(str::to_owned),
            x11_display: Some(":0".into()),
            layer_shell_version: None,
            blur: None,
            blur_unused: None,
            reason: String::new(),
        };
        assert!(is_x11_session(&d(Some(Backend::X11), None)));
        // XWayland: the backend is X11 too, but the grab would not see Wayland windows' keys.
        assert!(!is_x11_session(&d(Some(Backend::X11), Some("wayland-1"))));
        assert!(!is_x11_session(&d(
            Some(Backend::WaylandLayerShell),
            Some("wayland-1")
        )));
        assert!(!is_x11_session(&d(None, None)));
    }

    #[test]
    fn cli_verbs_name_real_ctl_commands() {
        for id in ["toggle-arrange", "snapshot", "retranslate"] {
            let verb = ctl_verb(id).unwrap();
            assert_eq!(
                crate::parse_ctl(&[verb.to_owned()]),
                hotkey_command(id),
                "{id}"
            );
        }
    }
}
