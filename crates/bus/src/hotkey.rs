//! Global hotkeys behind one trait.
//!
//! The ladder from the design report:
//! 1. `RegisterHotKey` on Windows ([`crate::winhotkey::WindowsHotkeys`]) and
//!    `XGrabKey` on X11 ([`crate::x11::X11Hotkeys`]); macOS is phase 4;
//! 2. the xdg-desktop-portal GlobalShortcuts interface on KDE, Hyprland and
//!    GNOME 48+ ([`crate::portal::PortalHotkeys`], Linux, phase 1);
//! 3. CLI verbs the user binds in their compositor (COSMIC, wlroots, niri),
//!    which works today through [`crate::control`].
//!
//! [`detect_provider`] walks the ladder at startup: it uses the portal when the
//! running portal exposes GlobalShortcuts, and falls back to CLI verbs otherwise.

use std::time::Duration;

use iwr_core::NotYetImplemented;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    /// Stable action id, e.g. `toggle-arrange`.
    pub id: String,
    pub description: String,
    /// Preferred trigger in a portable syntax, e.g. `Alt+Shift+T` (see
    /// [`Trigger::parse`]). Empty for no preference.
    pub preferred_trigger: String,
}

impl Hotkey {
    pub fn new(
        id: impl Into<String>,
        description: impl Into<String>,
        preferred_trigger: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            description: description.into(),
            preferred_trigger: preferred_trigger.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HotkeyError {
    #[error(transparent)]
    NotYetImplemented(#[from] NotYetImplemented),
    #[error("trigger already taken: {0}")]
    Conflict(String),
    #[error("hotkey backend failed: {0}")]
    Backend(String),
    /// This provider cannot work here (no portal, or no GlobalShortcuts in it).
    #[error("hotkey provider unavailable: {0}")]
    Unavailable(String),
    /// The user declined the binding dialog.
    #[error("the user cancelled the shortcut binding")]
    Cancelled,
    #[error("invalid trigger {0:?}")]
    InvalidTrigger(String),
}

/// A hotkey whose id starts with this is held, not pressed: the providers
/// that can see a key let go (the portal's `Deactivated` signal, X11's
/// KeyRelease) also report its release, as [`released`] of its id.
/// Hold-to-peek is `hold-peek`.
pub const HOLD_PREFIX: &str = "hold-";

/// The id a provider reports when the held hotkey `id` is let go.
pub fn released(id: &str) -> String {
    format!("{id}:released")
}

/// Whether `id` is a held hotkey ([`HOLD_PREFIX`]).
pub fn is_hold(id: &str) -> bool {
    id.starts_with(HOLD_PREFIX)
}

pub trait HotkeyProvider: Send {
    fn id(&self) -> &'static str;

    /// Register `keys`. Returns how the user can trigger each one; for CLI verbs
    /// this is the command to bind in the compositor.
    ///
    /// May block: the portal shows a confirmation dialog the first time. Call it
    /// off the UI thread.
    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError>;

    /// The actions the last `register` left without a key because the system
    /// refused the combination (an `(action id, sentence)` pair each, for
    /// example `("snapshot", "Alt+F7 (for snapshot) is held by another
    /// program")`, or "... was refused by Windows: error 87"). The rule on
    /// every platform: a refusal of one combination (held by another program,
    /// no such key, an error answering that one request) leaves only that key
    /// unbound, and `register` still returns `Ok` for it, with an empty
    /// trigger; only a failure of the whole mechanism (no desktop, a dead
    /// connection) is an error for the whole provider. The app calls this
    /// after `register` to tell the user why. Empty by
    /// default and for providers that cannot tell (the portal's dialog keeps
    /// its own list). Per call: a clean `register` empties it.
    fn unavailable(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Return the id of a hotkey that fired since the last call, if any.
    fn poll(&mut self) -> Option<String>;

    /// Wait up to `timeout` for a hotkey to fire and return its id; `None` on
    /// timeout. A thread that does nothing else should call this in a loop
    /// (checking its stop flag between calls) instead of sleeping between
    /// [`poll`](Self::poll)s, which wakes it all the time.
    ///
    /// The default polls every 20 ms, so a provider that has a real wait
    /// (the portal's channel) should override it.
    fn wait(&mut self, timeout: Duration) -> Option<String> {
        const STEP: Duration = Duration::from_millis(20);
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(id) = self.poll() {
                return Some(id);
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            std::thread::sleep(left.min(STEP));
        }
    }
}

/// A key combination: modifiers plus one key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Trigger {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Super / Windows / Command.
    pub logo: bool,
    /// The key as an xkb keysym name: `t`, `7`, `F7`, `space`, `Escape`, ...
    pub key: String,
}

impl Trigger {
    /// Parse the portable syntax: modifiers and one key joined by `+`, case
    /// insensitive, e.g. `Ctrl+Alt+T`, `Super+F7`, `Shift+Space`.
    ///
    /// Modifiers: `Ctrl`/`Control`, `Alt`/`Option`, `Shift`,
    /// `Super`/`Logo`/`Meta`/`Win`/`Cmd`/`Command`. Keys: a letter, a digit,
    /// `F1`–`F24`, or one of `Space Escape Return Tab BackSpace Delete Insert
    /// Home End PageUp PageDown Up Down Left Right`.
    pub fn parse(text: &str) -> Result<Self, HotkeyError> {
        let bad = || HotkeyError::InvalidTrigger(text.to_owned());
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let (key, mods) = parts.split_last().ok_or_else(bad)?;
        let mut t = Trigger::default();
        for m in mods {
            let flag = match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut t.ctrl,
                "alt" | "option" => &mut t.alt,
                "shift" => &mut t.shift,
                "super" | "logo" | "meta" | "win" | "cmd" | "command" => &mut t.logo,
                _ => return Err(bad()),
            };
            if *flag {
                return Err(bad());
            }
            *flag = true;
        }
        t.key = keysym_name(key).ok_or_else(bad)?;
        Ok(t)
    }

    /// The trigger as people write it: `Ctrl+Alt+Shift+Super+T`, `Alt+F7`.
    /// Parses back to the same trigger.
    pub fn describe(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.logo, "Super+"),
        ] {
            if on {
                out.push_str(name);
            }
        }
        if self.key.chars().count() == 1 {
            out.push_str(&self.key.to_ascii_uppercase());
        } else {
            out.push_str(&self.key);
        }
        out
    }

