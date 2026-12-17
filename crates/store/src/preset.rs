//! What each preset card sets (ROADMAP Phase 2, "Presets"; docs/phase2/presets.md).
//!
//! A preset is a starting point: picking one writes its values into the
//! settings ([`Preset::apply`]), and the user can change any of them after.
//! Only what the app really does is set here:
//!
//! - **display:** the subtitle bar, in place or a translated copy
//!   ([`DisplayMode`]); in place and copy start once an area is picked;
//! - **region:** what the subtitle bar reads when no area is picked: the
//!   dialogue box (the bottom of the window) or the whole window;
//! - **timing:** how long the text must stay still before it is read
//!   (`settle_ms`), and the longest wait (`settle_cap_ms`);
//! - **furigana:** dropped before reading, in every preset (the reader
//!   cannot keep them apart from the line they sit on);
//! - **show original:** the Japanese line under its translation;
//! - **source note:** one line for the online and local AI engines saying
//!   what kind of text this is. OPUS-MT, the built-in engine, takes no note.
//!
//! Vertical text is read in every preset: the reader turns any tall line
//! itself, so no preset switches it.

use crate::settings::{DisplayMode, Preset, Settings, ShowOriginal};

/// What the subtitle bar reads when no area is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetRegion {
    /// The bottom of the window, where visual novels keep their text box.
    Dialogue,
    /// The whole window.
    Whole,
}

/// Everything a preset sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetSpec {
    pub display: DisplayMode,
    pub region: PresetRegion,
    pub settle_ms: u32,
    pub settle_cap_ms: u32,
    pub furigana_filter: bool,
    pub show_original: ShowOriginal,
    /// Said to the AI engines with every request (`None`: nothing, the
    /// prompt is written for visual novels and games already).
    pub source_note: Option<&'static str>,
}

impl Preset {
    /// The presets the setup and Settings offer, in order. `Anything`, an
    /// older build's choice, still loads and reads like `Game`.
    pub const OFFERED: [Preset; 5] = [
        Preset::VisualNovel,
        Preset::Game,
        Preset::Manga,
        Preset::Books,
        Preset::Learning,
    ];

