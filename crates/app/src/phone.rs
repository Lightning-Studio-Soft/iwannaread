//! The phone view: the translations served to phones and tablets on the LAN
//! (`iwr-remote`), turned on in the settings sheet. The overlay owns it and
//! publishes every line, delta and block it is given, so whatever feeds the
//! overlay (the pipeline, `ctl`) reaches the phones too.

use std::net::{Ipv4Addr, SocketAddr};

use iced::widget::image::Handle as ImageHandle;
use iwr_bus::Command;
use iwr_core::{Rect, Size};
use iwr_remote::{Block, RemoteConfig, RemoteView, Rgb, ThemeColors, Update};
use iwr_ui::Theme;

/// The QR code's module size and quiet zone, in pixels and modules.
const QR_SCALE: usize = 6;
const QR_QUIET: usize = 4;

/// What the settings sheet shows while the phone view runs.
#[derive(Debug, Clone, PartialEq)]
pub struct PhoneLink {
    /// The address to open: the first private LAN address.
    pub url: String,
    pub qr: ImageHandle,
    pub port: u16,
}

impl PhoneLink {
    /// The link to `url`, with its QR code.
    pub fn new(url: String, port: u16) -> Option<PhoneLink> {
        let qr = qr_image(&url)?;
        Some(PhoneLink { url, qr, port })
    }
}

pub struct Phone {
    view: RemoteView,
    pub link: PhoneLink,
}

impl Phone {
    /// Serve on every IPv4 interface at `port`, with a new link.
    /// `IWR_PHONE_BIND` (an `IP:PORT`, e.g. `127.0.0.1:0` in tests) replaces
    /// the address, so a test never listens on the LAN.
    pub fn start(port: u16, theme: &Theme, target_lang: &str) -> Result<Phone, String> {
        let bind = std::env::var("IWR_PHONE_BIND")
            .ok()
            .and_then(|b| b.parse::<SocketAddr>().ok())
            .unwrap_or(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)));
        let view = RemoteView::start(RemoteConfig {
            bind,
            theme: theme_colors(theme),
            target_lang: target_lang.to_owned(),
            ..RemoteConfig::default()
        })
        .map_err(|e| format!("the phone view cannot start on {bind}: {e}"))?;
        let port = view.local_addr().port();
        // Bound to this PC only, or no network: a link that works here.
        let url = if bind.ip().is_loopback() {
            view.url(bind.ip())
        } else {
            view.lan_urls()
                .into_iter()
                .next()
                .unwrap_or_else(|| view.url(Ipv4Addr::LOCALHOST.into()))
        };
        let link = PhoneLink::new(url, port).ok_or("cannot draw the QR code")?;
        Ok(Phone { view, link })
    }

    /// Hand the phones what the overlay was just told.
    pub fn publish(&self, cmd: &Command, area: Option<Rect>) {
        if let Some(u) = update_for(cmd, area) {
            self.view.publish(u);
        }
    }

    pub fn set_theme(&self, theme: &Theme) {
        self.view.set_theme(theme_colors(theme));
    }

    pub fn viewers(&self) -> usize {
        self.view.client_count()
    }

    /// Stop serving, without blocking the caller (stopping joins the server
    /// thread, up to about 2 s).
    pub fn stop(self) {
        let view = self.view;
        let _ = std::thread::Builder::new()
            .name("iwr-phone-stop".into())
            .spawn(move || view.stop());
    }
}

/// The page's colours: the app's theme.
pub fn theme_colors(theme: &Theme) -> ThemeColors {
    let rgb = |c: iced::Color| {
        let [r, g, b, _] = c.into_rgba8();
        Rgb::new(r, g, b)
    };
    let c = theme.colors;
    ThemeColors {
        name: theme.name.clone(),
        dark: theme.dark,
        background: rgb(c.background),
        surface: rgb(c.surface),
        field: rgb(c.field),
        text: rgb(c.text),
        muted: rgb(c.muted),
        border: rgb(c.border),
        accent: rgb(c.accent),
        on_accent: rgb(c.on_accent),
        plate: rgb(c.plate),
        chrome: rgb(c.chrome),
        chrome_button: rgb(c.chrome_button),
        speaker: rgb(c.speaker),
    }
}