    /// The trigger in the XDG "shortcuts" syntax that `preferred_trigger` in
    /// the GlobalShortcuts portal uses: `CTRL+ALT+SHIFT+LOGO+keysym`
    /// (xdg-desktop-portal-kde parses exactly these modifier names and an xkb
    /// keysym name, src/xdgshortcut.cpp).
    pub fn to_xdg(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "CTRL+"),
            (self.alt, "ALT+"),
            (self.shift, "SHIFT+"),
            (self.logo, "LOGO+"),
        ] {
            if on {
                out.push_str(name);
            }
        }
        out.push_str(&self.key);
        out
    }
}

/// A [`Trigger`] as Windows wants it for `RegisterHotKey`: `MOD_*` flags
/// (without `MOD_NOREPEAT`) and a virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsKey {
    /// `MOD_ALT` 1, `MOD_CONTROL` 2, `MOD_SHIFT` 4, `MOD_WIN` 8.
    pub modifiers: u32,
    /// `VK_*`: `A`–`Z` and `0`–`9` are their ASCII codes, `F1`–`F24` 0x70–0x87.
    pub vk: u32,
}

impl Trigger {
    /// The modifiers and virtual key for `RegisterHotKey`. Letters and digits
    /// are the keys that carry them on the active layout (`VK_A` is the key
    /// that types `a`), as in every Windows shortcut. Pure: it runs on any OS.
    pub fn to_windows(&self) -> Result<WindowsKey, HotkeyError> {
        let bad = || HotkeyError::InvalidTrigger(self.describe());
        let mut modifiers = 0;
        for (on, flag) in [
            (self.alt, 1),
            (self.ctrl, 2),
            (self.shift, 4),
            (self.logo, 8),
        ] {
            if on {
                modifiers |= flag;
            }
        }
        let mut chars = self.key.chars();
        let vk = match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphabetic() => c.to_ascii_uppercase() as u32,
            (Some(c), None) if c.is_ascii_digit() => c as u32,
            _ => {
                let function = self
                    .key
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<u32>().ok())
                    .filter(|n| (1..=24).contains(n));
                match (function, self.key.as_str()) {
                    (Some(n), _) => 0x70 + n - 1,
                    (_, "BackSpace") => 0x08,
                    (_, "Tab") => 0x09,
                    (_, "Return") => 0x0D,
                    (_, "Escape") => 0x1B,
                    (_, "space") => 0x20,
                    (_, "Prior") => 0x21,
                    (_, "Next") => 0x22,
                    (_, "End") => 0x23,
                    (_, "Home") => 0x24,
                    (_, "Left") => 0x25,
                    (_, "Up") => 0x26,
                    (_, "Right") => 0x27,
                    (_, "Down") => 0x28,
                    (_, "Insert") => 0x2D,
                    (_, "Delete") => 0x2E,
                    _ => return Err(bad()),
                }
            }
        };
        Ok(WindowsKey { modifiers, vk })
    }
}

