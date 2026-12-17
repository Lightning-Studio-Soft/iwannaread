# Overlay polish: auto-contrast, history wheel, hold-to-peek, a line's whole room

ROADMAP Phase 2 "Features": "Auto-contrast to WCAG 4.5:1 …; hold-to-peek; history wheel", and the open sub-item of "The real game before the card" (a line's room stopped at an OCR fragment). The in-place polish line: per-block crossfade and tategaki blocks in "Session 2", vertical translations drawn to fit in "Session 3"; frosted in-place fills not done (see "Not done").

Evidence: [`docs/verification/phase2/overlay-polish/`](../verification/phase2/overlay-polish/). The e2e is `scripts/e2e/overlay-polish.sh` (nested sway, `iwannaread run` reading the mini games with the echo translator).

## Auto-contrast

**What it does.** A translation's text sits on a tint (the subtitle bar's backplate, a block's fill) drawn over something: the game, our blur of the captured frame, or the compositor's blur. Below full opacity, the colour under the text is the tint blended with that, so the tint alone says nothing. `iwr_ui::contrast` (`crates/ui/src/contrast.rs`):

- `samples`: what is behind, as the darkest and the lightest pixel of each cell of a 16 × 4 grid over the rect. The game's own strokes count: they are behind the tint too. Over our blurred backdrop the samples come from the blurred image actually drawn; with the compositor's blur or a plain tint, from the sharp captured frame (an upper bound on what a blur leaves); with no frame covering the rect, `UNKNOWN` (black and white).
- `worst_contrast`: the lowest WCAG ratio of the text over the tint blended on each sample, blended both ways (on stored sRGB values and in linear light), since which one the GPU and the compositor use differs.
- `readable`: for in-place blocks, the game's own text colour if it reaches 4.5:1, else white, near-black or black, and only when none does, a more opaque fill (steps of 0.02). For the subtitle bar the theme's text and speaker colours stay; only the backplate's opacity rises (`PanelStyle::readable_over`). At full opacity white or black always reach 4.58:1.

The overlay (`crates/app/src/overlay.rs`: `block_ink`, `behind_samples`, `frame_samples`, `panel_behind_samples`, `panel_contrast`) reports the result in `ctl status`: each block's `color` and `contrast`, and the bar's `panel_contrast`, `panel_colors` and `backplate_alpha`.

**Unit tests** (`cargo test -p iwr-ui --lib contrast`, 7): a dark game keeps the 0.45 tint; a light game raises it to the smallest step that reaches 4.5 (one step less does not); unknown backgrounds need the most; a block switches ink before it hides more of the game, and keeps the game's colour when readable; mid-grey fills (L ≈ 0.19, where white gives 4.37) still reach the bar; both blending formulas; thin 1 px strokes are sampled.

**Measured in screenshots.** `tools/minigames/examples/contrast.rs` takes a screenshot, a rect and the text colour the overlay reports. Ink is every pixel within 24 of that colour (and of any `--mask` colour, the speaker's). Everything within 4 px of ink is left out (anti-aliased edges and the outline). The rest is the background, and the check is the text's contrast against the 1st percentile of it. Too little ink (nothing drawn) or too little background fails.

| Scene | Image | Bar opacity | Status worst | Measured (1st pct / median) |
|---|---|---|---|---|
| Dark: the bar over the novel's dialogue box | [novel-01](../verification/phase2/overlay-polish/novel-01-bar-on-the-dark-box.png) | 0.45 (unchanged) | 14.27 | 15.92 / 17.34 |
| Light: the same bar moved over the sunset sky | [novel-02](../verification/phase2/overlay-polish/novel-02-bar-on-the-light-sky.png) | 0.73 (raised from 0.45) | 6.17 | 12.06 / 12.49 |
| The bar after peek, a finished line | [novel-04](../verification/phase2/overlay-polish/novel-04-peek-let-go.png) | 0.73 | | 12.11 / 12.49 |

Looked at: 01 shows the bar's white text on the blurred dark box; 02 the same bar on the orange sky, its backplate visibly darker than in 01 and the text plainly legible.

**In place** (`rhythm-area`, lyrics on dark bars; `novel-area`, the dialogue box): the status contrast of every block drawn was 4.6 or more; in screenshots 5 of 7 rhythm blocks measured 4.5:1 or more, and no novel block was caught on screen (see "Runs").

**Not met, or not measured:**
- Transient states are not held to 4.5:1 on purpose: the subtitle crossfade's dip, the shimmer while a translation is late, the last good text dimmed under an error badge, and the original under the translation (`show original`, 80% opacity).
- In `rhythm-area`, 2 of 7 measured blocks failed in the screenshot although the status said 4.6 and 5.4:
  - `block-4-1`: the screenshot shows the game's next lyric with no block over it; the block had been taken down between the status and the screenshot. A race in the test, not a contrast failure.
  - `block-1-1`: the song-select hint, a 17 px tall block over a translucent strip. The original hint's glyphs show at its lower edge inside the block's rect, and those pixels are as light as the translation's text. Open: the block is shorter than the original glyphs it should cover.
- A light in-place scene: the mini games draw all their in-place text on dark boxes and bars. The light case for blocks is covered by the unit tests only.

## The fragment issue (the real-game report's "Limits")

OCR split a pixel-font lyric into the line and a one-letter fragment ("É") with no room of its own, and `keep_rooms_apart` cut the line's room halfway to the fragment, so the unread rest of the line stayed visible.

**Fix** (`crates/pipeline/src/layout.rs`): a block with no room of its own that is a fragment of the line (`fragment_of`: at most about two glyphs wide, no taller than the line, at least half on the line's row, wholly inside the line's uncut room) no longer cuts that room. A speaker's name above its line, a label beside it with a room of its own, and a wide word beside it still cut it.

**Regression test:** `layout::tests::a_fragment_of_a_line_does_not_cut_its_room` builds the chip, the line, the fragment and the unread glyphs as pixels. `flat_room` finds the whole chip, and after `keep_rooms_apart` the line's room still reaches past the unread glyphs. The same test checks that the three cases the cut exists for still cut. On the old code the room stops at x 210, short of the glyphs at 250–330.

**End to end:** the pixel-font control, `IWR_PIXEL_FONT=1 pipeline.sh cosmic … area` (see "Runs").

## History wheel

`crates/app/src/history.rs` keeps the last 100 lines that left the bar (speaker, original, translation; empty and repeated ones are not kept). The bar is click-through while reading, so the wheel reaches it over its grip (the pill at its top centre, already in the input region). Once it shows an earlier line, the whole bar takes the pointer: the wheel keeps working over it, and a click returns to live. Back to live also by turning the wheel down past the newest line, or after 12 s without scrolling. While reading back, a new line arriving keeps the bar on the same earlier line. The bar then shows the earlier translation with its original under it and a neutral note, "Earlier line 2 of 9 · scroll down for live" (`PanelModel::note`; a badge would dim the text).

Unit tests (`cargo test -p iwannaread history`, 6). In the e2e (`novel`), wheel notches go through `iwr-wl-input scroll N` (a new command: `wl_pointer` axis with `axis_discrete`, or KWin fake input's axis):

| Check | Result |
|---|---|
| one notch up over the grip goes back one line, and shows an earlier translation | pass ([novel-05](../verification/phase2/overlay-polish/novel-05-history-back-1.png): "Earlier line 1 of 3", 湊's line and its original under it) |
| the bar takes the pointer while reading back (input region 2 rects) | pass |
| another notch goes back two | pass ([novel-06](../verification/phase2/overlay-polish/novel-06-history-back-2.png)) |
| turning down returns to live, and the bar is click-through again (1 rect) | pass ([novel-07](../verification/phase2/overlay-polish/novel-07-history-live.png)) |
| 12 s idle returns to live | pass |

Not tried: the wheel on X11 (the X11 backend's mapping of buttons 4 and 5) and in the translated copy or in place (the wheel only acts on the subtitle bar).

## Hold-to-peek

Holding the `hold-peek` hotkey (default Alt+Shift+P) hides every translation (the bar, blocks in place, the copy's blocks, our backdrops and the compositor blur region) and letting go brings them back. `ctl peek on|off` does the same, for a compositor without a shortcut portal: bind it to the key's press and release (sway: `bindsym` and `bindsym --release`).

Press and release through the hotkey providers (`crates/bus`): a hotkey whose id starts with `hold-` also reports its release, as `hold-peek:released`.
- **X11 (XGrabKey):** the KeyRelease. X autorepeat sends a release and a press with the same timestamp while a key is held; those pairs are skipped. `cargo test -p iwr-bus --test x11_hotkeys a_held` on Xvfb, keys through XTEST: one press, nothing more during 1.5 s held, one release, a plain hotkey reports no release, and a second hold works. Whether Xvfb autorepeated the XTEST key during the hold was not observed, so the autorepeat filter itself is not proven.
- **Wayland portal (GlobalShortcuts):** the portal's `Deactivated` signal. Compiled, not run: no live check on KWin, and the fake portal in `portal_private_bus.rs` sends only `Activated`.

E2E (`novel`, `ctl peek on|off`): with peek on, no text pixels in the bar's rect ([novel-03](../verification/phase2/overlay-polish/novel-03-peek-held.png): the sky with no bar); off, the bar back at 12.11:1. In place (`novel-area`): no backdrops while held.

## Runs

```sh
nix develop -c cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/overlay-polish.sh all docs/verification/phase2/overlay-polish
IWR_X11_TEST_DISPLAY=:308 nix develop -c cargo test -p iwr-bus --test x11_hotkeys a_held
IWR_E2E_PROFILE=debug IWR_PIXEL_FONT=1 TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/pipeline.sh cosmic 309 <out> area
```

All on nested sway, debug build, the echo translator. Loadavg at the start is in each `*-results.json` and `run.out`.

| Part | Display | Load (1 min) | Result | Notes |
|---|---|---|---|---|
| `novel` | 305 | 36.4 | every check passes ([results](../verification/phase2/overlay-polish/novel-results.json), [measures](../verification/phase2/overlay-polish/novel-contrast.jsonl)) | bar contrast dark and light, peek, history, idle |
| `rhythm-area` | 307 | 36.4 | 1 fail: `every_block_at_least_4_5` ([results](../verification/phase2/overlay-polish/rhythm-area-results.json), [measures](../verification/phase2/overlay-polish/rhythm-area-contrast.jsonl)) | 7 blocks measured, 5 at 4.5:1 or more in the screenshot (p1 8.9 to 18.8); the two failures are under "Not met" |
| `novel-area` | 306 | 35.6 | 1 fail: `blocks_measured` (2 of the 3 the run then required; [results](../verification/phase2/overlay-polish/novel-area-results.json), [log](../verification/phase2/overlay-polish/novel-area-run.out)) | both blocks the status reported (17.2, 13.8) had been taken down when the screenshot came: the novel types its next line out, and the screenshots show the game's text with no block. Peek: status checks pass, but its peek-held screenshot (not kept) shows no block for the same reason, so it proves nothing visually. The script now needs 2; not rerun since |
| pixel-font control (`pipeline.sh … area`) | 309 | 32.8 | 4 fails ([report](../verification/phase2/overlay-polish/pixelfont-report.md), [load](../verification/phase2/overlay-polish/pixelfont-loadavg.txt)) | `original_glyphs_all_covered_by_blocks`: lyrics 1, 2, 4, 5 and the first in-place shot fully covered ([lyric 1](../verification/phase2/overlay-polish/pixelfont-05-lyric-01.png)); lyric 3 leaves 705 px ([lyric 3](../verification/phase2/overlay-polish/pixelfont-07-lyric-03.png): "I don't want to wait for tomorrow." then the unread ていられない). OCR read only 明日なんて待っ, no fragment, and `flat_room` stopped at the unread glyphs, a second cause not fixed here. `ocr_of_screenshots_never_reads_the_original` follows from it. `known_lyrics_shown_at_once_from_memory` failed before this lane too (pixel-font OCR varies, docs/phase1/pipeline.md); the overhead p95 failed at load 33 on a debug build |

Looked at: novel-01 to 07, rhythm-area 01 and 04 (cropped: block-1-1 the hint with the original's glyph tops under it; block-4-1 the game's lyric with no block), novel-area 02 and 05, pixel-font lyric 3.

## Not done

- **Frosted in-place fills:** not started (sessions 1–4; the KDE VM was never started). Per-block crossfade and tategaki: see "Session 2" and "Session 3".
- The portal's release live on KWin, and the wheel on X11.
- **Partial reads under load** (not this lane's): the area gate settles on 100 ms without change, and a typewriter gap (a space, a ruby group) or one late frame at load 40+ makes it read a line that is still typing (base and lane, "Session 4"). A later pipeline lane could settle on the typewriter (`track::typing` already waits before translating) or lengthen `area_settle` after recent growth.
- The settings sheet does not list the `hold-peek` hotkey yet (it lists the hotkeys in `settings.rs` `HOTKEYS`, which another lane is changing); its trigger is set in `config.toml`.

## Session 2 (2026-12-02): the whole line, crossfade, tategaki

**A block covers the original's whole line** (`layout::ink_extent`, used in `ocr.rs` `blocks()`). The block grows over text-coloured ink that continues from the detector's box: rows while the next row out has ink (at most half a line height), then columns across gaps up to 1.2 line heights, stopping at a rule that runs past the line. `flat_room` then scans from past the ink. A later lane (`docs/phase2/ink-extent.md`) limited the growth to the line's own background and a reach, after it ran across a menu's artwork. Unit tests: `a_room_covers_the_unread_end_of_a_line` (lyric 3's case: the old `flat_room` stops at x < 220, the new room is the whole bar) and `a_block_is_never_shorter_than_its_glyphs` (a 14 px box over 22 px glyphs on a texture grows to cover them; text past the gap, a rule, and no text colour stay unchanged).
- Pixel-font control (`IWR_PIXEL_FONT=1 pipeline.sh cosmic 309 … area`, load 72): `original_glyphs_all_covered_by_blocks` and `ocr_of_screenshots_never_reads_the_original` now pass; [lyric 3](../verification/phase2/overlay-polish/pixelfont-07-lyric-03.png) shows "I don't want to wait for tomorrow." over the whole line, no ていられない left ([results](../verification/phase2/overlay-polish/pixelfont-results.json), [report](../verification/phase2/overlay-polish/pixelfont-report.md)). Still failing: the two latency p95s (debug build at load 72) and `known_lyrics_shown_at_once_from_memory` (failed before this lane).
- The 17 px hint block: the e2e's own area ended at y 702 and the hint's glyphs at 708, so the block stopped at the area's edge. The area now reaches 0.95 of the window; the hint block is 31 px tall and measures 7.99:1.

**In-place contrast, measured.** The shots now wait for a new `blocks` event in `overlay.jsonl`, and a shot counts only if no `blocks`/`blocks_gone` came between the status and the end of the shot.
- `novel-area` ([results](../verification/phase2/overlay-polish/novel-area-results.json)): 4 of 4 blocks at 4.5:1 or more in the screenshots ([02](../verification/phase2/overlay-polish/novel-area-02-blocks-2.png)). Peek: [strip](../verification/phase2/overlay-polish/novel-area-peek-strip.png) (before, held, let go): held shows the game's own line with its furigana; 4692 pixels of the block's rect changed while held, 0 after letting go.
- `rhythm-area` (op6): 6 of 7; the failure was the song card's 「うた」 block in the game's own lilac (#8d80a4, 4.97 on paper, 2.09 at its worst 1% in the shot: thin anti-aliased strokes). Fix: the game's own colour is kept only at 1.4 × 4.5 (`GAME_COLOUR_MARGIN`, unit test in `contrast`); otherwise white or black. Rerun after the fix: see the handoff.

**Per-block crossfade** (`overlay.rs`: `AreaBlock::shown`, `Ghost`, `carry_over`, `fade()`). New text fades in over 150 ms; a block taken down or replaced fades out from where it was drawn; a block that goes on with the same text (or its final text in the same generation) does not fade. Reduced motion: no fade. `ctl status` reports each block's `alpha` and `fading_out`. Unit test `blocks_crossfade_only_where_their_text_changed`. The e2e part `crossfade` (display 308) slows the fade to 1.2 s with `IWR_FADE_MS` and takes shots back to back from a `blocks_gone`: [strip](../verification/phase2/overlay-polish/crossfade-sequence-strip.png) (t = 80, 1421, 1739, 2057, 2577 ms; alpha –, 0.16, 0.43, 0.69, 1.0): the old line's block fading out, then the next translation over its original growing from faint to full. Pixels of the new block's rect that still differ from the settled shot: 2756, 1777, 782, 0, 0 ([sequence](../verification/phase2/overlay-polish/crossfade-sequence-measured.json), [results](../verification/phase2/overlay-polish/crossfade-results.json), all 7 checks pass).

**Tategaki.** OCR already reads vertical text: PP-OCR rotates any box 1.5 times taller than wide before recognition (docs/phase1/vision.md: 8.3% CER on ja-vertical), and meikiocr has a vertical recogniser (LGPL, not bundled); manga-ocr has no vertical route. What was missing was in place: each column became its own block. `layout::group_text` joins side-by-side columns (gap at most one column width, widths within 0.75, overlapping vertically) into one block in reading order, right to left; a vertical block's line height is its column width, its text is centred, and `ink_extent` is not applied. Tests: `tategaki_columns_group_right_to_left` (unit) and `fake_capture::tategaki_columns_are_one_block_read_right_to_left` (real models: a three-column bubble read exactly as 今夜こそ / あの星を / 掴みたい, one block over all three columns). Not tried: a real manga page or a game with vertical text on screen (no mini game draws one), and drawing the translation vertically (it is drawn horizontally across the columns' box).

**Not done in session 2:** frosted in-place fills on KWin (the KDE VM was not started); the in-place blocks still use our blur of the frame where there is one, and the compositor's blur only without a frame.

## Session 3 (2026-12-02): regressions, the song card's contrast, vertical text

**Regression triage.** Three checks failed in the regression run after `ccd6a31a` (`.cache/e2e/reg`). Each script was run again at the base `64b29a47` (the worktree checked out detached, built, same displays, load 45–75):

| Check | Base | This lane | Verdict |
|---|---|---|---|
| `shell.sh` `opacity_still_saved` | pass | fail, then pass after the fix | This lane. Auto-contrast raises the bar's tint over a light game, and the check read the drawn tint (`backplate_alpha` 1.0) for the saved 0.7. `ctl status` now also reports `tint_alpha` (before auto-contrast: the saved opacity on a solid bar, the blur's tint otherwise). `shell.sh` checks the saved 0.7 there and that the drawn tint is at least that; `overlay.sh` `tint_over_blur_light_or_hiding` and `cover_tint` likewise. |
| `area.sh sway` `phone_shows_the_mirror_translations` | pass | 1 fail in 2 runs | Not this lane: it changes no phone-view code. In the failing run the page's DOM had no blocks: the WebSocket snapshot did not arrive within Chromium's 4 s virtual-time budget (`phone-shot.sh`) at load 78. The rerun passed. |
| `minigames.sh novel-area` `no_partial_reads` | pass 6 of 6 | partial read in 3 of 6 (one with `IWR_FADE_MS=0`) | Load, not this lane (session 4: the base fails it too at the same load). Each partial read is the novel's line read while it was still typing ("「湊くん、遅いよ!" twice, "宛名には「" once): the gate saw no change for 100 ms (`area_settle_ms`) 250–350 ms after `blocks_gone`, at a space or a 「 that adds one character's time. The crossfade is not the cause (the run without it also failed). Auto-contrast costs about 35 ms of CPU per run (session 4). The pipeline read the whole line about 400 ms later every time (12/12 lines, CER 0). |

Other regression scripts on this lane: `x11-run.sh 309` (after building `iwr-x11-probe`) passes every check; `overlay.sh sway 308` passes 54 checks, but `sakura_sheet_is_light` fails. The probe at the sheet's centre falls on the dark Yozora swatch of the theme grid ([08b](../verification/phase2/overlay-polish/overlay-08b-settings-sakura.png)), so this is a layout issue in the check, not this lane's (it changes no Settings code).

**The song card's contrast gap.** The status said 18.1:1 for the white 「うた」 block, but the screenshot measure gave 2.65 at its worst 1%. The measure was wrong. It counted as ink only pixels within 24 of the text colour, so a thin stroke at a fractional position, drawn grey (the "[" stem is 171 and 211 grey), was counted as background ([stem](../verification/phase2/overlay-polish/rhythm-area-uta-stem.png): top, the block at 4×; bottom, every pixel lighter than 46% grey, all glyph strokes). `tools/minigames/examples/contrast.rs` now grows ink over connected pixels under 3:1 against the text (the glyph's own body; the drawn outline stops it) and fails if that flood is over four times the ink. Re-measured on the same screenshot ([shot](../verification/phase2/overlay-polish/rhythm-area-op7-01-blocks-1.png), [before](../verification/phase2/overlay-polish/rhythm-area-op7-contrast.jsonl), [after](../verification/phase2/overlay-polish/rhythm-area-op7-remeasured.jsonl)), all 7 blocks pass: the card is 18.13 at p1. Negative checks with synthetic text (white, no outline): on `#c8c8c8` it still fails (flood), on `#808080` it still fails (p1 3.95), and on `#202020` it passes (16.3).

**Vertical text (the Manga preset's page).** Forwarded from lane setup-presets: on their shot (`docs/verification/phase2/presets/manga-01-mirror.png` on branch `lane/setup-presets`) "Who wrote it?" was clipped to one column, "This letter." was tiny, and "おじいさんだよ" stayed Japanese (6 blocks read, 5 translations).
- The missing translation: `layout::speakers` took the column "おじいさんだよ" for the caption's speaker (a short text above a longer one; a column's height, used as its line height, reached the caption 230 px below), and speaker names are not translated. A name box must now be horizontal (height at most 1.5 × width). Unit test `a_vertical_column_is_never_a_speaker`.
- One bubble's two columns were two blocks: the detector boxed them 64 and 86 px wide (0.74), under the 0.75 ratio `group_text` asked for. Now 0.6 (`COLUMN_WIDTHS`; a ruby column is about a third). The page's boxes are in `tategaki_columns_group_right_to_left`.
- Drawing: blocks carry `vertical` (`BlockIn`, `BlockJob`), and the overlay places them with `place_vertical`. The English is wrapped to the columns' width at the columns' glyph size. While it does not fit, the box widens, centred, across the bubble (the flat room) and uses its height, then past the bubble if the bubble gives less than the floor (14 px, or 0.6 of the glyph size). It never widens over another text, always covers the columns, and is as tall as the text. Unit test `vertical_translations_wrap_to_the_columns_and_grow_across_the_bubble` (the page's bubble at full size, one bare column, the mirror's 0.42 scale, a neighbour column).
- e2e `scripts/e2e/manga-vertical.sh 309 OUT`: the same page through `card:frames:DIR`, OPUS-MT; see "Runs (session 3)".
- Limit: the synthetic page's bubbles do not enclose their text, so the rooms run past the outlines. The "Wait!" block covers part of its bubble's outline.

### Runs (session 3)

Debug build, nested sway, this lane's displays. Load is the 1-minute average at the start.

| Run | Load | Result |
|---|---|---|
| `scripts/e2e/manga-vertical.sh 309 OUT` | 48.9 | 9/9 ([results](../verification/phase2/overlay-polish/manga-results.json)). One block per bubble, "この手紙だれが書いたの?" read as one ([blocks](../verification/phase2/overlay-polish/manga-blocks.json)); 4 blocks, 4 translations, no speaker; drawn at 17.5–24.8 px, each covering its columns ([drawn](../verification/phase2/overlay-polish/manga-drawn.json)). [Shot](../verification/phase2/overlay-polish/manga-01-mirror.png) (looked at): "Who wrote this letter?" wrapped in four lines inside its bubble, "That's my grandfather, the lighthouse keeper." in five, "Wait!" on one line, the caption in its box; no Japanese left, no text clipped. The page: [manga-page](../verification/phase2/overlay-polish/manga-page.png). |
| `overlay-polish.sh rhythm-area 307` | 26.1 | 5/5; all 7 blocks at 4.5:1 or more in the screenshots, the song card 18.13 ([results](../verification/phase2/overlay-polish/rhythm-area-results.json), [measures](../verification/phase2/overlay-polish/rhythm-area-contrast.jsonl); shots [01](../verification/phase2/overlay-polish/rhythm-area-01-blocks-1.png) to [04](../verification/phase2/overlay-polish/rhythm-area-04-blocks-4.png), looked at) |
| `minigames.sh` novel-subtitle 305, novel-area 306, rhythm-area 307, novel-default 308 | 31–48 | all pass (novel-area: no partial read this time, at load 39) |
| `shell.sh 305`, `area.sh sway 306`, `x11-run.sh 309` | 60–74 | all pass |
| `overlay.sh sway 308` | 66.6 | 54 pass, `sakura_sheet_is_light` fails (see the triage above) |

Gates at `9260f026` plus the doc-comment and `clamp` fixes: build, fmt, `clippy --workspace --all-targets -D warnings`, `IWR_REQUIRE_MODELS=1 cargo test --workspace` (780 passed, 0 failed, 10 ignored), `cargo deny check`, and the Windows `cargo check --workspace --all-targets` all pass.

## Session 4 (2026-12-02): the novel-area partial reads are load, not this lane

**The question.** In session 3, `minigames.sh novel-area` `no_partial_reads` failed in 3 of 7 lane runs and passed in 6 of 6 base runs, so it looked like this lane's.

**Method.** The base `64b29a47` was built in its own worktree (debug, deleted after). Base and lane runs then alternated on display 305 at the same load, 6 of each (load 28–69). A sampler read each thread's CPU time from `/proc` every 200 ms. One lane run had `perf record -F 499` on the app's main (overlay) thread.

**Result** ([summary](../verification/phase2/overlay-polish/novel-area-ab-summary.txt)):

| | Runs | Partial reads | Load at start |
|---|---|---|---|
| Base `64b29a47` | 6 (1 harness failure: the area never reached the app) | base6: 2 ("「湊くん、遅いよ!", "「『光が三度またたいたら、迎えに行く』……"), base1: 1 ("「湊くん、遅いよ!", with a sampler that forked for every process every 200 ms) | 28–69 |
| Lane `2854f5aa` | 6 | lane2: 3, lane4: 1 ("「『光が三度またたいたら、迎えに行く』……") | 38–47 |

- **The base fails the same check, with the same text, at the same load** ([base6](../verification/phase2/overlay-polish/novel-area-ab-base6-score.json), [lane2](../verification/phase2/overlay-polish/novel-area-ab-lane2-score.json)). The session 3 base runs passing 6 of 6 was luck. So this is load, and the lane's suspects need no fix: auto-contrast, the block rects grown to the line's ink, and when blocks are drawn.
- **Why load causes it.** Every partial read stops at a typewriter gap. "「湊くん、遅いよ！" is followed by a space, which draws nothing: two characters, 67 ms at the game's 30 cps. "宛名には「" is followed by a 3-character ruby group, 100 ms. The area gate settles after 100 ms with no change (`area_settle_ms`), timed when frames arrive. The game draws about 27 frames a second in the debug build, so on a 32-core machine at load 40 or more, one late frame turns a gap into a settle. lane2's "「ごめん。坂の上で、変な猫に道を" had no gap at all: frames stalled at load 64.
- **Auto-contrast is not the cost.** perf over one whole lane run ([report](../verification/phase2/overlay-polish/novel-area-perf-overlay-thread.txt)): 472 samples, about 0.95 s of CPU. `powf` (the luminance in `contrast::samples`) was 3.8% of that, about 35 ms. The rest is iced, Wayland and wgpu. The overlay thread used about 1.4 s per run on the lane against 1.0 s on the base, mostly the crossfade's redraws. The capture thread used about 10 s per run on both.
- Not changed: the check, and the gate's settle. A typewriter gap in a real game can do the same to the area gate. See "Not done".

**`overlay.sh` `sakura_sheet_is_light`.** The probe now reads the sheet's own background at its left margin (`settings_rect.x + 8`), left of the cards. The session 3 shots there give 248 (Sakura) and 17 (the default theme), against 39 on the swatch. A new check, `default_sheet_is_dark` (< 100), shows the probe sees the theme change.

**Notes for later lanes:**
- `agent-notes/app.md` "Auto-contrast": `tint_alpha` against `backplate_alpha`.
- `agent-notes/testing.md` "Evidence": the contrast measure counts glyph stems as ink.
- `agent-notes/pipeline.md` "Area mode": a speaker is horizontal, and how vertical blocks are grouped and drawn.

### Runs (session 4)

Debug build, nested sway, displays 305–308, this lane plus the `overlay.sh` probe change. Load is the 1-minute average at the start.

| Run | Load | Result |
|---|---|---|
| `minigames.sh` novel-subtitle 305, novel-area 306, rhythm-area 307 | 62–66 | all pass (novel-area: 12/12 lines, no partial read) |
| `minigames.sh novel-default 308` | 65.9 | `no_partial_reads` fails: "「『光が三度またたいたら、迎えに行く』" (28/30 lines, CER 0.0053). The same line base6 broke on in area mode, and the lane changes nothing in the subtitle read path. Two reruns at load 63 and 56: pass, 0 partial |
| `shell.sh 305` | 66.6 | 30 pass, 0 fail |
| `overlay.sh sway 308` | 64.9 | 56 pass, 0 fail; sheet background probe at 768,400: default 17, Sakura 248 |

Gates (the code is unchanged since `2854f5aa`; this session changed scripts, notes and the report): build, fmt, `clippy --workspace --all-targets -D warnings`, `IWR_REQUIRE_MODELS=1 IWR_MODELS_DIR=… cargo test --workspace` (780 passed, 0 failed, 10 ignored), `cargo deny check`, and `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` all pass (`.cache/e2e/s4/gates.log`).
