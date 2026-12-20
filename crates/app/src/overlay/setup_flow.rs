//! The first-run setup's PC steps after its sheet ends (docs/phase2/setup.md):
//!
//! 1. **Click the game window** where the backend lists windows (X11, and
//!    compositors with ext-image-copy-capture): the picker's surfaces cover
//!    every monitor, and the click's point goes to the app
//!    ([`OverlayEvent::GameWindowAt`]), which finds the window there
//!    (`iwr_pipeline::window_at`) and reads only it. Nothing is captured
//!    before the click. Under the portal the desktop's own dialog, which
//!    lists the windows, is this step. A right click skips it.
//! 2. **The area:** once the game's window is known (`GameRect`), the
//!    picker opens with a box already drawn: the preset's region of the
//!    window (the text box at the bottom for a visual novel, else the whole
//!    window), tightened to the text boxes the detector found in it, if any.
//!    The user drags another, or keeps it with the bar's buttons.
//!
//! Also here: a preset picked in Settings or the setup ([`Overlay::preset_changed`]).

use super::*;
use crate::settings::{Mode, Source};

/// The note kept on the bar while the game's window cannot be placed.
pub(super) const UNPLACED_NOTE: &str =
    "Shown here: the desktop does not say where the game's window is";

/// The same while the game's window is off the screen.
pub(super) const AWAY_NOTE: &str = "The game's window is minimised, hidden or closed";

/// What to put back when the game's window is on screen again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Away {
    /// The area and its offset from the window's corner, and where the bar
    /// was: the bar shows alone meanwhile.
    area: Option<(Rect, Option<Point>)>,
    panel: Rect,
    auto_place: bool,
}

impl Away {
    /// The person cleared the area while the window was away.
    pub(super) fn forget_area(&mut self) {
        self.area = None;
    }

    /// The area over the window, now at `game`.
    fn area_at(&self, game: Rect) -> Option<Rect> {
        self.area.map(|(a, off)| {
            off.map_or(a, |o| {
                Rect::new(game.x + o.x, game.y + o.y, a.width, a.height)
            })
        })
    }
}

/// Where the PC steps after the sheet are.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetupStage {
    #[default]
    Off,
    /// Waiting for the click on the game's window.
    ClickWindow,
    /// Waiting for the game's window, then the picker with a suggested box.
    Area,
}

impl SetupStage {
    /// `ctl status`'s `setup_step` while the sheet is closed.
    pub(super) fn id(self) -> Option<&'static str> {
        match self {
            SetupStage::Off => None,
            SetupStage::ClickWindow => Some("window"),
            SetupStage::Area => Some("area"),
        }
    }
}

/// The hint over the screen while waiting for the click.
const CLICK_HINT: &str = "Click the game's window  ·  right-click to skip";

impl Overlay {
    /// A new preset: its display now if there is an area (else with the next
    /// one, as for a saved display), saved with its timing; translating
    /// restarts with its region, timing and note.
    pub(super) fn preset_changed(&mut self, m: Mode) -> Task<Message> {
        if m == self.form.mode {
            return Task::none();
        }
        self.form.update(SettingsMsg::Mode(m));
        let display = m.display();
        let shown = if self.area.is_some() {
            self.apply_display(display)
        } else {
            self.display = display;
            self.form.display = display;
            Task::none()
        };
        self.save_settings();
        self.log(serde_json::json!({ "event": "preset", "preset": m.preset().id() }));
        self.emit(OverlayEvent::Preset);
        Task::batch([shown, self.sync_input_region()])
    }

    /// The setup is over, its window click and area steps included (done,
    /// skipped or not possible): it never opens again by itself. Until then the
    /// saved settings say `setup_complete = false`, so quitting in between
    /// brings it back at the next start.
    pub(super) fn setup_flow_done(&mut self) {
        if self.stored.setup_complete {
            return;
        }
        self.stored.setup_complete = true;
        self.save_settings();
        self.log(serde_json::json!({ "event": "setup_complete" }));
    }

    /// Whether the setup's end asks for the click on the game window.
    pub(super) fn wants_window_click(&self) -> bool {
        self.pick_window && self.form.source == Source::Pc && self.form.capture_ask.click_window()
    }