/// A [`Trigger`] as Carbon's `RegisterEventHotKey` wants it on macOS:
/// modifier flags and a virtual key code (`kVK_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacKey {
    /// `cmdKey` 0x100 (the logo key), `shiftKey` 0x200, `optionKey` 0x800
    /// (Alt), `controlKey` 0x1000.
    pub modifiers: u32,
    /// `kVK_*`: the key's position on the keyboard (`kVK_ANSI_A` is the key
    /// in the place of A on a US layout), `F1` to `F20`, and the named keys.
    pub keycode: u32,
}

/// `kVK_ANSI_A` to `kVK_ANSI_Z`, in letter order.
const MAC_LETTERS: [u32; 26] = [
    0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23,
    0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
];
/// `kVK_ANSI_0` to `kVK_ANSI_9`.
const MAC_DIGITS: [u32; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
/// `kVK_F1` to `kVK_F20` (macOS has no F21 to F24).
const MAC_FUNCTION: [u32; 20] = [
    0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A,
    0x40, 0x4F, 0x50, 0x5A,
];

impl Trigger {
    /// The modifiers and key code for `RegisterEventHotKey`. Letters and
    /// digits are key positions (the US layout's), as in Carbon and most Mac
    /// shortcut tools; Ctrl is Control, Alt is Option and Super is Command.
    /// F21 to F24 do not exist on a Mac and are refused. Pure: it runs on any
    /// OS.
    pub fn to_macos(&self) -> Result<MacKey, HotkeyError> {
        let bad = || HotkeyError::InvalidTrigger(self.describe());
        let mut modifiers = 0;
        for (on, flag) in [
            (self.logo, 0x100),
            (self.shift, 0x200),
            (self.alt, 0x800),
            (self.ctrl, 0x1000),
        ] {
            if on {
                modifiers |= flag;
            }
        }
        let mut chars = self.key.chars();
        let keycode = match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_alphabetic() => {
                MAC_LETTERS[(c.to_ascii_lowercase() as u8 - b'a') as usize]
            }
            (Some(c), None) if c.is_ascii_digit() => MAC_DIGITS[(c as u8 - b'0') as usize],
            _ => {
                let function = self
                    .key
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|n| (1..=20).contains(n));
                match (function, self.key.as_str()) {
                    (Some(n), _) => MAC_FUNCTION[n - 1],
                    (_, "BackSpace") => 0x33,
                    (_, "Tab") => 0x30,
                    (_, "Return") => 0x24,
                    (_, "Escape") => 0x35,
                    (_, "space") => 0x31,
                    (_, "Prior") => 0x74,
                    (_, "Next") => 0x79,
                    (_, "End") => 0x77,
                    (_, "Home") => 0x73,
                    (_, "Left") => 0x7B,
                    (_, "Up") => 0x7E,
                    (_, "Right") => 0x7C,
                    (_, "Down") => 0x7D,
                    // The Help key sits where Insert is on a PC keyboard.
                    (_, "Insert") => 0x72,
                    (_, "Delete") => 0x75,
                    _ => return Err(bad()),
                }
            }
        };
        Ok(MacKey { modifiers, keycode })
    }
}

