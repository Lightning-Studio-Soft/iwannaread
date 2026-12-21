//! Two small original games that iwannaread is tested against: a short visual
//! novel (`iwr-novel`) and a rhythm game (`iwr-rhythm`). They run wherever
//! iced runs (Linux, Windows, macOS: plain `iced::application` on winit, no
//! layer shell), know exactly what text they put on screen and where, and
//! log it with the reference English, so a test can score what iwannaread
//! read and where it drew. Game state and views live in this library so
//! tests render them headlessly with `iced_test` (`tests/ocr.rs`).
//!
//! All content (story, names, song titles, lyrics) is original, written for
//! these tests.
//!
//! # `iwr-novel`: 「灯台守の手紙」 ("The Lighthouse Keeper's Letter")
//!
//! About 30 lines a playthrough (37 in the script), a few minutes. A chapter
//! title card in large decorative type; a dialogue box with the speaker on
//! its own name plate; a typewriter reveal (`--cps`; the line's rect is
//! logged when it starts and again as `text_complete` when the last
//! character is out, which is when iwannaread should translate it once);
//! furigana over a few kanji; a three-way choice with a short branch; a
//! backlog (nine earlier lines at once); a pause menu that dims the scene;
//! English quick-menu labels (Auto, Skip, Log, Save, Load, Menu) and toasts.
//!
//! | Input | Does |
//! |---|---|
//! | left click, Enter, Space | finish the line, or the next line |
//! | ↑ ↓, 1–3, click | pick a choice |
//! | Esc, right click | pause menu (dims the screen); again to close |
//! | wheel up, `L`, "Log" | backlog; ↑ ↓ / wheel scroll, Esc or right click closes |
//! | `A`, "Auto" | auto mode (advances 1.8 s after each line) |
//! | "Skip", "Save", "Load" | skip to the next choice; one in-memory save slot |
//!
//! Novel-only flags: `--cps N` (typewriter characters per second, default
//! 30, 0 = instant), `--auto-delay MS` (default 1800), `--tour` (autoplay
//! also opens the backlog after 14 lines and the menu after 20, 3 s each).
//!
//! # `iwr-rhythm`
//!
//! Three songs of 64–66 s: 「星屑ランナウェイ」 (128 BPM), 「放課後ネオン」
//! (160 BPM, the fastest lyric changes: a line every 3 s), 「ひだまりの歌」
//! (96 BPM). A song select with titles, singers, BPM and difficulty labels
//! (かんたん / ふつう / むずかしい with levels); four lanes of falling notes;
//! the lyric sung now and the next one smaller, changing on the beat; the
//! judgement word (パーフェクト / グレート / グッド / ミス); スコア and コンボ
//! counters; a results screen with labelled stats and a rank.
//!
//! | Input | Does |
//! |---|---|
//! | D F J K, or click a lane | hit a note |
//! | ↑ ↓ / ← → / Enter, or click a card / difficulty | choose a song / difficulty / start |
//! | Esc, right click | leave the song (Esc on the song select quits) |
//!
//! Rhythm-only flags: `--song 0|1|2`, `--difficulty 0|1|2` (default 1). The
//! timing windows are ±45 / 90 / 135 ms; autoplay hits from a seeded plan
//! (about 85 % perfect, a few great, good and missed notes), so its results
//! depend only on `--seed`, never on frame timing.
//!
//! # Flags both take
//!
//! ```text
//! --autoplay           play with no input (deterministic for a seed and speed)
//! --speed X            game time multiplier (2 = twice as fast), default 1
//! --seed N             the autoplay choices and the charts, default 1
//! --quit-at-end        autoplay quits at the end card / after the last song
//! --hold MS            autoplay waits MS (game time) before it starts
//! --log FILE           JSON lines, see below
//! --truth FILE         write every text with its reference English and exit
//! --size WxH           window size in logical pixels, default 1280x800
//! --fullscreen         borderless fullscreen
//! --position X,Y       where the window opens (logical pixels); with
//!                      --fullscreen, picks the monitor to fill
//! --title T            window title (iwannaread run --window T finds it)
//! --font FILE          load a font (repeatable) and draw with it
//! --font-family NAME   the family to draw with (default: the first font's name)
//! ```
//!
//! Fonts: `--font`, else `$IWR_FONT_REGULAR`/`$IWR_FONT_BOLD` (the dev
//! shell's Noto Sans CJK, as the headless tests use), else a Japanese system
//! family: on Windows the first installed of Yu Gothic, Meiryo, MS Gothic;
//! on macOS Hiragino Sans. Naming it matters: iced's text system
//! (cosmic-text) loads the system fonts but picks the fallback for kanji
//! from the locale, so an English Windows draws them with Microsoft YaHei
//! and an English macOS with PingFang (Chinese glyph shapes), while kana go
//! to Yu Gothic / Hiragino. On Linux without a flag, fontconfig's
//! sans-serif and cosmic-text's fallback list apply (Noto Sans CJK JP when
//! installed).
//!
//! # The log (`--log FILE`)
//!
//! One JSON object per line; every one has `event` and `mono_ns` (the shared
//! latency clock, `iwr_bus::clock::monotonic_ns`: `CLOCK_MONOTONIC`, or
//! `QueryPerformanceCounter` on Windows, comparable with iwannaread's logs).
//!
//! - `text_shown`: `id`, `kind`, `text`, `speaker`, `en`, `rect`
//!   (`x`,`y`,`width`,`height` in window-logical pixels: the block the text
//!   is drawn in), `complete` (false while a line is typing out).
//! - `text_complete`: the same fields, when a typewriter line is fully out.
//! - `text_hidden`: `id`, `kind`, `text`. A text that changes or moves is
//!   hidden and shown again under the same id.
//! - `screen`: `screen` (novel: `title_card`, `dialogue`, `choice`,
//!   `backlog`, `menu`, `end_card`; rhythm: `song_select`, `play`, `results`).
//! - `input`: `kind` (`key`, `click`, `right_click`, `wheel`), `key`, `x`, `y`.
//! - `resized`, `focus`, `quit`; novel: `choice`, and `minimised` and
//!   `restored` around the 6 s the `N` key minimises the window for; rhythm: `song_start`,
//!   `judgement` (`lane`, `judgement`, `dt_ms`, `combo`, `score`), `results`.
//!
//! The truth file (`--truth FILE`) has one object per text: `game`, `id`,
//! `kind`, `text` (as on screen, without readings), `en`, and for the novel
//! `speaker`, `speaker_en` and `text_with_furigana` (`灯台(とうだい)`).
//! Log ids match truth ids for lines, choices, cards and lyrics.

pub mod common;
pub mod novel;
pub mod rhythm;
pub mod ruby;
pub mod songs;
pub mod story;

/// Run an iced application for a game: window settings, fonts, title.
/// (A macro because `iced::Application`'s program type is unnameable.)
#[macro_export]
macro_rules! launch {
    ($args:expr, $fonts:expr, $family:expr, $boot:expr, $update:expr, $view:expr, $sub:expr) => {{
        let args: &$crate::common::CommonArgs = &$args;
        let title = args.title.clone();
        let mut app = iced::application($boot, $update, $view)
            .title(move |_: &_| title.clone())
            .subscription($sub)
            .window(iced::window::Settings {
                size: iced::Size::new(args.size.0, args.size.1),
                fullscreen: args.fullscreen,
                position: args
                    .position
                    .map(|(x, y)| iced::window::Position::Specific(iced::Point::new(x, y)))
                    .unwrap_or_default(),
                ..iced::window::Settings::default()
            });
        for f in $fonts {
            app = app.font(f);
        }
        if let Some(family) = $family {
            $crate::common::set_font_family(Some(&family));
            app = app.default_font($crate::common::regular());
        }
        app.run()
    }};
}
