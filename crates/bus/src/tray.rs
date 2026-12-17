//! The tray item: one of the routes into Arrange (design report, "Every input
//! device gets a route into Arrange").
//!
//! A StatusNotifierItem (KDE/freedesktop SNI) with a `com.canonical.dbusmenu`
//! menu, through the `ksni` crate. Hosts: Plasma's system tray, waybar,
//! the GNOME AppIndicator extension, COSMIC's applet, and others that run a
//! `org.kde.StatusNotifierWatcher`.
//!
//! Left click (`Activate`) and each menu item are delivered to a callback the
//! app supplies, as [`TrayAction`]s; the app maps them onto its own messages
//! (`Activate` and `Arrange` both mean "enter Arrange").
//!
//! The tray runs on its own thread with a single-threaded tokio runtime, and
//! connects to the session bus named by `DBUS_SESSION_BUS_ADDRESS` (ksni has no
//! other way to choose a bus).

use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use ksni::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};

/// What the user did with the tray item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Primary click on the icon.
    Activate,
    /// Menu: "Arrange".
    Arrange,
    /// Menu: "Settings".
    Settings,
    /// Menu: "Pause" (a checkbox); `paused` is its new state.
    Pause { paused: bool },
    /// Menu: "Quit".
    Quit,
}

/// How the item presents itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayOptions {
    /// SNI `Id`: stable, unique to the app.
    pub id: String,
    /// SNI `Title` and tooltip title.
    pub title: String,
    /// Initial state of the "Pause" checkbox.
    pub paused: bool,
}

impl Default for TrayOptions {
    fn default() -> Self {
        Self {
            id: "iwannaread".into(),
            title: "iwannaread".into(),
            paused: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TrayError {
    #[error("tray item could not start: {0}")]
    Start(String),
    #[error("tray item did not start within {0:?}")]
    Timeout(Duration),
}

type Callback = Arc<dyn Fn(TrayAction) + Send + Sync>;

struct IwrTray {
    options: TrayOptions,
    paused: bool,
    on_action: Callback,
}

impl IwrTray {
    fn fire(&self, action: TrayAction) {
        (self.on_action)(action);
    }
}

impl ksni::Tray for IwrTray {
    fn id(&self) -> String {
        self.options.id.clone()
    }

    fn title(&self) -> String {
        self.options.title.clone()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48, 64]
            .into_iter()
            .map(|s| icon(s, self.paused))
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.options.title.clone(),
            description: if self.paused { "Paused" } else { "Translating" }.into(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.fire(TrayAction::Activate);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Arrange".into(),
                activate: Box::new(|t: &mut Self| t.fire(TrayAction::Arrange)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings".into(),
                activate: Box::new(|t: &mut Self| t.fire(TrayAction::Settings)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Pause".into(),
                checked: self.paused,
                activate: Box::new(|t: &mut Self| {
                    t.paused = !t.paused;
                    t.fire(TrayAction::Pause { paused: t.paused });
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|t: &mut Self| t.fire(TrayAction::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// The icon at `size` px: a rounded blue tile with three white "text lines"
/// (grey when paused). ARGB32, network byte order, as SNI wants.
pub fn icon(size: i32, paused: bool) -> ksni::Icon {
    let n = size.max(1);
    let s = n as f32;
    let (r, g, b) = if paused {
        (110, 110, 120)
    } else {
        (37, 99, 235)
    };
    let radius = s * 0.22;
    let mut data = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance outside the rounded rectangle (negative inside).
            let qx = (fx - s / 2.0).abs() - (s / 2.0 - radius);
            let qy = (fy - s / 2.0).abs() - (s / 2.0 - radius);
            let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            // Three horizontal bars of decreasing length.
            let bar = [(0.30, 0.78), (0.47, 0.78), (0.64, 0.58)]
                .iter()
                .any(|&(top, right)| {
                    fy >= s * top
                        && fy < s * top + (s * 0.09).max(1.0)
                        && fx >= s * 0.22
                        && fx < s * right
                });
            let (pr, pg, pb) = if bar { (255, 255, 255) } else { (r, g, b) };
            data.extend_from_slice(&[(alpha * 255.0).round() as u8, pr, pg, pb]);
        }
    }
    ksni::Icon {
        width: n,
        height: n,
        data,
    }
}

enum Ctl {
    SetPaused(bool),
    Shutdown,
}

/// A running tray item. Dropping it removes the item.
pub struct TrayIcon {
    ctl: tokio::sync::mpsc::UnboundedSender<Ctl>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for TrayIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayIcon").finish_non_exhaustive()
    }
}

impl TrayIcon {
    /// Register the item with the StatusNotifierWatcher on the session bus.
    /// `on_action` runs on the tray thread; keep it short (send to a channel).
    ///
    /// Fails if there is no session bus or no watcher; a desktop without a
    /// tray host simply has no tray route into Arrange.
    pub fn spawn(
        options: TrayOptions,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, TrayError> {
        const START_TIMEOUT: Duration = Duration::from_secs(10);
        let (ready_tx, ready_rx) = std_mpsc::channel::<Result<(), String>>();
        let (ctl_tx, mut ctl_rx) = tokio::sync::mpsc::unbounded_channel();
        let tray = IwrTray {
            paused: options.paused,
            options,
            on_action: Arc::new(on_action),
        };
        let thread = std::thread::Builder::new()
            .name("iwr-tray".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                rt.block_on(async move {
                    let handle = match tray.spawn().await {
                        Ok(h) => h,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(()));
                    while let Some(msg) = ctl_rx.recv().await {
                        match msg {
                            Ctl::SetPaused(p) => {
                                handle.update(|t| t.paused = p).await;
                            }
                            Ctl::Shutdown => break,
                        }
                    }
                    handle.shutdown().await;
                });
            })
            .map_err(|e| TrayError::Start(e.to_string()))?;
        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(())) => Ok(Self {
                ctl: ctl_tx,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(TrayError::Start(e))
            }
            Err(_) => Err(TrayError::Timeout(START_TIMEOUT)),
        }
    }

    /// Reflect a pause that came from elsewhere (hotkey, CLI) in the checkbox.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.ctl.send(Ctl::SetPaused(paused));
    }

    /// A handle for [`TrayIcon::set_paused`] that another thread can keep
    /// (the overlay's). It does not keep the item alive: once the icon is
    /// dropped, its calls do nothing.
    pub fn pause_handle(&self) -> TrayPause {
        TrayPause {
            ctl: self.ctl.clone(),
        }
    }
}

/// Sets the tray's "Pause" checkbox and icon from elsewhere
/// ([`TrayIcon::pause_handle`]).
#[derive(Clone)]
pub struct TrayPause {
    ctl: tokio::sync::mpsc::UnboundedSender<Ctl>,
}

impl std::fmt::Debug for TrayPause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrayPause").finish_non_exhaustive()
    }
}

impl TrayPause {
    /// Show the tray as paused or translating.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.ctl.send(Ctl::SetPaused(paused));
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_argb32_with_a_transparent_corner_and_opaque_centre() {
        let i = icon(32, false);
        assert_eq!(i.data.len(), 32 * 32 * 4);
        let px = |x: usize, y: usize| &i.data[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(px(0, 0)[0], 0, "corner is transparent");
        assert_eq!(px(16, 4), &[255, 37, 99, 235], "tile is opaque blue");
        assert_eq!(px(12, 10), &[255, 255, 255, 255], "first text bar is white");
        let grey = icon(32, true);
        assert_eq!(
            &grey.data[(4 * 32 + 16) * 4..(4 * 32 + 16) * 4 + 4],
            &[255, 110, 110, 120]
        );
    }
}