fn keysym_name(key: &str) -> Option<String> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(c.to_ascii_lowercase().to_string());
        }
        if c.is_ascii_digit() {
            return Some(c.to_string());
        }
        return None;
    }
    let lower = key.to_ascii_lowercase();
    if let Some(n) = lower.strip_prefix('f')
        && let Ok(n) = n.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(format!("F{n}"));
    }
    let name = match lower.as_str() {
        "space" => "space",
        "esc" | "escape" => "Escape",
        "enter" | "return" => "Return",
        "tab" => "Tab",
        "backspace" => "BackSpace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" | "page_up" | "prior" => "Prior",
        "pagedown" | "page_down" | "next" => "Next",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        _ => return None,
    };
    Some(name.to_owned())
}

/// Hotkeys as CLI verbs: nothing to register, the user binds the commands.
#[derive(Debug, Default)]
pub struct CliVerbHotkeys;

impl HotkeyProvider for CliVerbHotkeys {
    fn id(&self) -> &'static str {
        "cli-verbs"
    }

    fn register(&mut self, keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        Ok(keys
            .iter()
            .map(|k| (k.id.clone(), format!("iwannaread ctl {}", k.id)))
            .collect())
    }

    fn poll(&mut self) -> Option<String> {
        // Verbs arrive through the control socket, not here.
        None
    }

    fn wait(&mut self, timeout: Duration) -> Option<String> {
        // Nothing ever fires here: just sleep.
        std::thread::sleep(timeout);
        None
    }
}

/// Placeholder for the native providers that land in later phases.
#[derive(Debug, Default)]
pub struct StubHotkeys;

impl HotkeyProvider for StubHotkeys {
    fn id(&self) -> &'static str {
        "stub"
    }

    fn register(&mut self, _keys: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
        Err(NotYetImplemented::on_current_platform("global hotkeys").into())
    }

    fn poll(&mut self) -> Option<String> {
        None
    }

    fn wait(&mut self, timeout: Duration) -> Option<String> {
        // Nothing ever fires here: just sleep.
        std::thread::sleep(timeout);
        None
    }
}

/// The best provider available on this platform without touching D-Bus.
/// [`detect_provider`] probes the portal too.
pub fn default_provider() -> Box<dyn HotkeyProvider> {
    #[cfg(windows)]
    {
        match crate::winhotkey::WindowsHotkeys::new() {
            Ok(p) => Box::new(p),
            Err(_) => Box::new(CliVerbHotkeys),
        }
    }
    #[cfg(target_os = "macos")]
    {
        match crate::machotkey::MacHotkeys::new() {
            Ok(p) => Box::new(p),
            Err(_) => Box::new(CliVerbHotkeys),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if cfg!(target_os = "linux") {
            Box::new(CliVerbHotkeys)
        } else {
            Box::new(StubHotkeys)
        }
    }
}

/// Settings for the GlobalShortcuts portal provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalOptions {
    /// The app id to register with `org.freedesktop.host.portal.Registry`.
    /// xdg-desktop-portal refuses GlobalShortcuts to unidentified host apps
    /// ("An app id is required", global-shortcuts.c), and accepts a registered
    /// id only when `<app_id>.desktop` is installed. Inside Flatpak the
    /// sandbox's id is used and this is ignored.
    pub app_id: String,
    /// D-Bus address to use instead of the session bus (tests).
    pub bus_address: Option<String>,
    /// How long to wait for the bus and the portal's answer.
    pub connect_timeout: Duration,
    /// How long `register` waits for BindShortcuts: the first time, the
    /// desktop shows the user a confirmation dialog.
    pub bind_timeout: Duration,
}