    /// After every update: open the step the setup waits for once nothing
    /// else is on screen.
    pub(super) fn setup_flow_step(&mut self) -> Task<Message> {
        let clear = self.settings_window.is_none() && self.picker.is_none();
        match self.setup_stage {
            SetupStage::ClickWindow if clear && !self.outputs.is_empty() => {
                let open = self.open_picker();
                if let Some(p) = self.picker.as_mut() {
                    p.window_pick = true;
                }
                self.log(serde_json::json!({ "event": "setup_window_pick" }));
                open
            }
            SetupStage::Area if clear => {
                let Some(game) = self.game_rect.filter(|g| g.width > 0.0 && g.height > 0.0) else {
                    return Task::none();
                };
                self.setup_stage = SetupStage::Off;
                let suggested = self.suggested_box(game);
                let open = self.open_picker();
                if let Some(p) = self.picker.as_mut() {
                    p.selection = Some(suggested);
                }
                self.setup_area_picker = true;
                self.log(serde_json::json!({
                    "event": "setup_area", "game": game, "suggested": suggested,
                    "candidates": self.candidates.len(),
                }));
                open
            }
            _ => Task::none(),
        }
    }

    /// The game's window cannot be placed on screen (a portal pick nothing
    /// can place): nothing is drawn over it. The setup's area step is
    /// skipped, an area goes (the effective display is the subtitle bar; the
    /// chosen one stays for when the window can be placed), and the badge
    /// says why until the next line.
    ///
    /// `away`: the window is off the screen and comes back ([`Self::game_back`]),
    /// so the area is set aside, not dropped, and the bar stays where it is.
    pub(super) fn game_unplaced(&mut self, message: String, away: bool) -> Task<Message> {
        // Said again while away: what was set aside stays.
        self.away = away.then(|| {
            self.away.unwrap_or(Away {
                area: self.area.map(|a| (a, self.area_offset)),
                panel: self.panel,
                auto_place: self.auto_place,
            })
        });
        let skipped = self.setup_stage == SetupStage::Area;
        if skipped {
            self.setup_stage = SetupStage::Off;
            self.setup_flow_done();
        }
        let had_area = self.area.take().is_some();
        self.log(serde_json::json!({
            "event": "game_unplaced", "setup_area_skipped": skipped,
            "area_dropped": had_area && !away, "away": away,
        }));
        self.unplaced = Some(message.clone());
        self.badge = Some(message);
        self.game_rect = None;
        self.area_offset = None;
        self.source_rect = None;
        self.blocks.clear();
        self.frame = None;
        let close = self.close_picker();
        if had_area || !away {
            self.auto_place = true;
            self.place_subtitle(self.output_rect());
        }
        self.emit_area();
        Task::batch([close, self.sync_input_region()])
    }

    /// The game's window is on screen again, at `game`: the area goes back
    /// over it, and the bar where it was.
    pub(super) fn game_back(&mut self, game: Rect) {
        let Some(away) = self.away.take() else {
            return;
        };
        // An area set meanwhile (ctl) is newer.
        let area = away.area_at(game).filter(|_| self.area.is_none());
        self.log(serde_json::json!({ "event": "game_back", "area": area }));
        if let Some(a) = area {
            self.area = Some(a);
            self.source_rect = Some(a);
            self.remember_area_offset();
            self.panel = away.panel;
            self.auto_place = away.auto_place;
            self.emit_area();
        }
    }

    /// While the game's window cannot be placed, a short note stays on the
    /// bar (or the copy), after the badge with the whole message is gone with
    /// the next line.
    pub(super) fn unplaced_note(&self) -> Option<&'static str> {
        let m = self.unplaced.as_ref()?;
        (self.badge.as_ref() != Some(m)).then_some(self.unplaced_words())
    }

    pub(super) fn unplaced_words(&self) -> &'static str {
        if self.away.is_some() {
            AWAY_NOTE
        } else {
            UNPLACED_NOTE
        }
    }

    /// The bar's "Translated copy" (or `ctl mirror-unplaced`) while the
    /// game's window cannot be placed: the pipeline sends the frame as a
    /// capture card's, and the copy shows it translated.
    pub(super) fn mirror_unplaced(&mut self) -> Task<Message> {
        if self.unplaced.is_none() || self.away.is_some() || self.external.is_some() {
            return Task::none();
        }
        self.log(serde_json::json!({ "event": "mirror_unplaced" }));
        self.display = Display::Copy;
        self.emit(OverlayEvent::MirrorUnplaced);
        Task::none()
    }

    /// The box the area step offers in `game` (global logical): the preset's
    /// region, tightened to the detected text boxes inside it, if any.
    pub(super) fn suggested_box(&self, game: Rect) -> Rect {
        suggested_box(
            game,
            self.form.mode.preset().spec().region,
            &self.candidates,
        )
    }

    /// The click on the game's window (or a right click: skipped).
    pub(super) fn window_pick_pointer(&mut self, ev: PointerEv) -> Task<Message> {
        match ev {
            PointerEv::Released => {
                let at = self.picker.as_ref().map(|p| p.cursor).unwrap_or_default();
                self.log(
                    serde_json::json!({ "event": "setup_window_click", "x": at.x, "y": at.y }),
                );
                self.emit(OverlayEvent::GameWindowAt { x: at.x, y: at.y });
            }
            PointerEv::Secondary => {
                self.log(serde_json::json!({ "event": "setup_window_skip" }));
                self.setup_flow_done();
            }
            _ => return Task::none(),
        }
        self.setup_stage = SetupStage::Area;
        let close = self.close_picker();
        self.start_after_setup();
        close
    }

    /// The window-click surface: the screen lightly dimmed and one hint.
    pub(super) fn window_pick_view(&self, s: &Surface) -> Element<'_, Message> {
        let c = self.theme().colors;
        let hint = container(iced::widget::text(CLICK_HINT).size(18).color(c.on_accent))
            .padding([10.0, 18.0])
            .style(move |_| {
                container::Style::default()
                    .background(c.accent)
                    .border(iced::Border::default().rounded(18.0))
            });
        container(
            container(hint)
                .center_x(Length::Fill)
                .padding(iced::Padding {
                    top: 40.0,
                    ..iced::Padding::ZERO
                }),
        )
        .width(s.size.width)
        .height(s.size.height)
        .style(|_| container::Style::default().background(Color::from_rgba(0.0, 0.0, 0.0, 0.25)))
        .into()
    }
}

