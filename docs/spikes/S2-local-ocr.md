# S2 · Local OCR

**Question.** Is local OCR accurate and fast enough on desktop and laptop CPUs?

**Pass criterion** (design report, spike table): dialogue-box OCR p95 under 150 ms on a laptop CPU; per-bucket CER targets set from the 300-crop labelled set (PP-OCRv6 tiny/small, meikiocr, manga-ocr).

## Verdict: PASS, with conditions

On a 4-core laptop proxy (4 pinned Zen 5 cores, ONNX Runtime at 4 threads with spin-waiting off), these pipelines OCR a dialogue box well under the 150 ms p95 budget:

| Pipeline | p95, per-crop minimum over 3 passes | p95, first pass |
|---|---:|---:|
| PP-OCRv6 tiny detector + small recogniser | **50 ms** | 51 ms |
| PP-OCRv6 small | **57 ms** | 108 ms |
| meikiocr | **47 ms** | 47 ms |
| PP-OCRv6 small detector + Korean v5 recogniser | **59 ms** | 62 ms |

The first pass ran on a shared workstation at load average 5–19. Per-bucket CER targets are proposed [below](#proposed-per-bucket-cer-targets). The conditions:

1. **Never run ONNX Runtime with its defaults.** Use at most 4 intra-op threads, with spin-waiting off.
   - ORT's defaults (16 spinning threads) make the same models 2–6× slower at p50.
   - They burn 1.9–7.6 CPU-seconds per crop (p50) instead of 0.04–0.5. [Details below](#thread-configuration-matters-more-than-the-model).
2. **PP-OCRv6 *tiny* recognition cannot read Japanese.** Its dictionary has no kana: 6,904 characters, giving 56–66% CER on every Japanese bucket. Ship the tiny *detector* with the *small* recogniser (23 MB together).
3. **Vertical text is the accuracy gap.**
   - PP-OCRv6 reaches 7.6–8.3% CER on vertical text. 20 of PP-OCR small's 26 wrong vertical crops are dropped vertical-form punctuation only.
   - manga-ocr reaches 2.7%, but its p95 is 200 ms on vertical crops. Its ONNX export has no KV-cache decoder.
4. **PP-OCRv6 medium (p95 239 ms) and manga-ocr (p95 277 ms over all crops) fail the latency budget.** Medium is no more accurate than small here.
5. **The proxy is a fast desktop APU, not a laptop.** AMD Ryzen AI Max+ 395: Zen 5 at up to 5.19 GHz, with AVX-512. Its cores are faster than most laptop cores, so the margin (about 3×) is needed. Re-measure on a real laptop before Phase 1 exit ([limits](#limits-of-the-laptop-proxy)).

Two corrections to the design report:

- **meikiocr's model weights are LGPL-3.0, not Apache-2.0.** Only its code is Apache-2.0.
- **The proposed 0.6 furigana-filter threshold is too low** for PP-OCR's padded boxes.

---

## What was built

| Path | What |
|---|---|
| `tools/synth-ocr/` | Rust CLI (own Cargo workspace) that renders labelled dialogue-box crops in 9 buckets with deterministic per-sample seeds. Subcommands `generate`, `render`, `verify`, `sheet`, `fonts` |
| `tools/synth-ocr/scripts/fetch-fonts.sh` | Fetches the fonts, pinned, with their licence files into `.cache/fonts/` |
| `spikes/ocr-bench/` | Rust benchmark (own Cargo workspace) on `ort` 2.0.0-rc.13 and nixpkgs ONNX Runtime 1.27.1. PP-OCRv6 runs through `oar-ocr` 0.10; meikiocr and manga-ocr are implemented here. Also CER, reading order, the furigana filter, the report and evidence rendering |
| `spikes/ocr-bench/scripts/fetch-models.sh` | Downloads every model at a pinned Hugging Face revision and verifies its SHA-256 |
| `spikes/ocr-bench/scripts/thread-sweep.sh` | ORT thread and spin sweep on a 120-crop subset, pinned to 4 CPUs |
| `spikes/ocr-bench/scripts/run-bench.sh` | Full benchmark: 8 engine configurations × 3 thread configurations |
| `spikes/ocr-bench/scripts/make-evidence.sh` | Writes `results.{json,md}`, `thread-sweep.{json,md}` and the per-engine evidence images into `docs/verification/phase0/ocr/` |

Both crates are `rustfmt`-clean, pass `cargo clippy --all-targets -- -D warnings`, and pass their tests:

- synth-ocr has 10 tests, including determinism across every bucket and a check that every kanji in the bank has a reading;
- ocr-bench has 15: CER and Levenshtein, NFKC, reading order, the furigana filter, nearest-rank percentiles, dictionary sizes against the model output widths, bilinear resize and BGR order, and the no-repeat-n-gram rule.

## Exact commands

All from the repo root, in this order:

```sh
# Fonts and the synthetic set
nix develop -c tools/synth-ocr/scripts/fetch-fonts.sh
nix develop -c bash -c 'cd tools/synth-ocr && cargo build --release && cargo test --release'
nix develop -c tools/synth-ocr/target/release/synth-ocr generate --out .cache/eval/ocr-synth-v1 --per-bucket 40 --seed 20261008
nix develop -c tools/synth-ocr/target/release/synth-ocr verify --dir .cache/eval/ocr-synth-v1
#   -> "verified 360 samples, 0 mismatches"

# Models and the benchmark
nix develop -c spikes/ocr-bench/scripts/fetch-models.sh
nix develop -c bash -c 'cd spikes/ocr-bench && cargo build --release && cargo test --release'
nix develop -c spikes/ocr-bench/scripts/thread-sweep.sh .cache/bench/sweep
nix develop -c spikes/ocr-bench/scripts/run-bench.sh .cache/bench/s2-c
nix develop -c spikes/ocr-bench/scripts/make-evidence.sh .cache/bench/s2-c .cache/bench/sweep

# Re-render any sample from its stored seed, e.g.
nix develop -c tools/synth-ocr/target/release/synth-ocr render --bucket ja-ruby --seed 2394584204553388219 --out /tmp/x.png
```

`taskset` (util-linux) comes from the NixOS system path; `magick` and `jq` come from the dev shell. On this machine `run-bench.sh` took about 26 minutes and the sweep about 3.5 minutes.

## ort and ONNX Runtime: what worked

- **`ort = { version = "=2.0.0-rc.13", default-features = false, features = ["std", "ndarray", "api-27"] }`**, with the dev shell's `ORT_LIB_LOCATION` and `ORT_PREFER_DYNAMIC_LINK=1`.
  - rc.13 targets ONNX Runtime 1.28, but its `api-N` features set the C API version it requests (`ORT_API_VERSION = 17 + enabled api features`). `api-27` requests API 27, which nixpkgs' 1.27.1 provides.
  - `ldd` resolves `libonnxruntime.so.1` to `/nix/store/3rkximc0…-onnxruntime-1.27.1/lib`. The `load-dynamic` feature was not needed.
- **`oar-ocr = { version = "0.10", default-features = false }`.** Its default features download ONNX Runtime binaries. It pins `ort = "=2.0.0-rc.13"`, so Cargo feature unification gives it `api-27` too.
- **All 13 ONNX files load** (`ocr-bench inspect`). The recogniser output widths equal the dictionary size plus blank and space:
  - 6,906 for PP-OCRv6 tiny;
  - 18,710 for small and medium;
  - 11,947 for Korean.

## Models: sources, revisions, sizes, licences

`fetch-models.sh` downloads into `.cache/models/<org>__<repo>/<revision>/` and checks each LFS file against the SHA-256 the Hub reports. The full manifest, including the small config files, is in `.cache/models/MANIFEST.tsv`.

| Repo | Revision | File | Size | SHA-256 | Licence |
|---|---|---|---:|---|---|
| PaddlePaddle/PP-OCRv6_tiny_det_onnx | `2ba1506c0380` | `inference.onnx` | 1.8 MB | `193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8` | Apache-2.0 |
| PaddlePaddle/PP-OCRv6_tiny_rec_onnx | `2612ab37152a` | `inference.onnx` | 4.5 MB | `9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6` | Apache-2.0 |
| PaddlePaddle/PP-OCRv6_small_det_onnx | `28fe5895c24f` | `inference.onnx` | 9.9 MB | `d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e` | Apache-2.0 |
| PaddlePaddle/PP-OCRv6_small_rec_onnx | `b8f84f0b80c5` | `inference.onnx` | 21.2 MB | `5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634` | Apache-2.0 |
| PaddlePaddle/PP-OCRv6_medium_det_onnx | `61323801669c` | `inference.onnx` | 62.0 MB | `eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1` | Apache-2.0 |
| PaddlePaddle/PP-OCRv6_medium_rec_onnx | `50c7eacafc52` | `inference.onnx` | 76.6 MB | `9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba` | Apache-2.0 |
| PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx | `5c6f574b8e22` | `inference.onnx` | 13.4 MB | `92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08` | Apache-2.0 |
| rtr46/meiki.text.detect.v0 | `a9cffa4f60cb` | `meiki.text.detect.v0.1.960x544.onnx` | 14.5 MB | `40b6a016667745cae7d3055929ae3b8b1e7716aac795f5904cd3c2c7c3b8404b` | **LGPL-3.0** |
| rtr46/meiki.text.detect.v0 | `a9cffa4f60cb` | `meiki.text.detect.v0.1.320x192.onnx` | 14.1 MB | `8cdc5daa5c13a5f93adb40ee2e53ad1a3d2f7e372584c5c665b038adeb74ae6d` | **LGPL-3.0** |
| rtr46/meiki.txt.recognition.v0 | `a28cf5874dc2` | `meiki.text.rec.v0.960x32.onnx` | 18.6 MB | `3e96bc772fbee9717e536a6353032bb944c3382dd2f6960ef4890decda43b000` | **LGPL-3.0** |
| rtr46/meiki.txt.recognition.v0 | `a28cf5874dc2` | `meiki.text.rec.v0.vertical.32x480.onnx` | 12.9 MB | `2c2a83a23bc3b7e6c63962175f507ecc6c5e85cc174f17bdec37d9bbd0bf895a` | **LGPL-3.0** |
| onnx-community/manga-ocr-base-ONNX | `f9023406bb2f` | `onnx/encoder_model.onnx` | 343.4 MB | `df35f64c2400ea860c70a2d06f2a1f99892374a78c89fcf35308076557a3863f` | Apache-2.0 |
| onnx-community/manga-ocr-base-ONNX | `f9023406bb2f` | `onnx/decoder_model.onnx` | 117.4 MB | `31ca14d6dee6b3966144e128d0481d5a91f5083cbced81fe7a9571713fa50cd4` | Apache-2.0 |
| kha-white/manga-ocr-base | `aa6573bd10b0` | `vocab.txt` | 24 KB | `344fbb6b8bf18c57839e924e2c9365434697e0227fac00b88bb4899b78aa594d` | Apache-2.0 |

Licence notes:

- **meikiocr models: LGPL-3.0.** Both Hugging Face model cards declare `license: lgpl-3.0`. The meikiocr *code* (github.com/rtr46/meikiocr, commit `52aa607`) is Apache-2.0, and the design report took that licence for the models too.
  - LGPL-3.0 is not NC and permits redistribution, so the models were benchmarked.
  - Bundling them brings LGPL obligations: ship the licence text, and let users replace the model.
  - That needs a decision, and `models.toml` must record LGPL-3.0.
- **manga-ocr: Apache-2.0.** The onnx-community export declares Apache-2.0 and `base_model: kha-white/manga-ocr-base`, which is also Apache-2.0. The export has no tokenizer files, so `vocab.txt` comes from the upstream repo at a pinned revision. This settles the design report's "re-export licence unverified" for this export.
- **Not used:** `l0wgear/manga-ocr-2025-onnx`, which declares no licence. No NC model was downloaded.
- **Sizes:** the design report's figures hold. PP-OCRv6 tiny det+rec is 6.2 MB, small is 31.0 MB, manga-ocr is 461 MB.

## The synthetic set: `ocr-synth-v1`

`synth-ocr` is modelled on manga-ocr's synthetic generator, but renders natively in Rust rather than through HTML:

- **rustybuzz** shapes the text. Vertical shaping applies `vert`, so 「」、。 take their vertical forms.
- **ttf-parser** provides the glyph outlines.
- **tiny-skia** draws fills, outlines, shadows, panels and backgrounds.

Each crop is a dialogue box with 1–4 lines, and 35% of multi-line boxes start with a speaker name.

| Bucket | What it renders |
|---|---|
| `ja-clean` | horizontal Japanese on a plain dark or light panel over a soft scene background |
| `ja-outline` | white text with a 2, 2.5 or 3 px dark outline over a busy, noisy background (40–120 random shapes, stripes, per-pixel noise); 25% have a faint panel |
| `ja-ruby` | as clean, plus furigana (0.45–0.55× size) over a random 60% of the annotated kanji words |
| `ja-pixel` | DotGothic16 at its native 16 px without anti-aliasing in a retro double-border window, upscaled 1×/2×/3× nearest-neighbour |
| `ja-vertical` | right-to-left columns in a white speech bubble on a grey page (55%), or on a dark NVL panel |
| `ja-typewriter` | partially revealed text, 15–92% of the characters drawn. Half the samples add the next glyph mid-fade (alpha 0.12–0.35); it is excluded from the label |
| `en-clean`, `en-outline` | English, styled like the Japanese clean and outline buckets |
| `ko-clean` | Korean, styled like clean |

- **Text:** an original sentence bank in `tools/synth-ocr/src/bank.rs`:
  - 121 Japanese lines, every kanji word annotated as `{漢字|かんじ}` (a test enforces this);
  - 60 English lines;
  - 55 Korean lines;
  - speaker names.

  No game text is used.
- **Sizes and augmentations:** font sizes 16–48 px; crops 64–1514 px wide. Augmentations are down/up resampling (DPI scaling), blur, Gaussian-like noise and JPEG at quality 55–92.
- **Reproducibility:**
  - Each sample's seed is derived from the master seed (20261008), the bucket and the index with SplitMix64, and stored in its label.
  - The tool uses its own xoshiro256\*\* PRNG, so seeds stay valid across `rand` upgrades.
  - `synth-ocr verify` re-renders all 360 crops from their seeds and compares SHA-256: **0 mismatches**. It was re-run after the final `cargo fmt` rebuild.
- **Labels** (`labels.jsonl`, one line per crop):
  - `text` (base text, no furigana) and `text_with_furigana` (each furigana line placed before its base line);
  - per-line ink boxes; per-ruby base and reading boxes;
  - font id, file, face index, `wght` axis value, licence, source and SHA-256;
  - size, style, augmentations and the PNG's SHA-256.
- **Volume:** 40 crops × 9 buckets = **360 crops** in `.cache/eval/ocr-synth-v1/` (gitignored, 42 MB). Lines per crop: 92 × 1, 118 × 2, 101 × 3, 49 × 4. 21 font variants are used. Generation takes 3.5 s.

### Fonts

| Font | Licence | Source |
|---|---|---|
| Noto Sans CJK JP and KR, variable (wght 400/500/700) | OFL-1.1 | nixpkgs `noto-fonts-cjk-sans` 2.004, via `nix build --inputs-from .` (the flake's nixpkgs) |
| Noto Serif CJK JP and KR, variable (wght 500/700) | OFL-1.1 | nixpkgs `noto-fonts-cjk-serif` 2.003 |
| DotGothic16 (pixel font) | OFL-1.1 | google/fonts@`2eb0b48d` |
| M PLUS Rounded 1c Regular/Bold | OFL-1.1 (the directory has `METADATA.pb` `license: "OFL"` but no `OFL.txt`) | google/fonts@`2eb0b48d` |
| Kosugi Maru | Apache-2.0 | google/fonts@`2eb0b48d` |
| Zen Maru Gothic Medium/Bold; Klee One SemiBold | OFL-1.1 | google/fonts@`2eb0b48d` |
| Lato Regular/Bold | OFL-1.1 | google/fonts@`2eb0b48d` |
| Nanum Gothic Regular/Bold; Nanum Myeongjo; Do Hyeon | OFL-1.1 | google/fonts@`2eb0b48d` |

Licence files and SHA-256s are recorded in `.cache/fonts/MANIFEST.tsv` and in every label.

### Synthetic-set evidence

- **[`samples/`](../verification/phase0/ocr/samples/):** two crops per bucket, with their label lines (`labels.jsonl`) and the set's `manifest.json`. Each PNG's SHA-256 matches its label.
  - Outline buckets use samples 0010/0030 and 0007/0015, because samples 0000/0001 encode to 330–660 KB.
  - The largest committed sample is 280 KB.
- **[`01-synth-sheet-ja-a.png`](../verification/phase0/ocr/01-synth-sheet-ja-a.png):** ja-clean, ja-outline, ja-ruby, ja-pixel and ja-vertical samples. Label boxes are drawn in red and furigana boxes in blue, with the ground truth printed under each crop. I checked the image: the red boxes sit on the ink of each line and the blue boxes on the furigana.
- **[`02-synth-sheet-b.png`](../verification/phase0/ocr/02-synth-sheet-b.png):** the same for ja-typewriter (a partial "「HPが残り少"), en-clean, en-outline and ko-clean.

## Method

### Engines (`ocr-bench run --engine …`)

- **`ppocr-v6-tiny`, `ppocr-v6-small`, `ppocr-v6-medium`:** each a matching detector and recogniser, run through oar-ocr.
  - DB post-processing parameters come from each detector's `inference.yml`: thresh 0.2, box 0.4/0.45, unclip 1.4.
  - Resizing follows the PaddleOCR 3.x pipeline (`limit_type=min`, `limit_side_len=64`, `max_side_len=4000`), so crops are never downscaled.
  - Each dictionary comes from its recogniser's `inference.yml`.
- **`ppocr-v6-tinydet-smallrec`:** tiny detector with small recogniser.
- **`ppocr-v6smalldet-korean-v5rec`:** small detector with `korean_PP-OCRv5_mobile_rec`. PP-OCRv6 has no Hangul.
- **`meiki-960x544`, `meiki-320x192`:** a Rust port of `meikiocr/ocr.py` (commit `52aa607`, v0.3.5) with the v0.1 detector at either input size. It keeps:
  - BGR input and top-left letterboxing;
  - the horizontal 960×32 and vertical 32×480 recognisers, including vertical segment splitting with a 64 px overlap;
  - 1-D NMS at 0.3 overlap;
  - the swapped-pair fix.
- **`manga-ocr`:** the whole crop goes to the ViT encoder: grayscale, 224×224, normalised to ±1. manga-ocr is recognition-only, so it has no detector.
  - The BERT decoder runs greedy decoding with the model's no-repeat-3-gram rule; the upstream package uses a 4-beam search.
  - The export has no past-key-value decoder, so every step re-runs the full prefix.

### Latency

- **What is timed:** one `Engine::ocr` call per crop, covering detection and recognition with all pre- and post-processing. The image is already decoded in memory.
- **Warm-up:** ten untimed calls before the timed passes.
- **Passes:**
  - `4-nospin`: 3 timed passes over all 360 crops (2 for manga-ocr);
  - `4` and `default`: 2 passes (1 for manga-ocr).
- **Statistics:** nearest-rank p50/p95/p99, both for the first pass and for each crop's **minimum over passes**. The workstation is shared and other load only adds time, so the minimum is the interference-reduced figure.
- **Recorded with each run:** `/proc/loadavg` before and after, and per-crop process CPU time.
- **Outputs:** the recognised text was identical across passes in every run (0 mismatches).

### Thread configurations

| Name | ORT intra-op threads | Spin-waiting | Rayon threads | CPU pinning |
|---|---|---|---|---|
| `default` | ORT default: 16, one per physical core | on | default | none |
| `4` | 4 | on | 4 (`RAYON_NUM_THREADS=4`) | `taskset -c 0-3` |
| `4-nospin` | 4 | off (`session.intra_op.allow_spinning=0`) | 4 | `taskset -c 0-3` |

CPUs 0-3 are four distinct physical cores; their SMT siblings are CPUs 16-19.

### CER

- **Distance:** Levenshtein distance over Unicode scalar values after NFKC, divided by the reference length, micro-averaged per bucket (`spikes/ocr-bench/src/cer.rs`, with unit tests).
- **Whitespace:** Japanese drops all whitespace. Other languages collapse whitespace runs to one space; a no-whitespace CER is also reported.
- **Reading order:** detected lines are ordered by rows top to bottom and left to right, or by vertical columns right to left. They are then joined with no separator for Japanese and one space otherwise.
- **Furigana:** excluded from the reference. For Japanese, the hypothesis goes through a **furigana filter** (`order::drop_furigana`) that drops boxes thinner than 0.75× the body text.
  - The body text's thickness is the character-weighted median line thickness. A spurious tall box (one background shape read as "1") can therefore not set the reference, as it did with an earlier max-based version.
  - The design report's 0.6 threshold missed most PP-OCR furigana boxes, because DB unclip padding puts their measured ratio at 0.55–0.7.
  - 0.75 was tuned on this set, so it is provisional.
- **Variants:** results.md also gives ja-ruby CER without the filter and against the with-furigana reference.
- **Determinism:** CER was identical across all three thread configurations for every engine (`cer_identical_across_thread_counts: true` in results.json).

## Results

Full tables are in [`results.md`](../verification/phase0/ocr/results.md) and [`results.json`](../verification/phase0/ocr/results.json); the sweep is in [`thread-sweep.md`](../verification/phase0/ocr/thread-sweep.md) and [`.json`](../verification/phase0/ocr/thread-sweep.json). The per-crop data (every line box, text and timing) is in `.cache/bench/s2-c/*.jsonl`, 16 MB, not committed.

### Latency on the 4-core laptop proxy (`4-nospin`), ms per crop

The "Minimum over passes" columns are each crop's fastest time across the passes; the "First pass" columns are the first pass alone.

| Engine | Min. p50 | Min. p95 | Min. p99 | Min. max | Min. ja-vertical p95 | First p50 | First p95 | First-pass load average | CPU ms per crop (p50) |
|---|---:|---:|---:|---:|---:|---:|---:|---|---:|
| ppocr-v6-tiny | 8.9 | 23.6 | 34.2 | 45.0 | 9.5 | 16.4 | 42.9 | 18.7 → 18.0 | 36 |
| **ppocr-v6-tinydet-smallrec** | 19.3 | **50.3** | 66.7 | 109.2 | 22.2 | 20.0 | 51.3 | 7.3 → 6.2 | 60 |
| ppocr-v6-small | 23.5 | 56.7 | 83.5 | 127.5 | 27.8 | 40.1 | 108.1 | 18.0 → 16.8 | 118 |
| ppocr-v6-medium | 87.0 | **238.8** | 291.7 | 457.9 | 108.7 | 89.9 | 251.4 | 15.8 → 7.3 | 324 |
| ppocr-v6smalldet-korean-v5rec | 23.4 | 58.5 | 88.3 | 136.3 | 26.3 | 24.0 | 61.8 | 6.2 → 5.9 | 73 |
| **meiki-960x544** | 31.6 | **47.0** | 61.0 | 72.1 | 29.7 | 31.9 | 47.2 | 5.9 → 4.7 | 84 |
| meiki-320x192 | 15.6 | 27.0 | 35.7 | 41.3 | 14.5 | 15.7 | 27.4 | 4.7 → 4.7 | 37 |
| manga-ocr | 133.2 | **276.5** | 360.7 | 560.4 | 200.0 | 134.4 | 276.5 | 5.0 → 5.7 | 479 |

- **Stage split:**
  - meikiocr 960: detection p50 21.3 ms, recognition 10.2 ms. At 320×192 detection drops to 5.7 ms.
  - manga-ocr: encoder p50 44.2 ms, greedy decoder 89.9 ms.
  - oar-ocr runs PP-OCR detection and recognition as one call, so no split is available for PP-OCR.
- **Slowest bucket:** ja-ruby is the slowest for PP-OCR, because the furigana boxes add recognitions (tiny-det + small-rec p95 68 ms). Per-bucket p95 for every configuration is in results.md.
- **Model load** (session creation): 57–77 ms for PP-OCR small and tiny, 240 ms for meikiocr, 540 ms for manga-ocr.

### Thread configuration matters more than the model

Per-crop minimum over passes, ms:

| Engine | `default` p50 / p95 | `4` p50 / p95 | `4-nospin` p50 / p95 | CPU ms per crop (p50): `default` / `4` / `4-nospin` |
|---|---|---|---|---|
| ppocr-v6-tiny | 50.3 / 98.7 | 20.5 / 52.6 | **8.9 / 23.6** | 1977 / 92 / 36 |
| ppocr-v6-tinydet-smallrec | 102.6 / 166.9 | 47.1 / 89.8 | **19.3 / 50.3** | 3415 / 212 / 60 |
| ppocr-v6-small | 99.4 / 144.1 | 60.1 / 102.2 | **23.5 / 56.7** | 3294 / 251 / 118 |
| ppocr-v6-medium | 163.1 / 279.4 | 131.0 / 282.5 | **87.0 / 238.8** | 5301 / 551 / 324 |
| ppocr-v6smalldet-korean-v5rec | 130.0 / 243.0 | 53.9 / 97.7 | **23.4 / 58.5** | 4460 / 233 / 73 |
| meiki-960x544 | 95.5 / 133.8 | 65.9 / 86.2 | **31.6 / 47.0** | 3228 / 276 / 84 |
| meiki-320x192 | 54.0 / 86.5 | 38.5 / 57.1 | **15.6 / 27.0** | 1898 / 175 / 37 |
| manga-ocr | 247.1 / 587.2 | 187.6 / 342.9 | **133.2 / 276.5** | 7589 / 737 / 479 |

- **ORT's defaults are 2–6× slower at p50 than `4-nospin`.** The default pool spins 16 threads across both CCDs, burning 1.9–7.6 CPU-seconds per crop. That would hurt a game sharing the CPU and drain a laptop battery.
  - The default runs pushed the 1-minute load average to 35–57. Most of that is their own spinning threads.
- **Spin-waiting on 4 pinned cores is also 1.4–2.6× slower at p50.**
  - oar-ocr's detection and recognition sessions each keep a 4-thread pool, and rayon adds 4 more threads.
  - With spinning on, idle workers occupy the cores the working threads need.
- **The 120-crop sweep confirms this** ([thread-sweep.md](../verification/phase0/ocr/thread-sweep.md)):
  - pinned, 4 threads, spinning off ties with *unpinned* 4 threads (tiny p95 23.4 vs 23.6 ms);
  - spinning off beats 1 and 2 threads;
  - default threads give a p95 of 144 ms.

  The sweep ran at load average 8–14, so its absolute numbers for small are noisier than pass C's.

### CER per bucket (%)

The same for every thread configuration.

| Engine | ja-clean | ja-outline | ja-ruby | ja-pixel | ja-vertical | ja-typewriter | en-clean | en-outline | ko-clean |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| ppocr-v6-tiny | 58.7 | 58.9 | 66.0 | 61.6 | 66.0 | 55.9 | 0.2 | 3.7 | 86.9 |
| **ppocr-v6-tinydet-smallrec** | 0.3 | 1.8 | 3.9 | 1.6 | 8.3 | 2.1 | 0.1 | 0.4 | 94.2 |
| ppocr-v6-small | 0.2 | 1.5 | 3.6 | 0.6 | 7.6 | 2.3 | 0.1 | 0.5 | 93.6 |
| ppocr-v6-medium | 0.1 | 3.4 | 5.0 | 0.6 | 7.9 | 2.0 | 0.1 | 0.2 | 90.5 |
| ppocr-v6smalldet-korean-v5rec | 98.4 | 99.3 | 98.0 | 99.5 | 100.0 | 98.0 | 0.5 | 1.0 | **4.6** |
| meiki-960x544 | 2.6 | 1.6 | **1.4** | 4.9 | 16.2 | 3.3 | 20.7 | 21.8 | 92.4 |
| meiki-320x192 | 3.4 | 2.1 | 2.1 | 3.9 | 21.6 | 4.7 | 21.3 | 22.2 | 92.2 |
| manga-ocr (whole crop) | 40.9 | 60.5 | 37.2 | 43.7 | **2.7** | 47.2 | 80.9 | 85.9 | 99.3 |

Engines given a language they don't support (Korean for PP-OCRv6 and meikiocr, Japanese for the Korean recogniser) are left in for completeness. results.md also gives exact-match rates.

Whitespace-insensitive CER for English and Korean:

- Korean recogniser on ko-clean: 1.1%.
- meikiocr on English: 6.0–8.0%.
- PP-OCRv6 tiny on en-outline: 0.7% (3.7% with spaces).

Furigana handling on ja-ruby, CER %:

| Engine | Filtered hypothesis vs base reference (primary) | Raw hypothesis vs base reference | Raw hypothesis vs reference with furigana |
|---|---:|---:|---:|
| ppocr-v6-small | 3.6 | 34.2 | 1.4 |
| ppocr-v6-tinydet-smallrec | 3.9 | 34.0 | 2.5 |
| meiki-960x544 | 1.4 | 32.4 | 5.8 |

PP-OCR reads furigana accurately as separate lines (1.4% against the with-furigana reference). Most of the remaining 3.6% is furigana boxes big enough to pass the filter: for PP-OCR small, 45 of the 50 edits are in crops where the filtered hypothesis is longer than the reference.

### Reading the results

All claims below were checked against the evidence images in `docs/verification/phase0/ocr/engines/`.

- **PP-OCRv6 tiny rec does not read Japanese.** Its 6,904-entry dictionary has no hiragana or katakana; small and medium have 18,708 entries, including kana.
  - Its detector boxes are good, but it reads kana as look-alike Chinese characters and symbols: 「力を貸してほしい。」 becomes 「力态貸L了手L`。」 ([`ppocr-v6-tiny-ja-clean-0007.png`](../verification/phase0/ocr/engines/ppocr-v6-tiny-ja-clean-0007.png), CER 54%).
  - The model card reports a "JP" accuracy of 89.8 for tiny rec. That cannot hold for kana text with this export's dictionary.
- **PP-OCRv6 small rec is the best general recogniser.**
  - Horizontal Japanese: 0.2% clean, 1.5% outline, 0.6% pixel, 2.3% typewriter, 3.6% ruby.
  - English: 0.1–0.5%.
  - With the tiny detector, CER stays within 1.0 pp of the small detector and p95 drops by 6 ms ([`ppocr-v6-tinydet-smallrec-ja-clean-0007.png`](../verification/phase0/ocr/engines/ppocr-v6-tinydet-smallrec-ja-clean-0007.png), 0/79 errors).
  - The tiny detector's furigana boxes are padded more, so more of them survive the filter ([`ppocr-v6-tinydet-smallrec-ja-ruby-0001.png`](../verification/phase0/ocr/engines/ppocr-v6-tinydet-smallrec-ja-ruby-0001.png)).
- **PP-OCR's vertical errors are mostly punctuation.** 20 of PP-OCR small's 26 wrong vertical crops are correct once punctuation is removed: 「 and the vertical-form 、。 are dropped ([`ppocr-v6-small-ja-vertical-0002.png`](../verification/phase0/ocr/engines/ppocr-v6-small-ja-vertical-0002.png)). The figure is 22 of 29 for tiny-det + small-rec.
- **meikiocr** leads on ruby (1.4%) and matches PP-OCR on outlined text (1.6%). It is weaker on clean text (2.6%), pixel text (4.9%) and vertical text (16.2%).
  - Its vertical errors are real misreadings, such as 金貨 read as 平真 ([`meiki-960x544-ja-vertical-0017.png`](../verification/phase0/ocr/engines/meiki-960x544-ja-vertical-0017.png)): only 3 of 32 wrong vertical crops are punctuation-only.
  - Its recogniser detects characters and has no space class, so English loses every space and some letters ([`meiki-960x544-en-outline-0007.png`](../verification/phase0/ocr/engines/meiki-960x544-en-outline-0007.png)).
- **manga-ocr is the vertical specialist:** 2.7% CER and 70% exact crops on ja-vertical ([`manga-ocr-ja-vertical-0010.png`](../verification/phase0/ocr/engines/manga-ocr-ja-vertical-0010.png)).
  - Wide multi-line horizontal boxes squeezed into 224×224 produce fluent hallucinations ([`manga-ocr-ja-clean-0007.png`](../verification/phase0/ocr/engines/manga-ocr-ja-clean-0007.png), CER 75%).
  - It should only receive vertical boxes or single lines.
- **Korean** needs `korean_PP-OCRv5_mobile_rec`. It scores 4.6% CER, 1.1% ignoring whitespace. Most errors are dropped spaces after punctuation ([`ppocr-v6smalldet-korean-v5rec-ko-clean-0001.png`](../verification/phase0/ocr/engines/ppocr-v6smalldet-korean-v5rec-ko-clean-0001.png)) and dropped "…".

## Proposed per-bucket CER targets

The targets are set on `ocr-synth-v1` for the recommended default pipelines:

- PP-OCRv6 tiny detector + small recogniser for Japanese and English;
- PP-OCRv6 small detector + Korean v5 recogniser for Korean;
- manga-ocr as the vertical route, when downloaded.

The **CI gate** is `max(1.0, 1.5 × measured, rounded up to 0.5)` percent. The set and CPU inference are deterministic, so the gate catches regressions, not sampling noise. The 1.5× headroom absorbs small kernel differences across CPUs (AVX-512 vs AVX2) and minor preprocessing changes. The **goal** is a quality target the best measured engine shows is reachable.

| Bucket | Pipeline | Measured CER | CI gate | Goal | Best measured |
|---|---|---:|---:|---:|---|
| ja-clean | tiny det + small rec | 0.3% | **≤ 1.0%** | ≤ 0.5% | medium 0.1% |
| ja-outline | tiny det + small rec | 1.8% | **≤ 3.0%** | ≤ 1.5% | small 1.5% |
| ja-ruby (furigana excluded, with filter) | tiny det + small rec | 3.9% | **≤ 6.0%** | ≤ 2.0% | meikiocr 1.4% |
| ja-pixel | tiny det + small rec | 1.6% | **≤ 2.5%** | ≤ 1.0% | small/medium 0.6% |
| ja-vertical | manga-ocr route | 2.7% | **≤ 4.5%** | ≤ 2.0% | manga-ocr 2.7% |
| ja-vertical | PP-OCR fallback (tiny det + small rec) | 8.3% | **≤ 12.5%** | ≤ 3.0% (punctuation fix) | small 7.6% |
| ja-typewriter (fading glyph excluded) | tiny det + small rec | 2.1% | **≤ 3.5%** | ≤ 1.5% | medium 2.0% |
| en-clean | tiny det + small rec | 0.1% | **≤ 1.0%** | ≤ 0.5% | 0.1% |
| en-outline | tiny det + small rec | 0.4% | **≤ 1.0%** | ≤ 0.5% | medium 0.2% |
| ko-clean | small det + Korean rec | 4.6% (1.1% ignoring spaces) | **≤ 7.0%** (≤ 2.0% ignoring spaces) | ≤ 2.0% | 4.6% |

When a model or its preprocessing changes, the gates should be re-derived with `ocr-bench report`, and the private real-screenshot corpus should be added before trusting them for real games. Synthetic text from a sentence bank is easier than real game text.

## Findings for Phase 1

1. **Configure ONNX Runtime threads explicitly.** `OcrEngine` backends must set `intra_threads = min(4, physical cores)` and `session.intra_op.allow_spinning = 0`.
   - Consider one shared global thread pool across the detection and recognition sessions; oar-ocr exposes `OrtGlobalThreadPoolOptions`, which was not measured here.
   - ORT's defaults cost 2–6× latency and up to 7.6 CPU-seconds per crop.
2. **Default bundle:** PP-OCRv6 tiny detector (1.8 MB) + small recogniser (21.2 MB) for Japanese, Chinese, English and Latin, plus `korean_PP-OCRv5_mobile_rec` (13.4 MB) for Korean. About 36 MB, all Apache-2.0.
   - Do not ship the PP-OCRv6 tiny recogniser for Japanese.
   - The small detector costs 6 ms more at p95 for at most 1 pp better CER. That is optional on desktops.
3. **Route vertical boxes** (tall aspect ratio) to manga-ocr when the user has downloaded it.
   - To fit the budget, export manga-ocr with a past-key-value decoder, re-exporting it ourselves from the Apache-2.0 `kha-white/manga-ocr-base` if needed. Decoding is 90 of its 133 ms at p50.
   - Without manga-ocr, PP-OCR's vertical text is readable but loses vertical-form punctuation.
4. **Furigana filter:** use the character-weighted median body thickness with a 0.75 ratio, and add the design report's adjacency rule (drop only boxes next to a thicker line). Re-tune it on real screenshots.
5. **meikiocr is fast and good on ruby and outlined Japanese, but needs a licence decision.**
   - Detection plus recognition takes 47 ms at p95, or 27 ms with the 320×192 detector.
   - Its weights are LGPL-3.0, it is Japanese-only (no spaces), and its vertical recogniser is weak.
   - It suits an optional engine. If it is ever bundled, record LGPL-3.0 in `models.toml`.
6. **Bound the detector input.** The detector runs at native resolution, and these crops are at most 1514 px wide. A 4K game's dialogue box can be 2–3× larger in area, so cap the long side (around 1000–1280 px) before detection, and measure the effect.
7. **Re-measure on a real laptop before Phase 1 exit**, using the commands above, ideally while a game is running.

## Limits of the laptop proxy

- **Per-core speed.** The 4 pinned cores are Zen 5 at up to 5.19 GHz with AVX-512 (VNNI, BF16) and a 32 MB L3 per CCD. Typical 4–8-core laptop CPUs run at 3–4.5 GHz, and Intel parts lack AVX-512.
  - Assuming laptop cores are 1.5–2.5× slower (an estimate, not measured), the first-pass p95s scale as follows: tiny det + small rec 51 → 77–128 ms; meikiocr 47 → 71–118 ms; PP-OCR small 108 → 162–270 ms.
  - The tiny-detector pipeline keeps the most margin.
- **Load.** The workstation is shared. The first-pass numbers include other users' load (load average 5–19 in `4-nospin`); the minimum-over-passes numbers reduce it. No game was running alongside.
- **Crop sizes.** Crops are 64–1514 px wide; real 4K boxes are larger (see finding 6).
- **CPU frequency.** The governor was `powersave` (amd-pstate) with boost on, and frequencies were not pinned.
- **Handhelds.** Steam Deck–class APUs are out of scope (AGENTS.md) and were not measured.

## What failed, was skipped, or is left open

- **PP-OCRv6 tiny rec for Japanese fails** (above). PP-OCRv5 mobile was not benchmarked, because v6 ONNX exports exist and the brief asked for v5 only as a fallback.
- **Earlier benchmark passes were discarded.**
  - Pass A (`.cache/bench/s2-a/`): single pass, spinning on, load average 30–60.
  - Pass B (`.cache/bench/s2-b/`): stopped after one run, once the pinned-and-spinning slowdown was found.
  - Neither is used for conclusions. CER from pass A matches pass C.
  - Pass A's manga-ocr run was stopped, and Pass A originally scored furigana with the max-based 0.6 filter; all results here are rescored with the current filter.
- **manga-ocr's fidelity is not upstream's.**
  - It uses greedy decoding instead of 4-beam search, and has no KV cache.
  - It reads whole crops only; a per-line mode (PP-OCR detector + manga-ocr per line) was not tried.
  - Its latency is therefore pessimistic, and its horizontal CER reflects whole-box input.
- **meikiocr:** only the default v0.1 detectors were tested (960×544 and 320×192). The older v0 tiny/small detectors were not.
- **No PP-OCR detection/recognition split.** oar-ocr runs the two as one pipeline call.
- **Not used:** PP-OCR's text-line orientation classifier. Vertical crops rely on oar-ocr's rotate-if-height ≥ 1.5 × width rule.
- **Not tested:** GPU execution providers (MIGraphX/ROCm, WebGPU), and oar-ocr's shared global thread pool.
- **Not used:** real screenshots and Manga109-s. Only the synthetic set was measured.
- **Furigana filter:** the 0.75 ratio was tuned on this set (see Method).
- **CPU time** includes spin-waiting by design. It shows the cost to the rest of the machine.

## Evidence index

All under `docs/verification/phase0/ocr/`:

| File | What it shows |
|---|---|
| `results.md`, `results.json` | All latency (first pass and minimum over passes, per bucket, stage splits, CPU time, load average) and CER tables for 8 engines × 3 thread configurations |
| `thread-sweep.md`, `thread-sweep.json` | ORT threads (1, 2, 4) × spin-waiting (on, off), pinned to 4 cores, plus unpinned references |
| `01-synth-sheet-ja-a.png`, `02-synth-sheet-b.png` | One synthetic sample per bucket, with label boxes and ground truth |
| `samples/*.png`, `samples/labels.jsonl`, `samples/ocr-synth-v1-manifest.json` | Two crops per bucket, their labels, and the dataset manifest (generator, master seed, fonts with licences and hashes) |
| `engines/<engine>-ja-clean-0007.png` | 4-line clean box, per engine. Detected boxes in green, recognised lines (green text) against the ground truth (red text) |
| `engines/<engine>-ja-ruby-0001.png` | Furigana: boxes the filter drops are drawn in orange and tagged |
| `engines/<engine>-ja-vertical-0010.png` | 3-column vertical speech bubble |
| `engines/<engine>-en-outline-0007.png` and `engines/ppocr-v6smalldet-korean-v5rec-ko-clean-0001.png` | Language coverage |
| `engines/ppocr-v6-small-ja-vertical-0002.png`, `engines/meiki-960x544-ja-vertical-0017.png` | Vertical error cases: punctuation drops (PP-OCR) against misreadings (meikiocr) |

There are 34 engine images (about 33 KB each, 256-colour PNG). I looked at every one, and at both contact sheets; each shows what its caption and this report say.
