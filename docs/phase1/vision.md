# Phase 1 · `iwr-vision`

The S2 OCR spike turned into the product crate `crates/vision`: local OCR engines on ONNX Runtime, OCR fusion, the change gate's stages 1–5 as library pieces, and self-OCR protection, with tests and evidence. The pipeline wiring (capture → gate → OCR → translate) is the integrator's; [Integration notes](#integration-notes) says how.

## Verdict

- **Engines work and match the spike exactly.** PP-OCRv6 (tiny detector + small recogniser) produces the same lines, text and boxes, as S2's `OAROCR` pipeline on **360/360** crops of `ocr-synth-v1`, and meikiocr on **240/240** Japanese crops, although detection and recognition now run as separate calls.
- **Latency is unchanged from S2.** One `TextReader::read` per crop on 4 pinned cores takes **p50 19.1 ms, p95 49.9 ms** (S2: 19.3 / 50.3 ms) for PP-OCRv6, and meikiocr 31.7 / 50.0 ms.
- **Every S2 CER gate passes on the full 40-crop buckets.** A new furigana-filter default cuts PP-OCR's ja-ruby CER from 3.9% to **0.72%**, with no other bucket worse.
- **The fake game is read exactly.** `tools/stimulus`'s dialogue box, rendered headlessly at 1× and 2×, OCRs to `葵` + `雨がやっと止んだね。川沿いを歩いて帰ろうか？`. Its line typed out one glyph per 50 ms is held by the change gate for 1.05 s, past the 1 s cap, until it is complete.
- Open items are listed under [What is not done](#what-is-not-done-or-differs-from-the-plan).

## Public API

All in `iwr_vision` (`crates/vision/src`). Rustdoc on each item has the details.

| Module | Main items | What it is for |
|---|---|---|
| crate root | `OcrEngine` trait: `id`, `detect`, `recognize_boxes`, `recognize` (default: detect + recognise + reading order); `TextBox`, `OcrLine`, `OcrHints`, `OcrError`, `StubOcr` | The engine interface. `recognize_boxes` reads caller-supplied rectangles too (`TextBox::from_rect`) |
| `pixels` | `ImageView` (borrowed, stride, `PixelFormat`: `Gray8`, `Rgb8`, `Rgba8`, `Bgra8`, `Bgrx8`), `ImageViewMut`, `OwnedImage`, `PixelRect`, `ImageError`, `iou` | Frames in the compositor's own layout. `validate()` makes malformed buffers an error, never a panic. `crop()` is zero-copy |
| `engines` | `PpOcr::new(PpOcrVariant::{General, Korean}, &PpOcrPaths, &EngineOptions)`; `MeikiOcr::new(&MeikiPaths, &EngineOptions)` (feature `meiki`); `EngineOptions { intra_threads, allow_spinning }`; `PpOcrPaths::{from_dirs, from_cache}`, `MeikiPaths::from_cache`, `cached_repo_dir`, `read_dictionary` | Explicit model file paths. Defaults: `min(4, CPUs)` intra-op threads, spinning off, a private rayon pool of the same size |
| `reader` | `TextReader::{new, with_options, read, read_regions, recognize_rects}`, `ReaderOptions`, `OcrFrame { lines, changes, furigana, stats }`, `ReadStats` | Stage 4. With the previous `OcrFrame` it reuses lines whose box and pixels did not change and recognises only the rest. `read_regions` detects only inside given rectangles; `recognize_rects` recognises given rectangles as lines with no detection |
| `fusion` | `reading_order`, `reading_order_indices`, `looks_vertical`; `FuriganaFilter { ratio, require_adjacent_base, keep_kanji_lines }` with `::default()`, `::S2`, `::for_engine(id)`; `LineHistory`, `LineChange::{Unchanged, Grown, New}`, `diff_lines` | Engine-agnostic post-processing |
| `gate` | `ChangeGate<F: GateFrame>::{observe(now, frame, damage), tick(now), next_deadline(), reset(), set_roi()}`, `GateDecision::{Skip, Wait, Settled(F)}`, `Damage::{Unknown, Rects}` (`from_capture`), `GateConfig`, `GateStats` | Stages 1–3, deterministic, driven by explicit timestamps, never sleeps |
| `dedup` | `Dedup::{check, remember, check_and_remember}` with `DedupConfig` (0.65 alphabetic, 0.55 CJK, 20 lines); `similarity`, `jaro`, `dice`; `DedupVerdict` | Stage 5 |
| `selfocr` | `SelfOcrGuard::{record, verdict, is_self, filter}` | Hashes of every string the overlay rendered; rejects OCR lines that match |
| `mask` | `OverlayMask::apply(&mut ImageViewMut, &[Rect]) -> MaskReport` | Replaces overlay rectangles with the last clean pixels |
| `thumbnail` | `thumbnail`, `downscale`, `changed_pixels`, `changed_mask`, `mean_abs_diff`, `max_abs_diff` | The 64 px stage-2 thumbnail (CPU) |
| `text`, `metrics` | `nfkc`, `comparison_key`, `dominant_script`, `join_lines`; `levenshtein`, `score`, `Score::cer` | Normalisation shared by diff, dedup and guard; CER as S2 defined it |

### How the pieces behave

- **Engines.** `PpOcr` replicates the `OAROCR` pipeline step for step:
  1. DB detection with the detector's `inference.yml` thresholds (0.2 / 0.4 / unclip 1.4), never downscaling dialogue crops (short side at least 64 px, long side at most 4000 px);
  2. boxes sorted top to bottom, then left to right within 10 px;
  3. quadrilaterals cropped, rectified and rotated when 1.5× taller than wide;
  4. crops sorted by aspect ratio and recognised in batches of 4.

  Tracing spans `preprocess`, `ocr.detect` and `ocr.recognize` (`iwr_core::spans`) are emitted. `MeikiOcr` is the S2 port, with its three sessions behind mutexes so the engine is `Sync`.
- **Line reuse (`TextReader::read` with a previous frame).** A detected box reuses a previous line's text when both of these hold:
  - its edges are within a quarter of the line height of the previous box;
  - a 24 px-high grayscale fingerprint of the previous box, widened by half a line height along the text, still matches: max difference ≤ 32 and mean ≤ 2.5.

  Typewriter text that grows by one glyph changes the fingerprint, so the line is recognised again (unit test with a 4 px glyph; real-text test below).
- **Line diff (owocr-style, studied, not copied: owocr is GPL-3.0).**
  - Lines are compared by `comparison_key`: NFKC, lowercase, small kana folded to full size, punctuation and spaces dropped.
  - A line is `Unchanged` if its key occurs in the previous frame's text, or, for line recovery, in the frame before.
  - It is `Grown` if a previous line is a prefix of it, otherwise `New`.
- **Furigana filter.** A line is dropped when it is thinner than `ratio` × a line it sits right above (right of, for columns), and contains no kanji. The ratio is 0.85 for PP-OCR's padded DB boxes and 0.75 for meikiocr's tight boxes (`FuriganaFilter::for_engine`). Ruby is kana by definition, so a line with a kanji (real text, or a speaker name such as 「葵」) is never dropped. Tiny ruby that OCR misreads as `U` or `い1` still is. `FuriganaFilter::S2` is S2's rule: 0.75 × the character-weighted median thickness.
- **Change gate.** Stages and defaults:

  | Stage | Rule | Default |
  |---|---|---|
  | 1 | Damage rectangles that all miss the ROI skip the frame without reading pixels | — |
  | 2 | A change is at least one thumbnail pixel moving by more than `pixel_threshold` against the last frame read. One new glyph in a 1600 px box moves one thumbnail pixel by 50+ levels but the mean by under 0.1, so the mean is not the criterion | 16 |
  | 3 | `Settled` after `settle` of quiet, or `max_wait` after the change began. While the changed area keeps growing (typewriter), the cap stretches up to `typewriter_max_wait` | 150 ms, 1 s, 3 s |

  - A change that reverts to the content already read before settling is skipped (a flicker).
  - `next_deadline()` tells the caller when to `tick()` if no frame arrives.
  - Timestamps that go backwards are clamped to the latest one.
- **Dedup.** Similarity is the mean of Jaro and character-bigram Dice on the comparison keys, as described for Translumo. The threshold is 0.55 when both lines are CJK and 0.65 otherwise, so the decision is symmetric. 20 lines are kept; there is no time limit by default (Translumo uses 3 s; `DedupConfig::ttl`).
- **Self-OCR guard.** It keeps, per rendered string, a hash of the normalised whole string and of its 4-character shingles; the text itself is not stored. An OCR line is rejected on an exact match, or when ≥ 60% of its shingles come from one rendered string. That catches wrapped pieces of the overlay with a few OCR errors.
- **Mask.** A clean plate, refreshed from every frame outside the overlay rectangles, fills the pixels under them. Pixels never seen uncovered get the mean colour of a 2 px ring around the rectangle and are counted in `MaskReport::unknown_pixels`.

## Measurements

The command is `nix develop -c crates/vision/scripts/bench.sh`; it builds, runs and writes everything under `docs/verification/phase1/vision/`.

- **What is timed:** one `TextReader::read` per crop, the product path: conversion to RGB, detection, recognition, fingerprints, furigana filter, reading order and diff.
- **Settings:** `taskset -c 0-3` (four distinct physical cores of the Ryzen AI Max+ 395), 4 intra-op threads, spinning off.
- **Passes:** 10 untimed warm-up calls, then 3 passes. The 1-minute load average was 7.1–8.7 from other users of the shared machine; per-run values are in `results.md`.
- **Determinism:** text was identical across passes in every run.

### Latency, ms per crop

| Engine | Crops | Min. over passes p50 / p95 | First pass p50 / p95 | Detection p50 / p95 | Recognition p50 / p95 | CPU ms per crop p50 | S2, same engine: min. p50 / p95, first p95, CPU |
|---|---|---|---|---|---|---:|---|
| `ppocr-v6` (tiny det + small rec) | all 360 | **19.1 / 49.9** | 19.8 / 54.0 | 4.9 / 12.5 | 14.0 / 40.4 | 59 | 19.3 / 50.3, 51.3, 60 |
| `ppocr-v6-korean` (tiny det + Korean rec) | 120 (ko-clean, en-clean, en-outline) | 18.2 / 32.4 | 19.1 / 38.1 | 4.5 / 11.0 | 14.0 / 29.7 | 56 | S2 used the *small* detector over all 360: 23.4 / 58.5 |
| `meikiocr` (960×544) | 240 (Japanese buckets) | 31.7 / 50.0 | 32.0 / 52.1 | 21.5 / 24.3 | 10.3 / 26.3 | 84 | 31.6 / 47.0, 47.2, 84 (over all 360 crops) |

- The fusion work costs nothing measurable: PP-OCR's p50 and p95 match S2's `Engine::ocr` timings within 0.4 ms.
- **The first detection/recognition split for PP-OCR (S2 had none):** recognition is about three quarters of the time. That is what reusing unchanged lines saves.
- The fake game's dialogue box (922×160 px at 1×) reads in **25.3 ms** (detection 5.9, recognition 19.3), and 45.8 ms at 2×.
- Reusing lines: the next stimulus line, with the speaker unchanged, recognised 1 box and reused 1, in 31.7 ms in a debug build. On ja-clean-0000 read twice, the second read recognised 0 of 3 boxes.

### CER per bucket (%)

The product defaults, through `TextReader` (furigana filter for Japanese), on all 40 crops per bucket of `ocr-synth-v1`:

| Bucket | `ppocr-v6` | S2, same pipeline | S2 CI gate | `ppocr-v6-korean` | `meikiocr` | S2 meikiocr |
|---|---:|---:|---:|---:|---:|---:|
| ja-clean | 0.27 | 0.3 | 1.0 | — | 2.47 | 2.6 |
| ja-outline | 1.77 | 1.8 | 3.0 | — | 1.62 | 1.6 |
| ja-ruby | **0.72** | 3.9 | 6.0 | — | 1.59 | 1.4 |
| ja-pixel | 1.54 | 1.6 | 2.5 | — | 4.87 | 4.9 |
| ja-vertical | 8.33 | 8.3 | 12.5 | — | 16.03 | 16.2 |
| ja-typewriter | 2.14 | 2.1 | 3.5 | — | 2.85 | 3.3 |
| en-clean | 0.12 | 0.1 | 1.0 | 0.40 | — | — |
| en-outline | 0.38 | 0.4 | 1.0 | 1.15 | — | — |
| ko-clean | (94, no Hangul) | — | 7.0 | **4.28** (1.11 ignoring spaces) | — | — |

- The Korean variant with the tiny detector does better than S2's small-detector pipeline (4.6%, 1.1% ignoring spaces), so the default bundle needs no small detector. That is S2's 36 MB bundle: tiny detector, small recogniser and Korean recogniser.
- Its remaining errors are dropped spaces after punctuation (`보름달이네.다음`), as in S2 ([`10-…ko-clean-0001.png`](../verification/phase1/vision/10-vision-ppocr-v6-korean-ko-clean-0001.png)).

### Furigana filter: why the default changed

[`furigana-filters.md`](../verification/phase1/vision/furigana-filters.md) re-scores the same recognised lines under nine filters. Extract, Japanese CER %:

| Filter | Engine | ja-clean | ja-outline | ja-ruby | ja-pixel | ja-vertical | ja-typewriter |
|---|---|---:|---:|---:|---:|---:|---:|
| S2: 0.75 × median | PP-OCR | 0.27 | 1.77 | 3.89 | 1.62 | 8.33 | 2.14 |
| 0.85 × adjacent base, no kanji (**PP-OCR default**) | PP-OCR | 0.27 | 1.77 | **0.72** | 1.54 | 8.33 | 2.14 |
| 0.85 × adjacent base, kanji lines droppable too | PP-OCR | 1.54 | 3.61 | 0.65 | 5.68 | 10.13 | 2.14 |
| S2: 0.75 × median | meikiocr | 2.61 | 1.62 | 1.44 | 4.87 | 16.24 | 3.28 |
| 0.75 × adjacent base, no kanji (**meikiocr default**) | meikiocr | 2.47 | 1.62 | 1.59 | 4.87 | 16.03 | 2.85 |

- **Without the no-kanji rule, a 0.85 ratio drops real text.** Whole lines such as `庭の紫陽花が雨に濡れて光っている。` (ja-outline-0008) and `「次の町までは歩いて三日かかるぞ。` (ja-pixel-0034) sit right above a slightly taller line.
- **Requiring kana-only lines (owocr's rule) was tried first.** It keeps tiny ruby misread as Latin or digits (`U`, `い1`, `41`) and scored 2.52% on ja-ruby.
- **meikiocr is slightly worse on ja-ruby with its default** (1.59 vs 1.44): it misread two ruby runs as `埓ん` and `指モ`, which the kanji rule keeps. It is better on clean, vertical and typewriter text.
- **Both ratios were tuned on this synthetic set,** like S2's 0.75. They must be re-checked on real screenshots.
- **The fake game's speaker name is not a test of the kanji rule.** The single-glyph box of `葵` measures 28 px against the line's 31 px (0.90), so every filter keeps it. The protection is covered by a unit test with synthetic boxes only.

## Tests

| Where | What | Count |
|---|---|---:|
| `crates/vision/src/**` (unit) | Pixels and formats, thumbnail, gate (typewriter, cap, flicker, damage, clock), dedup (Jaro/Dice reference values, TTL, capacity), selfocr, mask, fusion, diff, reader with a scripted fake engine (reuse, changed line only, 4 px typewriter growth, regions, rects), PP-OCR box sorting and dictionary parsing, meikiocr NMS and BGR | 69 (+3 with `meiki`) |
| `crates/vision/tests/invariants.rs` (proptest) | **Gate never `Settled` < 150 ms after the change began**, and only after 150 ms of quiet unless the 1 s cap passed; `Settled` carries the latest frame; deadlines never in the past; liveness; determinism; unchanged content is only ever skipped. **Dedup similarity symmetric** and in [0, 1], self-similarity 1; Levenshtein is a metric; reading order is a permutation independent of input order; furigana split partitions and never drops kanji; a frame diffed against itself is unchanged; rendered text is always self; masking restores the clean frame; pixel rects stay inside the image. Plus a fixed sequence proving the gate harness sees Settled, capped and Skip | 13 |
| `crates/vision/tests/ocr_models.rs` (models) | S2 CER gates on the 18 committed samples and on the full 360-crop set; dictionary sizes (18,708 + 2 and 11,945 + 2, with kana and Hangul); line diff and `recognize_rects` on real text (second read reuses 3/3; one line painted over → only it is recognised); self-OCR guard on a real OCR'd English crop; BGRA input reads exactly as RGB; meikiocr within gates derived from S2's own figures (feature `meiki`) | 6 (+1) |
| `tools/stimulus/tests/ocr_dialogue.rs` | The fake game rendered with `iced_test` (the binary's own `Game::view`, wgpu) at 1× and 2×: dialogue crop reads `葵` + the line exactly; typewriter frames through `ChangeGate` → one `Settled`, 150 ms after the last glyph, never capped → OCR of the complete line → same frame skipped → next line `[Unchanged, New]` with 1 box reused | 2 |

A mutation check: changing the settle comparison to `settle / 2` makes `gate_invariants_hold` fail ("settled 85ms after the change"). The change was reverted.

The committed samples are 2 crops per bucket, while S2's gates are defined on 40. Two crops exceed their bucket's gate on their own:

- `ja-outline-0030` (4 edits: `【？？？】` read as `[???]`, `撫で` as `撫て`, `「` as `『`);
- `ja-typewriter-0000` (1 edit: the half-faded next glyph `け`, which the label excludes by design).

The spike produced the same outputs. The test holds these two crops to the spike's exact edit counts (`SPIKE_ERRORS`) and every other bucket to its gate. The full-set test holds all nine buckets to their gates.

Commands (all green on this branch):

```sh
nix develop -c cargo fmt --all -- --check
nix develop -c cargo clippy --workspace --all-targets -- -D warnings
nix develop -c cargo clippy -p iwr-vision --all-targets --features meiki -- -D warnings
nix develop -c cargo test -p iwr-vision                    # 69 + 13 + 6 (≈ 20 s; the full set takes ≈ 15 s of it)
nix develop -c cargo test -p iwr-vision --features meiki   # + meikiocr tests
nix develop -c cargo test --workspace
nix develop -c cargo deny check
nix develop -c crates/vision/scripts/bench.sh              # benchmark + evidence
```

- **Model-free fallback.** Tests that need models or fonts print why and pass when they are absent, unless `IWR_REQUIRE_MODELS=1`, which the bench script sets for the stimulus test.
- **Where models come from.** Models are found through `$IWR_MODELS_DIR`, or the nearest `.cache/models` above the crate, which also covers worktrees under `.claude/worktrees/`.
- **The synthetic set** is `.cache/eval/ocr-synth-v1`, regenerated by S2's `synth-ocr generate` command.

## Evidence

In `docs/verification/phase1/vision/`, produced by `crates/vision/scripts/bench.sh`. I looked at every image. Boxes are green for kept lines and orange for lines the furigana filter dropped. Under each crop: ground truth (red) and recognised lines with confidence (green, or orange for dropped).

| File | What it shows |
|---|---|
| `00-vision-stimulus-scene.png` | The fake game rendered headlessly by `iced_test` at 1×: gradient scene, dialogue box with `葵` and the line (256-colour quantised, so the gradient shows dithering) |
| `01-…stimulus-dialogue-scale1.png`, `02-…scale2.png` | Its dialogue crop at 1× and 2×: two boxes on the name and the line, both read exactly, CER 0/23 |
| `03-vision-ppocr-v6-ja-clean-0007.png` | A 4-line box detected as 6 lines in reading order, CER 0/79 |
| `04-vision-ppocr-v6-ja-ruby-0001.png` | S2's furigana failure case, now right: `U` (misread ruby), `ねむ` and `かいふく` dropped, CER 0/30 (S2's filter kept `ねむ` and `かいふく`) |
| `05-vision-ppocr-v6-ja-ruby-0005.png` | Six ruby runs dropped, including single-kana `と` and `う`; CER 0/53 |
| `06-vision-ppocr-v6-ja-outline-0030.png` | An error case: `[???]`, `撫て`, `『`, CER 4/29 (identical to the spike) |
| `07-vision-ppocr-v6-ja-typewriter-0000.png` | An error case: the half-faded `け` is read, CER 1/16 |
| `08-vision-ppocr-v6-ja-vertical-0010.png` | Three vertical columns read right to left, CER 0/18 |
| `09-vision-ppocr-v6-en-outline-0007.png` | Outlined English over a busy background, CER 0/82 |
| `10-vision-ppocr-v6-korean-ko-clean-0001.png` | Korean variant: spaces after punctuation dropped, CER 3/64 |
| `11-vision-meikiocr-ja-ruby-0001.png` | meikiocr with its default filter: ruby (misread `T`, `われ`) dropped, CER 0/30 |
| `12-vision-meikiocr-ja-pixel-0000.png` | An error case: meikiocr's detector returns a second, nested box inside the third line, so `「貨が足りないよ` is read twice, CER 11/60 (identical to the spike) |
| `results.json`, `results.md` | Latency (first pass, minimum over passes, detection/recognition split, CPU time) and CER per bucket for the three engines; load averages; comparison with the spike per bucket |
| `furigana-filters.md` | ja-* CER under nine filter variants, per engine |
| `samples-ppocr-v6.jsonl`, `samples-ppocr-v6-korean.jsonl`, `stimulus-ppocr-v6.jsonl` | Per-crop results (lines, boxes, timings, scores) for the committed samples and the stimulus crops |
| `stimulus-gate-trace.jsonl` | The gate's decision for each typewriter frame: `wait` for every glyph from 0 to 1050 ms, `settled` at 1200 ms, `skip` at 1250 ms |

The per-crop results for the full set are 300–400 KB per engine and stay in `.cache/bench/vision/` (gitignored).

## What is not done, or differs from the plan

- **The stage-2 thumbnail is CPU only.** The design report puts the downscale on the GPU; the CPU version costs one pass over the ROI.
- **The detector input is still not capped** (S2 finding 6). The long side is limited only at 4000 px. Large 4K dialogue boxes have not been measured.
- **No vertical route to manga-ocr** (S2 finding 3). PP-OCR reads vertical text at 8.3% CER, mostly dropped vertical punctuation.
- **meikiocr's nested duplicate boxes** (image 12) are not suppressed. Containment-based box suppression in fusion would fix this crop; it has not been measured.
- **The OCR test on the fake game renders with `iced_test`, not through a compositor and a capture backend.** It is the same `Game::view` code and renderer as the binary. The capture → gate → OCR path with a real compositor belongs to the L3 end-to-end test.
- **All tuning is on synthetic data,** as in S2: furigana ratios, fingerprint thresholds, the gate's 16-level pixel threshold, the self-OCR guard's 60% / 4-gram choice, and Translumo's dedup thresholds. Nothing here was checked on real game screenshots.
- **Masking cannot see text that changes under the overlay.** The design report's signals (damage in the rectangle, a changing ring, a one-frame hide on "re-read") are pipeline work. `ChangeGate::reset` supports the re-read.
- **Not re-measured on a real laptop** (S2's open item stands).
- **ROADMAP items are not ticked.** The library pieces and their evidence exist, but the items describe the wired pipeline.

## Licences

- PP-OCRv6 and `korean_PP-OCRv5_mobile_rec` weights: Apache-2.0.
- **meikiocr weights: LGPL-3.0** (`rtr46/meiki.text.detect.v0`, `rtr46/meiki.txt.recognition.v0`). The engine code here is ours.
  - The engine is behind the `meiki` cargo feature, off by default.
  - Nothing in this crate downloads weights.
  - Bundling them needs the LGPL decision AGENTS.md mentions, and `models.toml` must record LGPL-3.0.
- New crate dependencies are permissive: oar-ocr, ort, image, rayon, serde_yaml_ng, unicode-normalization, plus proptest, imageproc, ab_glyph and libc for tests and examples.
  - oar-ocr turns on `image`'s default AVIF support, which pulls in `libfuzzer-sys`, licensed `(MIT OR Apache-2.0) AND NCSA`.
  - That crate is a never-built `cfg(fuzzing)` dependency of rav1e (`cargo tree -i libfuzzer-sys` prints nothing).
  - `deny.toml` gets a per-crate NCSA exception for it, with that explanation.

## Integration notes

- **Order per frame:**
  1. `OverlayMask::apply`, only when the capture can see the overlay;
  2. `ChangeGate::observe(frame.timestamp, frame, Damage::from_capture(&frame.damage))`, plus `tick(now)` at `next_deadline()` when no frame arrives;
  3. on `Settled(frame)`: `view.crop(&roi)`, then `TextReader::read(crop, &hints, previous.as_ref())`, keeping the returned `OcrFrame` as `previous`;
  4. `SelfOcrGuard::filter` on the lines (call `SelfOcrGuard::record` for every string the overlay draws);
  5. `Dedup::check_and_remember` on the text, then translate.

  `OcrFrame::changes` says which lines are new or grew (typewriter).
- **Capture frames:** implement `GateFrame` for `iwr_capture::Frame` in the app crate (vision does not depend on capture). Formats map 1:1 (`Bgra8`, `Rgba8`, `Bgrx8`).
- **Coordinates:** OCR boxes are relative to the image passed in. Add the ROI origin for overlay placement.
- **Threading:** `TextReader::read` is blocking CPU work (20–50 ms). Run it on a worker thread. Engines and `TextReader` are `Send + Sync` (`TextReader` is `Clone` around an `Arc`).
- **Models:** `PpOcrPaths::from_cache(root, variant)` and `MeikiPaths::from_cache(root, "960x544")` understand the documented `.cache/models/<owner>__<repo>/<revision>/` layout. The downloader can fill the structs directly instead. The dictionary is the recogniser's `inference.yml`, or a `.txt` file; `read_dictionary` validates either. Files: tiny detector `inference.onnx` + `inference.yml`; small or Korean recogniser `inference.onnx` + `inference.yml`.
- **`TextReader::new(engine)`** picks the furigana ratio for the engine. The filter runs only when the language hint is Japanese or absent.
- **`tools/stimulus`** now has a library target (`Game`, `DIALOGUE`, `DEFAULT_LINE`, `SPEAKER`). The binary's behaviour and flags are unchanged.
- **`Cargo.lock`** grows by about 1,500 lines (oar-ocr, ort, image, imageproc). Expect conflicts with other branches; regenerate rather than hand-merge.
- **`oar-ocr` 0.10 declares `rust-version = 1.95`,** while the workspace says 1.92. The pinned 1.99 toolchain builds it.
- **Workspace clippy does not enable `meiki`;** lint it separately (command above).