/// See [`Overlay::suggested_box`]; candidates are global logical too.
pub(super) fn suggested_box(
    game: Rect,
    region: iwr_store::PresetRegion,
    candidates: &[Rect],
) -> Rect {
    let base = match region {
        iwr_store::PresetRegion::Dialogue => iwr_pipeline::Region::Dialogue,
        iwr_store::PresetRegion::Whole => iwr_pipeline::Region::Whole,
    }
    .in_window(game.width, game.height)
    .translate(game.x, game.y);
    let inside: Vec<Rect> = candidates
        .iter()
        .filter(|c| base.contains(centre(c)))
        .copied()
        .collect();
    let Some(text) = inside.iter().copied().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(
            x,
            y,
            a.right().max(b.right()) - x,
            a.bottom().max(b.bottom()) - y,
        )
    }) else {
        return base;
    };
    // A margin around the text, inside the region.
    let pad = 12.0;
    let x = (text.x - pad).max(base.x);
    let y = (text.y - pad).max(base.y);
    let r = (text.right() + pad).min(base.right());
    let b = (text.bottom() + pad).min(base.bottom());
    Rect::new(x, y, (r - x).max(1.0), (b - y).max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_store::PresetRegion;

    #[test]
    fn the_suggested_box_is_the_presets_region_of_the_window() {
        let game = Rect::new(100.0, 50.0, 1000.0, 600.0);
        let vn = suggested_box(game, PresetRegion::Dialogue, &[]);
        assert_eq!(vn.x, 100.0);
        assert_eq!(vn.width, 1000.0);
        assert!((vn.bottom() - 650.0).abs() < 0.01);
        assert!((vn.height - 600.0 * iwr_pipeline::DIALOGUE_FRACTION).abs() < 0.01);
        assert_eq!(suggested_box(game, PresetRegion::Whole, &[]), game);
    }

    #[test]
    fn an_area_set_aside_comes_back_at_its_place_in_the_moved_window() {
        let area = Rect::new(300.0, 500.0, 400.0, 60.0);
        let mut away = Away {
            area: Some((area, Some(Point::new(100.0, 420.0)))),
            panel: area,
            auto_place: false,
        };
        assert_eq!(
            away.area_at(Rect::new(200.0, 80.0, 1120.0, 732.0)),
            Some(area)
        );
        assert_eq!(
            away.area_at(Rect::new(250.0, 90.0, 1120.0, 732.0)),
            Some(Rect::new(350.0, 510.0, 400.0, 60.0))
        );
        away.area = None;
        assert_eq!(away.area_at(area), None);
    }

    #[test]
    fn detected_text_in_the_region_tightens_the_box() {
        let game = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let lines = [
            Rect::new(200.0, 450.0, 400.0, 30.0),
            Rect::new(200.0, 490.0, 300.0, 30.0),
            // Outside the dialogue region: not part of the box.
            Rect::new(10.0, 10.0, 80.0, 20.0),
        ];
        let b = suggested_box(game, PresetRegion::Dialogue, &lines);
        assert_eq!(b, Rect::new(188.0, 438.0, 424.0, 94.0));
    }
}