    /// The id in `config.toml` and `ctl setting preset ID`.
    pub fn id(self) -> &'static str {
        match self {
            Preset::VisualNovel => "visual-novel",
            Preset::Game => "game",
            Preset::Manga => "manga",
            Preset::Books => "books",
            Preset::Learning => "learning",
            Preset::Anything => "anything",
        }
    }

    /// A preset from its id or a short name (`vn`).
    pub fn parse(s: &str) -> Option<Preset> {
        Some(match s {
            "visual-novel" | "vn" | "novel" => Preset::VisualNovel,
            "game" => Preset::Game,
            "manga" | "comics" => Preset::Manga,
            "books" | "books-web" | "web" => Preset::Books,
            "learning" => Preset::Learning,
            "anything" => Preset::Anything,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::VisualNovel => "Visual novel",
            Preset::Game => "Game",
            Preset::Manga => "Manga",
            Preset::Books => "Books & web",
            Preset::Learning => "Learning",
            Preset::Anything => "Anything",
        }
    }

    /// What it does, in plain words (the setup's card and Settings).
    pub fn description(self) -> &'static str {
        match self {
            Preset::VisualNovel => {
                "Reads the text box at the bottom of the game and shows each line in a subtitle bar once it has finished typing out."
            }
            Preset::Game | Preset::Anything => {
                "Reads the whole area you pick (menus, labels, dialogue) and draws each translation over its original. Quick to follow changing screens."
            }
            Preset::Manga => {
                "Reads the whole page, vertical bubbles too, and draws each translation over its bubble. Waits a moment after a page turn."
            }
            Preset::Books => {
                "Reads the whole page and shows the translated text in its own panel, which you can put beside the page. Waits for scrolling to stop."
            }
            Preset::Learning => {
                "Like Visual novel, and shows the Japanese line under each translation so you can compare them."
            }
        }
    }

    /// Whether Settings suggests reading after Enter or a click
    /// ([`crate::settings::ReadOn::Presses`]): a visual novel's line types
    /// out, and the player presses Enter or clicks for the next one. A
    /// suggestion only, never set: it works on an X11 session alone.
    pub fn suggests_read_on_presses(self) -> bool {
        matches!(self, Preset::VisualNovel | Preset::Learning)
    }

    /// What it sets.
    pub fn spec(self) -> PresetSpec {
        let novel = PresetSpec {
            display: DisplayMode::SubtitleBar,
            region: PresetRegion::Dialogue,
            settle_ms: 150,
            settle_cap_ms: 1000,
            furigana_filter: true,
            show_original: ShowOriginal::Off,
            source_note: None,
        };
        match self {
            Preset::VisualNovel => novel,
            Preset::Game | Preset::Anything => PresetSpec {
                display: DisplayMode::InPlace,
                region: PresetRegion::Whole,
                settle_ms: 100,
                settle_cap_ms: 600,
                ..novel
            },
            Preset::Manga => PresetSpec {
                display: DisplayMode::InPlace,
                region: PresetRegion::Whole,
                settle_ms: 300,
                settle_cap_ms: 1500,
                source_note: Some(
                    "The text is from a manga page: speech bubbles, captions and sound effects, often written vertically. Each line is one bubble or caption.",
                ),
                ..novel
            },
            Preset::Books => PresetSpec {
                display: DisplayMode::Copy,
                region: PresetRegion::Whole,
                settle_ms: 400,
                settle_cap_ms: 2000,
                source_note: Some(
                    "The text is prose from a book or a web page, not dialogue: translate it as continuous text.",
                ),
                ..novel
            },
            Preset::Learning => PresetSpec {
                show_original: ShowOriginal::Below,
                ..novel
            },
        }
    }

    /// Write this preset's values into `s` (and remember the preset).
    pub fn apply(self, s: &mut Settings) {
        let p = self.spec();
        s.advanced.preset = self;
        s.mode = p.display;
        s.advanced.settle_ms = p.settle_ms;
        s.advanced.settle_cap_ms = p.settle_cap_ms;
        s.advanced.furigana_filter = p.furigana_filter;
        s.show_original = p.show_original;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(p: Preset) -> Settings {
        let mut s = Settings::default();
        p.apply(&mut s);
        s
    }

    #[test]
    fn visual_novel_reads_the_text_box_into_the_bar() {
        let s = applied(Preset::VisualNovel);
        assert_eq!(s.advanced.preset, Preset::VisualNovel);
        assert_eq!(s.mode, DisplayMode::SubtitleBar);
        assert_eq!(Preset::VisualNovel.spec().region, PresetRegion::Dialogue);
        assert_eq!(
            (s.advanced.settle_ms, s.advanced.settle_cap_ms),
            (150, 1000)
        );
        assert!(s.advanced.furigana_filter);
        assert_eq!(s.show_original, ShowOriginal::Off);
        assert_eq!(Preset::VisualNovel.spec().source_note, None);
    }

    #[test]
    fn game_reads_the_whole_area_in_place_and_quickly() {
        let s = applied(Preset::Game);
        assert_eq!(s.mode, DisplayMode::InPlace);
        assert_eq!(Preset::Game.spec().region, PresetRegion::Whole);
        assert_eq!((s.advanced.settle_ms, s.advanced.settle_cap_ms), (100, 600));
        assert_eq!(s.show_original, ShowOriginal::Off);
        assert_eq!(Preset::Game.spec().source_note, None);
    }

    #[test]
    fn manga_reads_the_page_in_place_and_says_so_to_the_ai() {
        let s = applied(Preset::Manga);
        assert_eq!(s.mode, DisplayMode::InPlace);
        assert_eq!(Preset::Manga.spec().region, PresetRegion::Whole);
        assert_eq!(
            (s.advanced.settle_ms, s.advanced.settle_cap_ms),
            (300, 1500)
        );
        assert!(s.advanced.furigana_filter);
        assert!(
            Preset::Manga
                .spec()
                .source_note
                .is_some_and(|n| n.contains("manga"))
        );
    }

    #[test]
    fn books_read_the_page_into_a_copy_and_wait_for_scrolling() {
        let s = applied(Preset::Books);
        assert_eq!(s.mode, DisplayMode::Copy);
        assert_eq!(Preset::Books.spec().region, PresetRegion::Whole);
        assert_eq!(
            (s.advanced.settle_ms, s.advanced.settle_cap_ms),
            (400, 2000)
        );
        assert!(
            Preset::Books
                .spec()
                .source_note
                .is_some_and(|n| n.contains("prose"))
        );
    }

    #[test]
    fn learning_is_visual_novel_with_the_original_below() {
        let s = applied(Preset::Learning);
        let vn = applied(Preset::VisualNovel);
        assert_eq!(s.show_original, ShowOriginal::Below);
        assert_eq!(s.mode, vn.mode);
        assert_eq!(s.advanced.settle_ms, vn.advanced.settle_ms);
        assert_eq!(Preset::Learning.spec().region, PresetRegion::Dialogue);
        assert_eq!(s.advanced.preset, Preset::Learning);
    }

    #[test]
    fn every_offered_preset_round_trips_its_id_and_through_the_file() {
        for p in Preset::OFFERED {
            assert_eq!(Preset::parse(p.id()), Some(p));
            assert!(!p.description().is_empty());
            let s = applied(p);
            let back: Settings = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
            assert_eq!(back.advanced.preset, p);
        }
        // An older build's "anything" still loads and reads like Game.
        assert_eq!(Preset::Anything.spec(), Preset::Game.spec());
    }

    #[test]
    fn a_preset_changes_only_what_it_says() {
        let mut s = Settings {
            target_language: "de".into(),
            text_size: 30.0,
            ..Settings::default()
        };
        s.advanced.ocr_threads = 2;
        Preset::Manga.apply(&mut s);
        assert_eq!(s.target_language, "de");
        assert_eq!(s.text_size, 30.0);
        assert_eq!(s.advanced.ocr_threads, 2);
    }
}