impl PortalOptions {
    pub fn new(app_id: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            bus_address: None,
            connect_timeout: Duration::from_secs(5),
            bind_timeout: Duration::from_secs(300),
        }
    }
}

/// Which rung of the ladder [`detect_provider`] picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rung {
    Portal,
    /// `XGrabKey` on an X11 session ([`crate::x11::X11Hotkeys`], Linux). Not
    /// picked by [`detect_provider`], which does not know the session type:
    /// the app swaps it in for `CliVerbs` (`crates/app/src/shell.rs`).
    X11,
    CliVerbs,
    /// `RegisterHotKey` on Windows ([`crate::winhotkey::WindowsHotkeys`]).
    Windows,
    /// Carbon's `RegisterEventHotKey` on macOS
    /// ([`crate::machotkey::MacHotkeys`]).
    Carbon,
    Stub,
}

/// A provider plus why it was chosen.
pub struct DetectedProvider {
    pub provider: Box<dyn HotkeyProvider>,
    pub rung: Rung,
    /// Human-readable reason, for logs and the settings page.
    pub reason: String,
}

impl std::fmt::Debug for DetectedProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DetectedProvider")
            .field("provider", &self.provider.id())
            .field("rung", &self.rung)
            .field("reason", &self.reason)
            .finish()
    }
}

