# Presets

ROADMAP Phase 2 "Presets": Visual novel, Game, Manga, Books & web, Learning. Code: `crates/store/src/preset.rs` (`Preset::spec`, `Preset::apply`), the setup's preset cards and Settings' Preset field (`crates/app/src/settings.rs`), the area step's suggested box (`crates/app/src/overlay/setup_flow.rs`).

## What each sets

A preset is a starting point. Picking one writes its values into the settings, and the user can change any of them after. The card in the setup and Settings' Preset field show the same description.

| Preset | Display | Read without an area | Settle / longest wait | Original shown | Note to the AI engines |
|---|---|---|---|---|---|
| Visual novel | subtitle bar | the text box (bottom 38 % of the window) | 150 ms / 1 s | no | none |
| Game | in place | the whole window | 100 ms / 0.6 s | no | none |
| Manga | in place | the whole window | 300 ms / 1.5 s | no | "a manga page: speech bubbles, captions and sound effects, often written vertically…" |
| Books & web | translated copy | the whole window | 400 ms / 2 s | no | "prose from a book or a web page, not dialogue…" |
| Learning | subtitle bar | the text box | 150 ms / 1 s | the Japanese line under each translation | none |

What these mean, and what no preset changes:
- **Furigana** are dropped before reading in every preset, because the reader can't tell them apart from the line they sit on.
- **Vertical text** is read in every preset. The reader turns any tall line itself, so no preset has a switch for it.
- **The note** goes to the online and local AI engines with every request (`ContextEngine::set_source_note`, logged as `source_note`). OPUS-MT, the built-in engine, takes no note.
- **What Learning does:** it is Visual novel with the original line shown under its translation. It does nothing else: no readings, dictionary or quiz.
- **The area step** (first run) offers the preset's region of the clicked window as its box. It is tightened to the detected text inside it when there is some.
- **Visual novel and Learning suggest reading on Enter or a click** (`Preset::suggests_read_on_presses`), as a tip under Settings' "Read the text", and only where presses can be watched (X11). They don't set it ([`read-on-press.md`](read-on-press.md)).
- An older build's `anything` still loads and acts like Game.
- Controls: `ctl setting preset visual-novel|game|manga|books|learning`. The overlay logs `{"event":"preset"}` and translating restarts.

Unit tests (`cargo test -p iwr-store preset`, 7 tests) pin every value in the table. `iwannaread` tests pin the region and the note reaching the pipeline (`the_preset_sets_the_region_read_and_the_note_for_the_ai`) and the Settings field (`a_preset_sets_its_display_and_original_and_saves_its_timing`).

## Evidence (`docs/verification/phase2/presets/`)

Load averages are in each `*-loadavg*.txt`, and they were 40–55 on a shared machine. OPUS-MT translates in every run.

| Preset | Run | Result | What it proves |
|---|---|---|---|
| Visual novel | `scripts/e2e/first-run.sh sway 300` and `x11 301` | 15/15 each | see [setup.md](setup.md): the bar on the text box |
| Game | `first-run.sh sway 302 OUT game` (iwr-novel) | 15/15, first line 39.5 s | [`sway-game-07-suggested-box.png`](../verification/phase2/presets/sway-game-07-suggested-box.png): the box offered is the whole window; [`sway-game-08-first-translation.png`](../verification/phase2/presets/sway-game-08-first-translation.png): the translation drawn in place over the text box |
| Learning | `first-run.sh sway 302 OUT learning` | 15/15, first line 38.9 s | [`sway-learning-08-first-translation.png`](../verification/phase2/presets/sway-learning-08-first-translation.png): the subtitle bar with the Japanese line under the English |
| Manga | `scripts/e2e/preset-pages.sh manga 303 OUT` | 6/6 | a synthetic page ([`manga-page.png`](../verification/phase2/presets/manga-page.png)) played as a card; `preset = "manga"` and `settle_ms = 300` saved; all 4 lines read, worst CER 0.077 (NFKC; a dropped "、" at a column's end), raw 0.154; at least 3 lines read as columns; [`manga-01-mirror.png`](../verification/phase2/presets/manga-01-mirror.png) |
| Books & web | `preset-pages.sh books 303 OUT` | 5/5 | [`books-page.png`](../verification/phase2/presets/books-page.png); `settle_ms = 400` saved; 4/4 lines read with CER 0; [`books-01-mirror.png`](../verification/phase2/presets/books-01-mirror.png): every paragraph translated in the mirror |

Build first: `cargo build --release -p iwannaread -p iwr-minigames --bins; cargo build -p iwr-wl-input`, then run the commands with `IWR_MODELS_DIR` pointing at the models.

What the page runs don't prove:
- **Through a card, the display is the mirror** for every preset. The preset's display for a PC window (in place for Manga, a copy for Books) is covered only by the unit tests, not by an e2e on a PC window showing a page.
- **The manga mirror's drawing is poor**, as `manga-01-mirror.png` shows:
  - "Who wrote it?" is clipped to its narrow column;
  - "This letter." is drawn very small;
  - "おじいさんだよ" has no translation of its own: six blocks were read but five translations came back (`manga-translations.json`), so it stays Japanese.

  The checks pass because they test what was read and saved, not how the page is drawn. Drawing translations over vertical columns is overlay work, still open.
- The bubble outlines on the synthetic page don't enclose their text. This comes from the test page, not from the app.
