# Phase 1: the pipeline (`iwr-pipeline`, `iwannaread run`) and the exit test

Date: 2026-10-09. ROADMAP Phase 1, **Exit**: "On your COSMIC workstation and on KDE, a VN goes from text on screen to translated text in the overlay within the latency budget, with no self-OCR and no focus theft. The same holds for an area of a fullscreen game shown in place."

**What this delivers**

| Piece | Where |
|---|---|
| `iwr-pipeline`: capture → change gate → OCR → self-OCR guard → dedup → translation memory → streaming translation → overlay commands. No UI dependencies | `crates/pipeline` |
| `iwannaread run`: the overlay and the pipeline in one process | `crates/app/src/run.rs` |
| `overlay_presented` debug events from the overlay (the only overlay change, listed [below](#overlay-changes)) | `crates/app/src/overlay.rs` |
| `iwr-stimulus --script FILE` (lines advanced by click, Enter or Space, each logged as `line_shown` on `CLOCK_MONOTONIC`) and `--cjk-font` | `tools/stimulus` |
| The L3 end-to-end test, its analyser and a runner for every configuration | `scripts/e2e/pipeline.sh`, `tools/pipeline-report`, `scripts/e2e/pipeline-all.sh` |
| A headless integration test of the whole pipeline (scripted capture, real OCR) | `crates/pipeline/tests/fake_capture.rs` |
| Evidence | [`docs/verification/phase1/pipeline/`](../verification/phase1/pipeline/) ([summary](../verification/phase1/pipeline/summary.md), [overview](../verification/phase1/pipeline/overview.png)) |

## Verdict

**The exit criterion holds on COSMIC and on KDE**, in nested and virtual sessions, for the visual novel and for an area of a fullscreen game shown in place.
- **COSMIC:** nested cosmic-comp, ext-image-copy-capture of the game's toplevel, no dialog.
- **KDE:** `kwin_wayland --virtual`, the xdg-desktop-portal-kde picker clicked by injected input.
- **Latency.** Every local-engine run meets the budget, on 4 pinned CPUs with the 1-minute load average between 2.3 and 5.3:
  - (a) line shown → OCR done: p95 **204–222 ms**, against settle + 150 = 300 ms;
  - (b) line shown → first translated words presented: p95 **222 / 236 ms** with OPUS-MT and **466 / 465 ms** with Sugoi-14B (COSMIC / KDE), against 700 ms.
  - The text appears at once in the stimulus, so "text settled → first words" is (b): **within the 500 ms target** for both local engines.
  - Cloud (OpenRouter Haiku, report only): p50 1058 ms, p95 1119 ms. It misses the 500 ms target, as S3 predicted.
- **No self-OCR.** Window capture never showed the overlay to OCR, even with the subtitle bar drawn right over the region OCR reads. Across 14 OCR results per run, OCR never read an English word or a drawn translation, and the self-OCR guard never had to act.
  - The negative control uses an output capture, which does see the overlay. There the guard dropped the overlay's own line (speaker plus translation), nothing was translated from it, and in place was refused.
- **No focus theft.** Every typed key reached the game, and the overlay's `key_presses` stayed 0. Every click through the subtitle bar or the in-place blocks reached the game, and none reached the overlay.
- **Every check passes** in 8 of 9 configurations (11 to 30 checks each; [summary](../verification/phase1/pipeline/summary.md)). The exception is the pixel-font run, which fails only `known_lyrics_shown_at_once_from_memory`: OCR reads that font slightly differently each time, so the translation memory misses (see [findings](#what-the-runs-found)).
- **Existing suites still pass** with the overlay change: `all.sh overlay` 43/43 on each of 5 compositors, and `all.sh area` 33/33 on each of 5 plus 41/41 on two-monitor sway ([checks.txt](../verification/phase1/pipeline/checks.txt)).

## How the pipeline works

```
capture thread                  OCR thread                         Tokio runtime (2 workers)
CaptureSource ─▶ ChangeGate ─▶  TextReader::read                   TranslationMemory (hit: shown at once)
 frame geometry   (settle 150,   rejoin split lines                TranslationSession (block D context,
 GameRect,         area 100 ms)  SelfOcrGuard::filter               generation gate), FallbackTranslator
 SourceRect       one settle =   subtitle: speaker + Dedup ─▶ Line  with OPUS-MT as tier 0
                  a generation   area: blocks + colours ─▶ Blocks   ─▶ Line / Delta / Done, Blocks /
                                 idle: detector boxes ─▶ Candidates     BlockDelta / Done, Error
                                 frames ─▶ blurred backdrop / copy
```

- **Capture.** `CaptureChoice::Auto` picks `ExtImageCopyCapture` when the compositor offers window sources (COSMIC, sway, Hyprland), else `PortalCapture` (KDE, GNOME, niri).
  - It finds the window by title (`--window`) or app id (`--app-id`); the portal registers `--portal-app-id` and keeps restore tokens.
  - Each frame's `FrameGeometry` gives the overlay the game's rect (`GameRect`) and the read region (`SourceRect`), and maps OCR boxes to global logical coordinates.
  - When the app id is known it sends `Command::Game` first (per-game profiles). The executable and window class are never known yet.
- **Change gate.** The vision crate's `ChangeGate` runs on the capture thread (0.1–0.6 ms per frame).
  - Capture damage maps to the gate: an exact empty list means "nothing changed"; a whole-frame guess means unknown.
  - After a region change or a resume the latest frame is read again at once, so a static screen does not wait up to a second for its next idle frame.
- **Generations.** Each settle starts a generation (`gate_settled`), and every later event of that line carries it.
- **OCR.** `TextReader::read` reads the region (PP-OCRv6 tiny det + small rec, 4 intra-op threads, spinning off). Then:
  1. **Split lines are rejoined.** Detector boxes on one line (≥ 60% vertical overlap, at most 0.8 line heights apart) are recognised again as one line.
  2. **The guard drops the overlay's own lines.** `SelfOcrGuard::filter` runs on every OCR result; every `OverlayEvent::Drawn` is recorded.
  3. **Subtitle mode** takes a short first line above the rest as the speaker. Then `Dedup`, against the line on screen only (capacity 1): a line that comes back later is shown again, from the translation memory. A typewriter line that grew counts as new.
  4. **Area mode** groups lines into blocks: stacked, similar heights, overlapping horizontally.
     - Each block gets a rect padded by 12% of its line height, its alignment, and colours sampled from the frame. The fill is the per-channel median of the block's own pixels, most of which are the background behind the glyphs. (A first version used a ring 3–7 px outside the block, which reached past small chips and gave a dark lyric chip a purple fill.) The text colour is the median of the 15% of block pixels farthest from the fill.
     - When those background pixels are one flat colour (`uniform`), the block also gets its `room`: how far that colour extends, scanned along the block's glyph-free margin rows. The overlay then draws the translation over the whole flat region, filled opaque in that colour: no seam, longer English keeps a readable size, and glyphs the detector missed are covered too. Textured backgrounds keep the frame blur.
     - The OCR thread then sends the area's picture, for the blurred backdrops and the copy.
- **Translation.**
  - Subtitle: `Line`, then the translation memory (keyed on text, speaker, game, target). On a miss, `TranslationSession::translate` streams `Delta`s, then `Done`; the result goes into the memory, unless tier 0 answered.
  - Area: blocks whose text was already translated (the last lyric becomes the current one) are sent with their text in `Blocks` at once. The rest stream as `BlockDelta`s, all blocks concurrently, then `Done`.
  - A newer generation cancels older streams.
- **Translators.** `opus-mt` is tier 0 alone. `llama` (Sugoi-14B on llama.cpp), `openrouter` (Haiku 5.5), `openai-compatible`, `anthropic` and `deepl` each sit behind a `FallbackTranslator` with OPUS-MT as tier 0, after `advanced.translate_timeout_ms` (3 s by default). LLM sessions pre-warm the prompt cache at start.
- **Self-OCR and in place.**
  - With a capture that sees the overlay (an output capture, or a portal monitor stream), the pipeline also records the speaker names it asks the bar to draw. They are in the game's own language, so with a window capture they must stay readable.
  - An area shown in place on such a capture is refused: an error badge, then `SetDisplay(Copy)`.
- **Pause** (`OverlayEvent::Paused`) stops new reads and translations. Resume reads the screen again.
- **Debug events** (`IWR_DEBUG_EVENTS`): `frame_captured`, `gate_settled`, `ocr_done` (what OCR read, before the guard), `translation_first_token`, `translation_done`, and `overlay_presented` from the overlay. `IWR_PIPELINE_DUMP=DIR` saves every region OCR read as a PPM.
- **Pipeline log** (`--log`): one JSON record per step: settles, OCR lines and timings, guard rejections, lines, translations with translator, fallback, timing, cache and cost, blocks, candidates, and a summary at stop.

### `iwannaread run`

```
iwannaread run [--window TITLE | --app-id ID] [--region dialogue|whole|X,Y,W,H]
               [--display subtitle|in-place|copy]
               [--translator opus-mt|llama|openrouter|openai-compatible|anthropic|deepl|echo]
               [--llama-url URL] [--llama-model NAME] [--openai-url URL] [--openai-model NAME]
               [--source ja] [--target en] [--capture auto|ext|portal|output]
               [--tm FILE|off] [--models DIR] [--log FILE] [--overlay-log FILE]
               [--settle MS] [--area-settle MS] [--settle-cap MS] [--fallback-ms MS]
               [--max-fps N] [--ocr-threads N]
               [--portal-app-id ID] [--restore-key KEY] [--token-dir DIR] [--window-only]
               [--panel X,Y,W,H] [--output NAME]
```

- **Defaults** come from the saved settings (`Settings::load_default_location`): target language, settle and cap, dedup thresholds, OCR threads, the furigana filter, the translation memory and its path, and the engine. The default engine is the local llama.cpp server with OPUS-MT behind it.
- **The dialogue region** is the bottom 38% of the window, full width. `--region X,Y,W,H` is in window logical coordinates; with `--display in-place|copy` it becomes the area.
- **API keys** come from `OPENROUTER_API_KEY` (and the Anthropic, DeepL and OpenAI equivalents), else the OS keyring.
- **Models.** OCR and OPUS-MT are found in `--models`, `$IWR_MODELS_DIR`, the platform models dir (the `iwr-models` layout) or the nearest `.cache/models` (the developer layout).

### Overlay changes

`crates/app/src/overlay.rs`, kept minimal because it is being edited in parallel:
1. `#[allow(dead_code)]` on `OverlayInput` removed.
2. `Message::Presented(window::Id)`, a `presented: (u64, u64)` field, and `present_due()` / `report_presented()` (about 45 lines).
   - While debug events are on and a generation's first text (subtitle or blocks) has not been reported, a `listen_raw` subscription hears the overlay surface's next `RedrawRequested`.
   - Handling that message runs after the frame was drawn and presented, so `overlay_presented` errs late, never early.
   - With debug events off, nothing changes.

`crates/app/src/main.rs`: one usage line for `run`. `scripts/e2e/all.sh`: `IWR_E2E_BASE` picks the display range (default unchanged).

## The end-to-end test

`scripts/e2e/pipeline.sh <cosmic|kde> <display> <out> <vn|area|guard>`, with `IWR_TRANSLATOR=opus-mt|llama|openrouter`. It builds on `scripts/e2e/lib.sh`; KDE uses `spikes/capture/portal-persist/scripts/{kwin-virtual,portals,shot,windows}.sh`. The app runs as `taskset -c 0-3 iwannaread run …` with `IWR_DEBUG_EVENTS=file:events.jsonl`. `iwr-pipeline-report` turns the logs into `report.md` / `report.json`.

**vn.** `iwr-stimulus --cjk-font --fullscreen --script scripts/e2e/pipeline-vn.txt`: 11 written Japanese VN lines, three speakers and one narration line.
- **Steps:**
  - KDE: the portal picker is clicked at the game's card.
  - Line 0 is translated at start, then 3 keys are typed.
  - 12 real clicks through the subtitle bar advance the game: 10 new lines, then 2 that come back. Lines 6–12 have the bar covering the dialogue box (`ctl anchor cover`).
  - Pause, then a click: the line must not be translated. Resume: it is.
  - 3 more keys.
  - One screenshot per line, plus the paused and resumed states.
- **Checks:**
  - each line read once and translated once, by time window and by OCR text against the script;
  - one translated generation per line shown;
  - speakers read (narration has none);
  - OCR CER < 2%;
  - (a) and (b) p95;
  - the overlay's status shows each line's translation, complete;
  - clicks through the bar reach the game, never the overlay;
  - in cover steps the bar lies over the region OCR reads;
  - no OCR result contains a drawn translation;
  - OCR never reads an English word;
  - the self-OCR guard never acts;
  - the capture is a window source that excludes overlays;
  - no pipeline errors;
  - typed keys reach the game, the overlay gets none;
  - pause and resume.

**area.** `iwr-stimulus --scene rhythm --script scripts/e2e/pipeline-lyrics.txt`: the script drives the lyric and next-lyric blocks.
- **Steps:**
  - Wait for the detector's boxes (`Candidates`), then open the picker with `ctl select`.
  - A real drag around both lyric lines, then a real click on "Translate here".
  - Then 5 clicks through the in-place blocks change the lyrics.
- **Checks:**
  - the drag selects exactly the lyrics, and in place is shown;
  - the lyric's pixels are replaced and pixels outside the area are not (area.sh's RMSE check);
  - each lyric read once into blocks;
  - (a) and (b) p95, with settle 100 ms;
  - lyrics already translated are shown at once from memory;
  - the blocks are drawn inside the area;
  - OCR of each screenshot never reads the original;
  - **every original glyph pixel is covered.** Glyph pixels are taken from the game-only frame the pipeline read: the window capture's pixels, via `IWR_PIPELINE_DUMP`. Each must lie under a drawn block, and at most 15% may still look the same in the screenshot;
  - candidates offered;
  - clicks reach the game, not the overlay;
  - plus the self-OCR and focus checks above.

**guard** (COSMIC, `--capture output`), the negative control:
- The output capture includes the overlay; the bar is moved over the dialogue box.
- **Checks:**
  - the guard rejects the overlay's own text;
  - nothing new is translated;
  - no English line is ever read as source;
  - `ctl area … in-place` is refused: display becomes copy, and the badge names the window capture.

## Results

All runs: 2026-10-09, release builds, one at a time (`scripts/e2e/pipeline-all.sh`), app pinned to CPUs 0–3, 1-minute load average 2.3–5.3 (each run's `meta.json`).

The committed evidence comes from commit `a98ba1a`'s tree. Afterwards `phase-1` was merged in (`ac9c5de`: L0 fixes, including 233 lines in the PipeWire capture). kde-vn and cosmic-area were then run again on the merged build:
- all checks passed, at load 3.9–6.1;
- (a) p95 203 / 144 ms, (b) p95 226 / 148 ms;
- those runs are not committed; their numbers are in [checks.txt](../verification/phase1/pipeline/checks.txt).

| Run | Desktop | Test | Engine | Checks | (a) shown→OCR p95 | (b) shown→first words p50 / p95 | gate settled→first words p95 |
|---|---|---|---|---|---:|---:|---:|
| [cosmic-vn](../verification/phase1/pipeline/cosmic-vn/report.md) | COSMIC | VN | OPUS-MT | 26/26 | 206 | 215 / 222 | 55 |
| [kde-vn](../verification/phase1/pipeline/kde-vn/report.md) | KDE | VN | OPUS-MT | 27/27 | 204 | 217 / 236 | 80 |
| [cosmic-vn-llama](../verification/phase1/pipeline/cosmic-vn-llama/report.md) | COSMIC | VN | Sugoi-14B (llama.cpp, Vulkan) | 26/26 | 208 | 389 / 466 | 305 |
| [kde-vn-llama](../verification/phase1/pipeline/kde-vn-llama/report.md) | KDE | VN | Sugoi-14B | 27/27 | 222 | 412 / 465 | 311 |
| [cosmic-vn-openrouter](../verification/phase1/pipeline/cosmic-vn-openrouter/report.md) | COSMIC | VN | Haiku 5.5 (OpenRouter), report only | 25/25 | 206 | 1058 / 1119 | 952 |
| [cosmic-area](../verification/phase1/pipeline/cosmic-area/report.md) | COSMIC | area, in place | OPUS-MT | 29/29 | 142 | 143 / 146 | 29 |
| [kde-area](../verification/phase1/pipeline/kde-area/report.md) | KDE | area, in place | OPUS-MT | 30/30 | 139 | 134 / 143 | 38 |
| [cosmic-guard](../verification/phase1/pipeline/cosmic-guard/results.json) | COSMIC | output capture | OPUS-MT | 11/11 | – | – | – |
| [cosmic-area-pixel-font](../verification/phase1/pipeline/cosmic-area-pixel-font/report.md) | COSMIC | area, fallback font | OPUS-MT | 28/29, expected | 165 | 171 / 173 | 51 |

VN: n = 10 fresh lines per run. The two lines that come back are timed apart: [TM hits](#translation-memory-hits). Area: n = 5 lyric changes per run.

### The latency budget, measured

Stages from the design report ("Fast means fast after the text stops moving"). ms, p50 / p95. Every latency starts at the stimulus' `line_shown` (`CLOCK_MONOTONIC` when it applied the line) and ends at a debug event on the same clock.

| Stage | Budget | COSMIC OPUS-MT | KDE OPUS-MT | COSMIC Sugoi | KDE Sugoi | COSMIC Haiku | COSMIC area | KDE area |
|---|---|---|---|---|---|---|---|---|
| Line shown → first frame in the pipeline (the game draws, the compositor presents, capture) | capture + gate < 10 | 16.5 / 22.7 | 5.4 / 5.9 | 9.2 / 16.9 | 4.8 / 5.2 | 16.8 / 22.2 | 17.2 / 17.3 | 5.6 / 5.8 |
| … of which: compositor present → frame in hand | | 1.3 / 1.8 | (PTS unusable) | 1.3 / 1.7 | (PTS unusable) | 1.3 / 2.3 | 1.4 / 3.9 | (PTS unusable) |
| … change gate, compute per frame | | 0.21 / 0.26 | 0.29 / 0.60 | 0.20 / 0.25 | 0.30 / 0.60 | 0.21 / 0.26 | 0.09 / 0.21 | 0.14 / 0.34 |
| Settle: first frame → gate settled | 150–300, only when text animates | 150.1 / 150.1 | 150.1 / 150.1 | 150.1 / 150.1 | 150.1 / 150.1 | 150.1 / 150.1 | 100.1 / 100.1 | 100.1 / 100.1 |
| Detection | 30–60 | 17.8 / 18.8 | 23.0 / 25.0 | 18.3 / 19.7 | 22.8 / 28.3 | 19.2 / 21.9 | 8.5 / 9.3 | 9.2 / 9.4 |
| Recognition per line | 5–25 per line | 8.1 / 9.8 | 9.1 / 11.9 | 7.5 / 10.6 | 10.4 / 19.1 | 7.8 / 9.5 | 6.1 / 7.4 | 7.2 / 7.8 |
| Gate settled → OCR done (whole read) | | 33.7 / 38.2 | 42.3 / 48.7 | 33.6 / 41.0 | 43.6 / 66.8 | 37.2 / 39.1 | 21.5 / 24.2 | 25.3 / 33.8 |
| OCR done → first token | time to first token | 12.4 / 13.8 | 12.8 / 13.5 | 182 / 270 | 182 / 264 | 851 / 912 | 0.8 / 0.8 (known lyric) | 0.9 / 1.0 (known lyric) |
| First token → presented | | 3.8 / 6.2 | 3.3 / 20.0 | 2.9 / 3.7 | 7.5 / 17.3 | 2.0 / 7.1 | 3.3 / 4.1 | 2.2 / 3.1 |
| **(a)** line shown → OCR done | p95 ≤ settle + 150 | **196.8 / 206.4** | **196.9 / 204.2** | **193.2 / 208.0** | **198.3 / 221.6** | 197.9 / 206.2 | **138.2 / 141.6** | **130.8 / 139.4** |
| **(b)** line shown → first words presented | p95 ≤ 700 (local) | **214.9 / 222.0** | **216.8 / 235.5** | **388.6 / 466.3** | **412.3 / 465.4** | 1057.8 / 1119.2 | **142.9 / 146.3** | **134.4 / 143.4** |
| Gate settled → first words presented | | 51.4 / 55.0 | 60.9 / 79.7 | 222.6 / 305.4 | 257.6 / 310.6 | 890.8 / 952.3 | 25.9 / 28.9 | 28.5 / 37.9 |
| Line shown → translation complete | | 321 / 388 | 300 / 355 | 809 / 1121 | 800 / 1062 | 1089 / 1279 | 222 / 265 (all blocks) | 196 / 242 (all blocks) |

How to read it:
- **Text settled → first words, against the 500 ms target.** The stimulus shows a whole line at once, so the text settles when it is shown: that is (b). OPUS-MT 222 / 236 ms and Sugoi-14B 466 / 465 ms p95 meet it; Haiku through OpenRouter (1119 ms) does not.
- **The pipeline's own share of capture + gate is about 1.5 ms**: frame in hand 1.3 ms after the compositor presented it, plus 0.2 ms in the gate.
  - "Line shown → first frame" (5–17 ms) also counts the game drawing the line and the compositor presenting it.
  - COSMIC answers capture requests at once, so the backend polls at `--max-fps 60` and a frame waits up to 16.7 ms. KWin pushes the PipeWire buffer as soon as it composites (5 ms).
- **The settle is the gate's fixed 150 ms quiet time**, the largest stage. The design asks for it only when text animates; the gate cannot tell a static line from the first frame of an animated one yet.
- **Area mode reads less and settles faster** (100 ms).
  - Its first words are the lyric that was the next lyric a moment before. Its translation is already known, so it is shown from memory (TTFT under 1 ms).
  - The new next lyric streams afterwards: "line shown → translation complete", p50 196–222 ms.
- **Sugoi-14B** (Q4_K_M, llama.cpp Vulkan on the Radeon 8060S, `-c 8192 -np 1`, prompt cache warm): TTFT p50 182 ms, p95 264–270 ms, every line from the primary (no tier 0 fallback). S3 measured p50 235, p95 407 ms with its own harness.
- **Haiku through OpenRouter**: TTFT p50 851, p95 912 ms, every line reading 1,169–1,629 cached prompt tokens. That is above S3's p50 642 / p95 812 ms and the translate crate's live p50 644 ms on 2026-10-08, so the provider path was slower today. Cost of this run: $0.00048. All OpenRouter use in this work: 4 runs, under $0.003.
- **KWin's frame PTS is unusable for latency.** "Compositor present → frame in hand" reads 140–145 ms p50 on KDE, while the frames arrive 5 ms after the line is shown. The capture report already found that KWin's `SPA_META_Header.pts` lags the content. Use "line shown → first frame".

### Translation-memory hits

The two lines that come back after ten others are served from the memory, whatever the engine. Each run has n = 2, so the two values are the lower and the higher. Line shown → first words presented, ms:

| cosmic-vn | kde-vn | cosmic-vn-llama | kde-vn-llama | cosmic-vn-openrouter |
|---:|---:|---:|---:|---:|
| 202.3, 208.7 | 191.8, 196.2 | 201.2, 211.4 | 204.4, 205.2 | 206.7, 213.6 |

That is the settle plus OCR plus about 5 ms: the translation costs nothing. With Haiku, a remembered line shows in 214 ms instead of 1,119 ms. The third line that comes back was shown while paused, so it is not timed.

### Self-OCR

- **Window capture (all VN and area runs).** OCR read 14 results per VN run, and none contains any of the drawn translations. No OCR result has an English word (3+ Latin letters); the guard rejected 0 lines. The test would have caught it:
  - In lines 6–12 the subtitle bar covered the whole region OCR reads (`overlay_drawn_over_the_ocr_region_in_cover_steps`: 8 of 8 steps, the panel over 1280×304 at y 496).
  - The screenshots show the bar over the dialogue box ([cosmic-vn/08-line-07.png](../verification/phase1/pipeline/cosmic-vn/08-line-07.png)), while OCR still read the game's own line, exactly (CER 0 over 268 characters).
- **Output capture ([cosmic-guard](../verification/phase1/pipeline/cosmic-guard/)).** The same game and overlay, with a capture that sees the overlay:
  - With the bar over the dialogue box ([02](../verification/phase1/pipeline/cosmic-guard/02-cover-on-output-capture.png)), OCR read `葵 It's finally stopped raining. Shall we walk along the river?` twice. The guard rejected it both times, and nothing was translated from it.
  - Asking for in place there gave the badge "In place needs a window capture…" and the translated copy ([03](../verification/phase1/pipeline/cosmic-guard/03-in-place-refused-shown-as-copy.png)).
  - The copy does not draw the badge: `ctl status` holds it. That is an overlay finding below.

### Area in place

- **The picker** shows the pipeline's detected boxes around all six text blocks of the rhythm screen ([02-picker-with-candidates](../verification/phase1/pipeline/cosmic-area/02-picker-with-candidates.png)). After the drag and "Translate here", each lyric change is translated over its original ([06-lyric-02](../verification/phase1/pipeline/kde-area/06-lyric-02.png)).
- **Coverage.** 0 of 7,906–9,798 original glyph pixels per step lie outside a drawn block on both desktops. 4–7% of them still look like the original in the screenshot (the blurred backdrop keeps their colour), against the 15% limit.
- **Pixels.** The lyric's region changed (RMSE 0.24–0.26) and the score outside the area did not (RMSE 0).

## What the runs found

All are fixed unless marked otherwise, each with evidence or a test.

1. **A line that comes back after one other line was never shown again.** The reader's owocr-style line recovery (`history_depth` 2) counts A in A, B, A as unchanged.
   - The pipeline uses depth 1, so it compares with the previous read only.
   - `fake_capture.rs` covers it, and fails with depth 2 (mutation check in [checks.txt](../verification/phase1/pipeline/checks.txt)).
2. **The detector split lines in the fallback pixel font.** `マ` and `ら` became tiny boxes read as `2`, `7`, `1`, so the in-place block missed the edge of the text and the original showed through.
   - Boxes of one line are now rejoined and recognised as one, and in-place blocks get a 12% margin.
   - Unit test: `split_boxes_of_one_line_rejoin`.
3. **Thin pixel-font kana missed by the detector (detector not fixed; now hidden anyway).** At 29 px, `ていられない` is not detected at all. It used to stay visible beside the block; since blocks on a flat background cover their whole flat region, it is covered.
   - [cosmic-area-pixel-font](../verification/phase1/pipeline/cosmic-area-pixel-font/report.md) first failed `original_glyphs_all_covered_by_blocks` with 875 uncovered glyph pixels. With flat-region fills it passes; on a textured background a missed glyph would still show, so the detector issue stays open for vision.
   - The misread lyric also misses the translation memory: this run's one remaining, expected failure.
   - With the release binary in the harness, the stimulus fell back to this pixel font for Japanese. The runs above use `--cjk-font` (Noto Sans CJK, as the headless OCR test renders it). Real games with pixel fonts need a better detector or the small detector; this is open for vision.
4. **OCR of the screenshot cannot prove the original is hidden.** It missed the same pixel-font kana the pipeline missed, and passed while the original showed through. The coverage check uses pixels instead: the game-only frame the window capture delivered, against the drawn blocks.
5. **Picker candidates ran on every line.** A whole-window detection takes 40–140 ms of the 4 OCR cores; under another user's load it once delayed a line's OCR to 167 ms. Candidates now run after 3 s idle, at most every 30 s.
6. **Choosing an area on a static screen waited for the next idle frame** (up to 1 s). The capture thread now reads the latest frame again at once.
7. **The guard knew the translation but not the speaker name the bar draws.** On an output capture, `葵` alone would have been translated. The pipeline now records the names it sends when the capture can see the overlay.
8. **Overlay (not fixed, not this work's file):**
   - The refusal badge is not drawn in the copy view. `ctl status` reports it.
   - `OverlayEvent::Drawn` is sent only on `Done`, so streamed partial text is not in the guard until the line completes. The guard's shingle match covers the final text.

## What is not verified, or not done

- **Real sessions.**
  - Everything ran nested (cosmic-comp on Xvfb) or virtual (`kwin_wayland --virtual`), on one 1280×800 output at scale 1.
  - Not the live workstation (by rule), no HiDPI, no second monitor.
  - Games were the stimulus only: no Wine/Proton game, no real VN engine, no animated or typewriter text in the e2e. The gate's typewriter handling is covered by the vision crate's tests.
- **Per-game identity.** `Command::Game` goes out only with an app id. The stimulus has none, and the portal does not say which window was picked, so profiles were not exercised through `run`.
- **The settle for static text.** The gate always waits 150 ms (100 ms in area mode); the design wants that only for animated text.
- **GNOME, sway, niri, Hyprland** were not run with the pipeline. The capture backends exist (window capture on sway and Hyprland; the portal on GNOME), but the exit criterion names COSMIC and KDE.
- **Direct Anthropic and DeepL:** no keys, not run (unchanged from the translate report).
- **Other platforms.** `iwr-pipeline` is Linux-only for now: its capture opens the Linux backends. `iwannaread` depends on it only on Linux.
- **Copy display with a live pipeline.** Area mode was tested in place. The copy was exercised only as the output-capture fallback.
- **Load.** Each number holds at the recorded load average (2.3–5.3). One earlier trial at load 14 → 28 had one OCR read take 167 ms, and (a) p95 361 ms failed that run; it is not part of the evidence. The machine is shared.

## ROADMAP items this evidence supports

Left for the main session to tick:
- **Exit:** COSMIC and KDE, VN and in-place area, within budget, no self-OCR, no focus theft ([summary](../verification/phase1/pipeline/summary.md)).
- **Pipeline:**
  - "Capture backends …" is used end to end: ext-image-copy-capture window and output, and the portal window with the picker.
  - "Five-stage change gate": OS damage, thumbnail, settle, changed boxes reused (`ReadStats`), fuzzy dedup.
  - "OCR on `ort` … line diffs; furigana filter", on the product path.
  - "Self-OCR protection": the hash guard on every rendered string, plus window capture. The mask with the last clean pixels is not wired: in place refuses captures that see the overlay.
  - "generation-ID cancellation"; "Tier 0 offline fallback … used only on timeout" (wired; not triggered in these runs).
  - "SQLite translation memory" (hits served at once, in both modes).
- **Area mode, pipeline side:** blocks with rect and alignment, fill and text colours from the frame, `blocks` and `block_delta`, the detector's boxes as `candidates`, frames handed to the overlay. In place reads only a window capture and refuses otherwise. Fast-changing text: per-block change detection, a shorter settle (100 ms), translation-memory hits shown at once.
- **Anchor modes:** the pipeline sends `game-rect` and `source-rect`. The cover anchor was used in the VN runs.
- **Tests:** "L3: a stimulus app plus a debug-IPC end-to-end harness, and the mandatory 'OCR never reads the overlay' regression test" (window capture plus the output-capture guard control).

## Live run on the COSMIC workstation (2026-10-09)

With the user's go-ahead, the same test ran on the live COSMIC session ([`scripts/e2e/pipeline-live.sh`](../../scripts/e2e/pipeline-live.sh)). The session is cosmic-comp 1.55.3 on two monitors: DP-1 2560×1440 at 150% and HDMI-A-1 3840×2160 at 200%.

| Run | Checks | (a) shown → OCR p95 | (b) shown → first words p95 |
|---|---|---|---|
| [`live-cosmic-vn`](../verification/phase1/pipeline/live-cosmic-vn/) (final binaries; game on HDMI-A-1, 200%) | 30/30 | 265.1 ms | 288 ms (TM hits 224 ms) |
| earlier pass, game on DP-1 (150%) | 30/30 | 226 ms | 240 ms (TM hits 222 ms) |
| [`live-cosmic-area`](../verification/phase1/pipeline/live-cosmic-area/) (final binaries; game on HDMI-A-1) | 32/32 | 153.3 ms | 157 ms |
| earlier pass, game on DP-1 | 32/32 | 165 ms | 169 ms |

It differs from the nested test in four ways:
- **Keys instead of clicks.** The live compositor has a virtual keyboard but no virtual pointer, so lines advance with Enter, and the area is set with `ctl area`.
- **Focus.** `iwr-cosmic-activate` focuses the game the way the dock does, and keys are sent only while the game reports focus.
- **Isolation.** Settings, the translation memory and the control socket are private to the run.
- **Screenshots** are cropped to the game's monitor.

What the earlier live attempts found:
- **The overlay stayed on the first monitor.** The game was full screen on HDMI-A-1, but the overlay's surface stayed on DP-1. The bar showed on the wrong screen, and once it covered the game's dialogue box it vanished: the user reported "at some point translation UI disappeared". Fixed in `overlay.rs`: the bar is placed on the game's monitor, and every placement change hands the surface to the monitor under its content. `area.sh` on two-monitor sway now checks this; three of its four new checks fail without the fix.
- **The report mixed coordinate spaces.** It compared global block rects with window-relative glyphs, which agree only for a game at 0,0. Fixed.
- **People spoil runs.** A person clicking during a run sends clicks to the overlay and the game, and clicks after it add lines to the log. The script now closes the game before scoring, and runs are done with nobody at the desk.

## On KDE Plasma, in a VM (2026-10-09)

No KDE Plasma machine is available, so the user asked for a VM. [`scripts/vm/kde/`](../../scripts/vm/kde/) builds a NixOS guest from the flake's nixpkgs (`nixosConfigurations.kde-test-vm`) and runs it headless under QEMU:
- the desktop: Plasma 6.7.5 with SDDM autologin; KWin composites with OpenGL on llvmpipe;
- portals: xdg-desktop-portal-kde, with PipeWire;
- access: SSH on localhost;
- files: the host's `/nix/store` and the repository (read-only) are mounted.

The same live script runs inside it (`IWR_LIVE_DESK=kde`). The differences from COSMIC:
- **Input.** KWin's fake input gives a pointer, so lines advance with real clicks through the overlay.
- **Capture** is the ScreenCast portal, whose picker the test clicks.
- **Screenshots** come from Spectacle.

| Run | Checks | (a) shown → OCR p95 | (b) shown → first words p95 |
|---|---|---|---|
| [`live-kde-vn`](../verification/phase1/pipeline/live-kde-vn/) | 31/31 | 234 ms | 267 ms (TM hits 221 ms) |
| [`live-kde-area`](../verification/phase1/pipeline/live-kde-area/) | 33/33 | 146 ms | 164 ms |

The first VM area run failed `candidates_sent`. The OCR thread tries to offer picker candidates 3 s after it starts. Behind the portal's picker no frame had arrived yet, and that empty attempt still took the "offered" flag and the 30 s cooldown, so no candidates came for half a minute. Fixed in `ocr.rs`: nothing is taken until there is a frame. The new test, `candidates_follow_a_late_first_frame`, fails without the fix.

## Re-check after the settings sheet and themes (2026-10-09)

The overlay changed after these runs: the settings sheet, and themes that recolour the chrome. The default theme draws exactly the colours used before (unit test `the_default_theme_keeps_the_original_overlay_colours`; the panel goldens are unchanged). The two OPUS-MT runs were repeated on commit `dd0bd6d` to confirm:
- `cosmic-vn`: 26/26 checks; (b) line shown → first words p95 223 ms (222 ms before);
- `cosmic-area`: 29/29 checks; p95 155 ms (150 ms before, within load noise).

The committed evidence is still the earlier run.

After the last pipeline change (picker candidates after a late first frame, commit `2cb4349`), the final release binaries were run again. Nested `cosmic-vn` passed 26/26 and nested `cosmic-area` 29/29, with `candidates_sent` and the latency budget passing. The KDE VM runs above already used those binaries, and the live COSMIC pair was then run again on them (the table above: 30/30 and 32/32, the game on the second monitor this time).

## Reproduce

```sh
nix develop -c cargo build --release -p iwannaread -p iwr-stimulus -p iwr-pipeline-report
nix develop -c cargo build -p iwr-wl-input                        # KWin grants fake input to the debug binary
(cd spikes/capture/portal-persist && nix develop ../../.. -c cargo build --release)   # iwr-kwin-shot (KDE)
# Sugoi-14B for the *-llama runs (model from the main checkout's .cache/models):
nix shell github:NixOS/nixpkgs/<flake.lock nixpkgs rev>#llama-cpp-vulkan -c llama-server \
  -m <main>/.cache/models/sugoitoolkit__Sugoi-14B-Ultra-GGUF/Sugoi-14B-Ultra-Q4_K_M.gguf \
  --alias sugoi-14b-ultra-q4km --host 127.0.0.1 --port 18474 -ngl 999 -c 8192 -np 1 -fa auto --jinja &
IWR_LLAMA_URL=http://127.0.0.1:18474/v1 IWR_ENV_FILE=<main>/.env \
  nix develop -c scripts/e2e/pipeline-all.sh              # all 9 runs, ~25 min, displays 201-209
nix develop -c scripts/e2e/pipeline.sh cosmic 201 /tmp/x vn   # one run (kde; area; guard; IWR_TRANSLATOR=llama|openrouter)
nix develop -c cargo test -p iwr-pipeline                  # unit tests + the headless pipeline test (models and fonts needed)
```

## Evidence (`docs/verification/phase1/pipeline/`)

| File | What it shows |
|---|---|
| `summary.md`, `overview.png` | Every run: checks, latency, load; a row of screenshots per run |
| `checks.txt` | fmt, clippy, workspace tests, deny; the mutation check; the existing overlay and area suites |
| `<run>/report.md`, `report.json` | The budget table, every check with its details, every line (OCR, speaker, translation, stage times) |
| `<run>/results.json` | The script's checks plus the report |
| `<run>/NN-*.png` | One screenshot per line or lyric; the picker; the paused state; the KDE portal picker (`00b`) |
| `<run>/events.jsonl` | Debug events (all stages, on `CLOCK_MONOTONIC`) |
| `<run>/pipeline.jsonl` | The pipeline log: OCR lines and timings, guard rejections, translations (translator, fallback, timing, cache, cost), blocks |
| `<run>/game.jsonl` | The stimulus: `line_shown`, pointer and key presses, block rects |
| `<run>/steps.jsonl`, `status.jsonl`, `overlay.jsonl` | The overlay's status after each step, and its log |
| `<run>/meta.json` | Desktop, engine, build profile, CPU pinning, load average at start and end, clicks and keys |