/// Walk the ladder: the GlobalShortcuts portal if it is there, CLI verbs
/// otherwise (Linux); `RegisterHotKey` on Windows and `RegisterEventHotKey` on
/// macOS, CLI verbs when those cannot start; the stub elsewhere. Talks to D-Bus on
/// Linux, so tests must point `options.bus_address` at a private bus.
pub fn detect_provider(options: &PortalOptions) -> DetectedProvider {
    #[cfg(target_os = "linux")]
    {
        match crate::portal::PortalHotkeys::connect(options.clone()) {
            Ok(p) => {
                let reason = format!(
                    "org.freedesktop.portal.GlobalShortcuts version {} is available",
                    p.version()
                );
                DetectedProvider {
                    provider: Box::new(p),
                    rung: Rung::Portal,
                    reason,
                }
            }
            Err(err) => DetectedProvider {
                provider: Box::new(CliVerbHotkeys),
                rung: Rung::CliVerbs,
                reason: format!("{err}; bind `iwannaread ctl <verb>` in the compositor instead"),
            },
        }
    }
    #[cfg(windows)]
    {
        let _ = options;
        match crate::winhotkey::WindowsHotkeys::new() {
            Ok(p) => DetectedProvider {
                provider: Box::new(p),
                rung: Rung::Windows,
                reason: "RegisterHotKey on a message-loop thread".into(),
            },
            Err(err) => DetectedProvider {
                provider: Box::new(CliVerbHotkeys),
                rung: Rung::CliVerbs,
                reason: format!("{err}; bind `iwannaread ctl <verb>` in a launcher instead"),
            },
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = options;
        match crate::machotkey::MacHotkeys::new() {
            Ok(p) => DetectedProvider {
                provider: Box::new(p),
                rung: Rung::Carbon,
                reason: "RegisterEventHotKey on the main thread (no permission needed)".into(),
            },
            Err(err) => DetectedProvider {
                provider: Box::new(CliVerbHotkeys),
                rung: Rung::CliVerbs,
                reason: format!("{err}; bind `iwannaread ctl <verb>` in a launcher instead"),
            },
        }
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    {
        let _ = options;
        DetectedProvider {
            provider: Box::new(StubHotkeys),
            rung: Rung::Stub,
            reason: NotYetImplemented::on_current_platform("global hotkeys").to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_verbs_map_to_ctl_commands() {
        let mut p = CliVerbHotkeys;
        let bound = p
            .register(&[Hotkey {
                id: "toggle".into(),
                description: "Switch between Reading and Arrange".into(),
                preferred_trigger: "Alt+Shift+T".into(),
            }])
            .unwrap();
        assert_eq!(
            bound,
            vec![("toggle".into(), "iwannaread ctl toggle".into())]
        );
    }

    #[test]
    fn triggers_convert_to_the_xdg_syntax() {
        let cases = [
            ("Alt+Shift+T", "ALT+SHIFT+t"),
            ("ctrl+alt+y", "CTRL+ALT+y"),
            ("Super+F7", "LOGO+F7"),
            ("Cmd+Option+7", "ALT+LOGO+7"),
            ("Control + Shift + PageDown", "CTRL+SHIFT+Next"),
            ("Esc", "Escape"),
            ("Shift+space", "SHIFT+space"),
        ];
        for (portable, xdg) in cases {
            assert_eq!(
                Trigger::parse(portable).unwrap().to_xdg(),
                xdg,
                "{portable}"
            );
        }
    }

    #[test]
    fn triggers_map_to_windows_modifiers_and_virtual_keys() {
        let cases = [
            ("Alt+Shift+T", 1 | 4, 0x54),
            ("ctrl+alt+y", 2 | 1, 0x59),
            ("Super+F7", 8, 0x76),
            ("Cmd+Option+7", 8 | 1, 0x37),
            ("Control + Shift + PageDown", 2 | 4, 0x22),
            ("Ctrl+Alt+Shift+Super+F24", 15, 0x87),
            ("F1", 0, 0x70),
            ("Esc", 0, 0x1B),
            ("Shift+space", 4, 0x20),
            ("Ctrl+Return", 2, 0x0D),
            ("Ctrl+BackSpace", 2, 0x08),
            ("Ctrl+Tab", 2, 0x09),
            ("Ctrl+Delete", 2, 0x2E),
            ("Ctrl+Insert", 2, 0x2D),
            ("Alt+Home", 1, 0x24),
            ("Alt+End", 1, 0x23),
            ("Alt+PageUp", 1, 0x21),
            ("Alt+Left", 1, 0x25),
            ("Alt+Up", 1, 0x26),
            ("Alt+Right", 1, 0x27),
            ("Alt+Down", 1, 0x28),
            ("Alt+a", 1, 0x41),
            ("Alt+Z", 1, 0x5A),
            ("Alt+0", 1, 0x30),
            ("Alt+9", 1, 0x39),
        ];
        for (text, modifiers, vk) in cases {
            let k = Trigger::parse(text).unwrap().to_windows().unwrap();
            assert_eq!((k.modifiers, k.vk), (modifiers, vk), "{text}");
        }
        let bad = Trigger {
            key: "NoSuchKey".into(),
            ..Trigger::default()
        };
        assert!(matches!(
            bad.to_windows(),
            Err(HotkeyError::InvalidTrigger(_))
        ));
    }

    #[test]
    fn triggers_map_to_carbon_modifiers_and_key_codes() {
        // cmdKey 0x100, shiftKey 0x200, optionKey 0x800, controlKey 0x1000.
        let cases = [
            ("Alt+Shift+T", 0x800 | 0x200, 0x11),
            ("ctrl+alt+y", 0x1000 | 0x800, 0x10),
            ("Super+F7", 0x100, 0x62),
            ("Cmd+Option+7", 0x100 | 0x800, 0x1A),
            ("Control + Shift + PageDown", 0x1000 | 0x200, 0x79),
            ("Ctrl+Alt+Shift+Super+F20", 0x1B00, 0x5A),
            ("F1", 0, 0x7A),
            ("Ctrl+Shift+F13", 0x1200, 0x69),
            ("Ctrl+Shift+F15", 0x1200, 0x71),
            ("Ctrl+Alt+Shift+F16", 0x1A00, 0x6A),
            ("Esc", 0, 0x35),
            ("Shift+space", 0x200, 0x31),
            ("Ctrl+Return", 0x1000, 0x24),
            ("Ctrl+BackSpace", 0x1000, 0x33),
            ("Ctrl+Tab", 0x1000, 0x30),
            ("Ctrl+Delete", 0x1000, 0x75),
            ("Ctrl+Insert", 0x1000, 0x72),
            ("Alt+Home", 0x800, 0x73),
            ("Alt+End", 0x800, 0x77),
            ("Alt+PageUp", 0x800, 0x74),
            ("Alt+Left", 0x800, 0x7B),
            ("Alt+Up", 0x800, 0x7E),
            ("Alt+Right", 0x800, 0x7C),
            ("Alt+Down", 0x800, 0x7D),
            ("Alt+a", 0x800, 0x00),
            ("Alt+Q", 0x800, 0x0C),
            ("Alt+Z", 0x800, 0x06),
            ("Alt+0", 0x800, 0x1D),
            ("Alt+5", 0x800, 0x17),
            ("Alt+9", 0x800, 0x19),
        ];
        for (text, modifiers, keycode) in cases {
            let k = Trigger::parse(text).unwrap().to_macos().unwrap();
            assert_eq!((k.modifiers, k.keycode), (modifiers, keycode), "{text}");
        }
        // Every letter and digit has its own key.
        let mut codes: Vec<u32> = ('a'..='z')
            .chain('0'..='9')
            .map(|c| {
                let t = Trigger::parse(&format!("Ctrl+{c}")).unwrap();
                t.to_macos().unwrap().keycode
            })
            .collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 36);
        for text in ["F21", "Ctrl+F24"] {
            let t = Trigger::parse(text).unwrap();
            assert!(
                matches!(t.to_macos(), Err(HotkeyError::InvalidTrigger(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn triggers_describe_themselves_and_parse_back() {
        for text in [
            "Alt+Shift+T",
            "Ctrl+Alt+Super+Shift+F7",
            "Super+7",
            "Ctrl+Next",
        ] {
            let t = Trigger::parse(text).unwrap();
            let again = t.describe();
            assert_eq!(Trigger::parse(&again).unwrap(), t, "{text} -> {again}");
        }
        let t = Trigger::parse("shift+alt+t").unwrap();
        assert_eq!(t.describe(), "Alt+Shift+T");
    }

    #[test]
    fn bad_triggers_are_rejected() {
        for bad in [
            "",
            "Ctrl+",
            "Ctrl+Ctrl+T",
            "Hyper+T",
            "Ctrl+F25",
            "Ctrl+ä",
            "Ctrl+TT",
        ] {
            assert!(
                matches!(Trigger::parse(bad), Err(HotkeyError::InvalidTrigger(_))),
                "{bad:?} parsed"
            );
        }
    }

    /// A provider that only has `poll`, as the older ones: `wait` still works.
    #[test]
    fn the_default_wait_sits_on_poll() {
        // Fires on its fifth poll. Counting polls instead of time: a busy
        // machine can oversleep a 10 ms wait by tens of milliseconds.
        struct Late(u32);
        impl HotkeyProvider for Late {
            fn id(&self) -> &'static str {
                "late"
            }
            fn register(&mut self, _: &[Hotkey]) -> Result<Vec<(String, String)>, HotkeyError> {
                Ok(Vec::new())
            }
            fn poll(&mut self) -> Option<String> {
                self.0 += 1;
                (self.0 >= 5).then(|| "toggle".to_owned())
            }
        }
        let mut p = Late(0);
        // Polls on entry and once after its only sleep, then times out.
        assert_eq!(p.wait(Duration::from_millis(10)), None, "times out first");
        assert!(p.0 <= 2, "{} polls in a 10 ms wait", p.0);
        // Keeps polling across sleeps until the provider fires, then stops.
        assert_eq!(p.wait(Duration::from_secs(5)).as_deref(), Some("toggle"));
        assert_eq!(p.0, 5);
        let mut cli = CliVerbHotkeys;
        let t = std::time::Instant::now();
        assert_eq!(cli.wait(Duration::from_millis(50)), None);
        assert!(t.elapsed() >= Duration::from_millis(45));
    }
}