/// The phone view's update for an overlay command, if it shows one. Area
/// blocks go relative to the area, which is the page's frame.
pub fn update_for(cmd: &Command, area: Option<Rect>) -> Option<Update> {
    Some(match cmd {
        Command::Line {
            generation,
            source,
            speaker,
        } => Update::Line {
            generation: *generation,
            source: source.clone(),
            speaker: speaker.clone(),
        },
        Command::Delta { generation, text } => Update::Delta {
            generation: *generation,
            text: text.clone(),
        },
        Command::Done { generation } => Update::Done {
            generation: *generation,
        },
        Command::Error { message } => Update::Error {
            message: message.clone(),
        },
        Command::Blocks { generation, blocks } => {
            let area = area?;
            Update::Blocks {
                generation: *generation,
                frame: Size::new(area.width, area.height),
                blocks: blocks
                    .iter()
                    .map(|b| Block {
                        rect: b.rect.translate(-area.x, -area.y),
                        source: b.source.clone(),
                        text: b.text.clone(),
                    })
                    .collect(),
            }
        }
        Command::BlockDelta {
            generation,
            index,
            text,
        } => Update::BlockDelta {
            generation: *generation,
            index: *index,
            text: text.clone(),
        },
        Command::ClearArea => Update::ClearArea,
        Command::Pause { paused } => Update::Paused { paused: *paused },
        _ => return None,
    })
}

/// The QR code as a picture: black modules on white, with a quiet zone.
fn qr_image(url: &str) -> Option<ImageHandle> {
    let m = RemoteView::qr_matrix(url).ok()?;
    let side = (m.width() + 2 * QR_QUIET) * QR_SCALE;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (mx, my) = (x / QR_SCALE, y / QR_SCALE);
            let dark = mx >= QR_QUIET && my >= QR_QUIET && m.is_dark(mx - QR_QUIET, my - QR_QUIET);
            let v = if dark { 0 } else { 255 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    Some(ImageHandle::from_rgba(side as u32, side as u32, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_bus::BlockIn;

    #[test]
    fn overlay_commands_map_onto_phone_updates() {
        let line = Command::Line {
            generation: 3,
            source: "雨だ".into(),
            speaker: Some("葵".into()),
        };
        assert_eq!(
            update_for(&line, None),
            Some(Update::Line {
                generation: 3,
                source: "雨だ".into(),
                speaker: Some("葵".into()),
            })
        );
        assert_eq!(
            update_for(&Command::Pause { paused: true }, None),
            Some(Update::Paused { paused: true })
        );
        assert_eq!(update_for(&Command::Status, None), None);
        // Blocks are relative to the area, whose size is the page's frame.
        let blocks = Command::Blocks {
            generation: 4,
            blocks: vec![BlockIn {
                rect: Rect::new(150.0, 620.0, 400.0, 40.0),
                source: "言葉".into(),
                text: "Words".into(),
                fill: None,
                color: None,
                align: iwr_bus::Align::default(),
                uniform: false,
                room: None,
                line_height: None,
                vertical: false,
            }],
        };
        assert_eq!(update_for(&blocks, None), None, "no area, no frame");
        let area = Rect::new(100.0, 600.0, 800.0, 100.0);
        match update_for(&blocks, Some(area)) {
            Some(Update::Blocks {
                generation,
                frame,
                blocks,
            }) => {
                assert_eq!(generation, 4);
                assert_eq!(frame, Size::new(800.0, 100.0));
                assert_eq!(blocks[0].rect, Rect::new(50.0, 20.0, 400.0, 40.0));
                assert_eq!(blocks[0].text, "Words");
            }
            other => panic!("{other:?}"),
        }
    }
}
