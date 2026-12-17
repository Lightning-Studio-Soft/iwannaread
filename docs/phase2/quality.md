# Quality: CER gates, MT eval in CI, latency, benchmarks, power, model canary

ROADMAP Phase 2 "Quality", the parts that need no maintainer input. Each section says what runs where, the numbers measured on 2026-12-02 to 2026-12-04, and the exact commands. Evidence: [`docs/verification/phase2/quality/`](../verification/phase2/quality/).

| Item | Where it runs | State |
|---|---|---|
| CER gates per bucket | `ci.yml` job `quality` (synthetic set); locally also the real-game screens | done |
| MT eval from replayed cassettes | `cargo test` (replay) and `ci.yml` job `quality` (chrF floors) | done; the weekly live re-record is a maintainer's decision |
| Latency p50/p95 from tracing spans | `scripts/e2e/latency.sh` on the nested harness, locally | measured; a smoke budget only, see "Latency" |
| Microbenchmarks | criterion, locally and in `nightly.yml` job `bench` (no gate, report artifact) | done; CodSpeed needs an account |
| RAPL power | `scripts/power/rapl.sh`, needs root on this machine | script ready; not measured |
| Model-hash canary | `weekly.yml` (HEAD checks for every file and full hashes up to 2 GiB) | done |

## CER gates

**Buckets** (`eval/ocr/cer-gates.json`, test `crates/vision/tests/cer_gates.rs`):
- the nine buckets of `ocr-synth-v1` (40 crops each): clean, outlined, furigana (ruby), pixel-font, vertical and typewriter Japanese, clean and outlined English, clean Korean. The set is generated at test time by `tools/synth-ocr` from OFL-1.1/Apache-2.0 fonts (`scripts/eval/ocr-set.sh`), so nothing unlicensed is committed. A regenerated set was byte-identical to the one the gates were measured on (`labels.jsonl`, which holds every PNG's hash, and `synth-ocr verify`: 0 mismatches of 360);
- `real-game`: a commercial game's official screenshots, 80 transcribed lines on 11 screens, read at their native 947×533. The images are the game's art and stay in `.cache/screens/real-game` (the real-game report, not published); the truth is committed. Each truth line is scored against the best-matching stretch of any line the screen's read gave (`iwr_vision::metrics::score_within`, after NFKC). Local only: skipped when the images are absent;
- the mini games' rendered screens keep their own gate in `tools/minigames/tests/ocr.rs` (every read CER ≤ 0.05, the test's total ≤ 0.01), now run with models in CI.

**Today and the gates.** Shipped models (PP-OCRv6 tiny detector + small recogniser, Korean PP-OCRv5 mobile recogniser), `TextReader` with the product defaults, CPU. A gate is the measured edit count plus max(2, 10 %):

| Bucket | Edits / chars | CER today | Gate (edits) | Gate CER | S2's old gate |
|---|---:|---:|---:|---:|---:|
| ja-clean | 4 / 1497 | 0.27 % | 6 | 0.40 % | 1.0 % |
| ja-outline | 24 / 1359 | 1.77 % | 27 | 1.99 % | 3.0 % |
| ja-ruby | 10 / 1387 | 0.72 % | 12 | 0.87 % | 6.0 % |
| ja-pixel | 19 / 1233 | 1.54 % | 21 | 1.70 % | 2.5 % |
| ja-vertical | 79 / 948 | 8.33 % | 87 | 9.18 % | 12.5 % |
| ja-typewriter | 15 / 701 | 2.14 % | 17 | 2.43 % | 3.5 % |
| en-clean | 3 / 2523 | 0.12 % | 5 | 0.20 % | 1.0 % |
| en-outline | 10 / 2609 | 0.38 % | 12 | 0.46 % | 1.0 % |
| ko-clean | 61 / 1425 | 4.28 % | 68 | 4.77 % | 7.0 % |
| real-game (real-game) | 21 / 537 | 3.91 % | 24 | 4.47 % | — |

- The real-game CER is higher than the 0.9 % mean in the real-game run (report not published) for two reasons: that run read the screens scaled up to 1080p through the card simulator, and it averaged per-line CERs, while this pools edits. NFKC also turns 「……！」 into 7 characters, so the one line whose box stops before it costs 7 edits on each of its two screens.
- **The test fails on a regression.** With the furigana ratio set back to S2's 0.75 (`fusion::furigana::ADJACENT_RATIO`), ja-ruby read 38 edits against a gate of 12 and the test failed ([`cer-gates-mutation.txt`](../verification/phase2/quality/cer-gates-mutation.txt)). The change was reverted.
- **A set that isn't the same fails too:** each bucket's reference length must equal the gate's `ref_chars`, so a font or generator change asks for a regenerated set and new gates rather than drifting silently.
- Raise a gate only with the reason written here.

```sh
nix develop -c scripts/eval/ocr-set.sh                       # .cache/eval/ocr-synth-v1 (fonts via tools/synth-ocr/scripts/fetch-fonts.sh)
IWR_REQUIRE_MODELS=1 IWR_REQUIRE_OCR_SET=1 nix develop -c cargo test --release -p iwr-vision --test cer_gates -- --nocapture
#   IWR_OCR_SET=DIR, IWR_SCREENS_DIR=DIR, IWR_MODELS_DIR=DIR override the search; IWR_CER_OUT=FILE writes the edits per bucket
nix develop -c scripts/eval/fetch-test-models.sh [DIR]       # CI: the three OCR models, pinned, sha256-checked
```

## MT eval from replayed cassettes

A cassette (`eval/mt/cassettes/`, format and policy in its README) holds a model's raw answer to each of the 300 eval lines. `crates/translate/tests/mt_replay.rs` sends every line, scene by scene with its glossary and summary, through the product's `TranslationSession` and `OpenAiCompatTranslator` to a loopback server, which checks that each request carries its line and streams the recorded answer back in 3-character chunks. So it covers the request building, the SSE parser, the answer cleaner and the session, with fixed model text and no network or keys. It runs in every `cargo test`. `scripts/eval/mt-replay.sh` then scores each cassette with `tools/mt-eval score --gates eval/mt/gates.json --gate NAME`, which fails when a score is under its floor.

| Cassette | Recorded | chrF2 | chrF2++ | Floors |
|---|---|---:|---:|---|
| `openrouter-haiku55` (Claude Haiku 5.5 via OpenRouter) | S3, 2026-10-08 | 64.18 | 63.03 | corpus 63.87 / 62.72; registers and honorific buckets of 27+ lines 1.5 below their score |
| `llama-sugoi14b` (Sugoi-14B on llama.cpp) | S3, 2026-10-08 | 56.79 | 55.67 | corpus 56.48 / 55.36; buckets as above |

- The product's cleaner scores a little above the spike's (63.28 and 56.69 in S3) on the same answers: of the Haiku answers, it took a speaker label off 94 and wrapping quotes off 71 ([`mt-replay-openrouter-haiku55-chrf.json`](../verification/phase2/quality/mt-replay-openrouter-haiku55-chrf.json)).
- The replay is deterministic, so the corpus floors sit 0.3 below today. The 8-line dialect bucket has no floor.
- **It fails on a regression.** With the cleaner keeping speaker labels, Haiku's chrF fell to 63.58 and chrF++ to 62.17, under the floors, and the script failed ([`mt-replay-mutation.txt`](../verification/phase2/quality/mt-replay-mutation.txt), run while the corpus floors were still 0.5 below; the mutation was reverted).
- **What it does not test:** the prompt. Answers are keyed by line, not by request, so a prompt change replays the old answers. That is what the weekly re-record is for.

**Weekly re-record (a maintainer's decision).** `scripts/eval/rerecord-cassettes.sh openrouter` runs all 300 lines live through `live_openrouter.rs` (about $0.75; its cost assertion now scales with the line count) and rewrites the cassette; `… llama URL` re-records Sugoi on a local llama.cpp server through spike S3's harness. `.github/workflows/rerecord.yml` holds the same steps as a manual workflow that needs an `OPENROUTER_API_KEY` Actions secret; the studio keeps no Actions secrets, so it stays inert until a maintainer decides. Without a key the script exits 3 and the workflow fails with a message. After a re-record, look at the scores, set new floors in `eval/mt/gates.json` and commit both with the reason.

```sh
nix develop -c scripts/eval/mt-replay.sh [OUT]       # replay + chrF floors (IWR_MT_NO_GATE=1: scores only)
nix develop -c cargo test -p iwr-translate --test mt_replay   # the replay alone
```

## Latency

**How it is measured.** `IWR_SPAN_LOG=FILE` makes `iwannaread` (the `run` process and its overlay) append one JSON line per closed pipeline span (`iwr_core::spans`): its start on the shared monotonic clock, its wall duration (creation to close) and its busy time (entered). `iwr_pipeline::span_log` is the layer; the log filter (`RUST_LOG`) does not affect it. OPUS-MT now opens the `translate` span too (the online engines already did), for the life of a line's stream. `iwr-pipeline-report spans FILE… [--out PREFIX] [--budget FILE]` prints p50/p95 per span.

`scripts/e2e/latency.sh 310 OUT` runs `scripts/e2e/minigames.sh novel-subtitle` (iwr-novel autoplaying on nested sway, `iwannaread run --translator opus-mt` in release, the app pinned to CPUs 0–3 as a laptop proxy) with the span log on, and records the load average before and after. It refuses to start while another `iwannaread run` is up.

**2026-12-04, display 310** ([`latency/`](../verification/phase2/quality/latency/); load average 19.1 before, 27.0 after; 30/30 lines read, CER 0.0033, each translated once; every check passed):

| Span | n | p50 ms | p95 ms | max ms |
|---|---:|---:|---:|---:|
| `capture.frame` | 3725 | 0.2 | 0.2 | 3.3 |
| `preprocess` | 106 | 0.1 | 0.4 | 1.3 |
| `ocr.detect` | 38 | 21.6 | 80.4 | 84.6 |
| `ocr.recognize` | 35 | 33.8 | 112.2 | 180.2 |
| `translate` (OPUS-MT) | 31 | 193.9 | 319.2 | 500.3 |
| `overlay.layout` | 564 | 0.0 | 0.4 | 0.7 |
| `overlay.present` | 30 | 0.0 | 0.0 | 0.0 |

- The screenshots show the run, not the timing: OPUS-MT's English in the subtitle panel over the game. In `novel-subtitle-03-line-14.png` the panel holds the line just read ("I walked along a narrow road along the sea…") while the game's box has started typing the next one, so only the speaker 灯 shows there.
- An earlier run the same morning, at load averages 20–23, gave `ocr.detect` p50 15.3 / p95 61.3 ms, `ocr.recognize` 21.0 / 54.4 and `translate` 173.9 / 265.5. Its score failed only "each line translated once", a scorer bug (it matched translations to lines by text, which only the echo translator returns); the scorer now matches them by generation as well, and that run's lines rescored 30/30.
- `overlay.present` is entered and closed at the present call, so it marks the moment rather than timing it; the time to the first drawn translation is in `iwr-pipeline-report vn|area`.
- `translate` is wall time from the request to the stream's end; its busy time is 0 because the stream is polled outside the span.

**Why no tight budget.** Between the two runs the OCR p95s moved by 1.3–2× with the load average barely changing (this machine is shared and ran another lane's e2e meanwhile). A p95 budget near today's numbers would fail on load, not on code. `scripts/e2e/latency-budget.json` is therefore a smoke budget at about 3× the worst p95 seen (detect 300 ms, recognize 400 ms, translate 1500 ms, capture, preprocess and layout 5–10 ms): it catches an order-of-magnitude regression. It passed on this run and a 10 ms detect budget failed it ([`latency-budget-check.txt`](../verification/phase2/quality/latency/latency-budget-check.txt)). It is not in CI: the run needs the nested harness and models, and GitHub's runners are not a stable timer either. The stable regression checks are the microbenchmarks below.

```sh
nix develop -c cargo build --release -p iwannaread -p iwr-minigames -p iwr-wl-input --bins -p iwr-pipeline-report
nix develop -c cargo build -p iwr-wl-input --bins && nix develop -c cargo build -p iwr-minigames --examples
nix develop -c scripts/e2e/latency.sh 310 OUT [novel-subtitle|novel-area|rhythm-area] [scripts/e2e/latency-budget.json]
target/release/iwr-pipeline-report spans OUT/latency-novel-subtitle-spans.jsonl --budget scripts/e2e/latency-budget.json
```

`minigames.sh` gained three knobs for this: `IWR_E2E_TRANSLATOR` (default echo), `IWR_E2E_TASKSET` (CPUs for the app) and `IWR_E2E_HOLD_MS` (the novel's first-screen hold).

## Benchmarks

Criterion microbenchmarks of the hot paths, `harness = false` bench targets, run locally and in CI (`nightly.yml` job `bench`) with no gate and no upload besides the report artifact:
- `crates/capture/benches/frame.rs`: cropping run's dialogue region out of a 1080p frame, the packed RGB copy, YUYV and NV12 to BGRA (capture cards);
- `crates/vision/benches/hot.rs`: preprocess (a BGRA dialogue region to RGB, the `preprocess` span), the 64 px thumbnail and its diff (change-gate stage 2), dedup similarity on Japanese and English, a check against a full 20-line memory;
- `crates/pipeline/benches/layout.rs`: the speaker split, the UI-label split, line grouping on 40 boxes.

2026-12-04, pinned to CPUs 0–3, load average 27–31 ([`benches.txt`](../verification/phase2/quality/benches.txt)), medians:

| Bench | Time | | Bench | Time |
|---|---:|---|---|---:|
| capture/crop_dialogue_1080p | 57.8 µs | | vision/thumbnail_changed_pixels | 156 ns |
| capture/to_rgb8_1080p | 1.26 ms | | vision/dedup_similarity_ja | 6.23 µs |
| capture/yuyv_to_bgra_1080p | 2.75 ms | | vision/dedup_similarity_en | 6.34 µs |
| capture/nv12_to_bgra_1080p | 2.75 ms | | vision/dedup_check_full_memory_ja | 146 µs |
| vision/preprocess_to_rgb_dialogue | 1.36 ms | | layout/split_speaker_dialogue | 319 ns |
| vision/thumbnail_dialogue | 639 µs | | layout/split_labels_dialogue | 1.03 µs |
| | | | layout/group_lines_40_boxes | 824 ns |
| | | | layout/same_line_groups_40_boxes | 4.28 µs |

- CI runs them as a smoke test (they build and run) and keeps criterion's report as an artifact. It does not compare against a baseline: without a stored baseline and a quiet runner a comparison would be noise.
- **CodSpeed would add** that comparison: it runs criterion benches under instruction counting (Valgrind-based), which is stable on shared runners, and comments per-PR regressions. It needs a CodSpeed account, its GitHub app on the repository, a `CODSPEED_TOKEN` secret (or OIDC on a public repository) and `codspeed-criterion-compat` in place of `criterion`. All of that is a maintainer's decision.
- `crates/app`'s `overlay.layout` code is not benchmarked here (it lives in the overlay, which other work owns); its span is in the latency table.

```sh
nix develop -c cargo bench -p iwr-capture -p iwr-vision -p iwr-pipeline --bench frame --bench hot --bench layout -- --noplot
```

## Power (RAPL)

Not measured: this machine gives no non-root way to read package energy, and the brief rules out changing system permissions. What was tried, as uid 1000 ([`rapl-access.txt`](../verification/phase2/quality/rapl-access.txt)):
- `/sys/class/powercap/intel-rapl:0/energy_uj` (the AMD package counter too) is mode 0400 root: "Permission denied". Kernels made it root-only after CVE-2020-8694 (PLATYPUS). There is no powercap group to join.
- perf's `power/energy-pkg/` (PMU type 14, `event=0x02`): `perf_event_open(2)` returns EACCES both CPU-wide and per-process. It is a CPU-wide uncore event, and `kernel.perf_event_paranoid` is 2, which needs CAP_PERFMON (or paranoid ≤ 0). nixpkgs' `perf stat -e power/energy-pkg/` did not even list the PMU. `scripts/power/perf-access.py` repeats the check.
- No `/dev/cpu/*/msr` (the msr module is not loaded), and reading MSRs needs CAP_SYS_RAWIO anyway.

Ways that would work, all system changes the machine's administrator must make: run the script with `sudo` (it only reads the counter through `sudo cat`, nothing else runs as root); a capability on a tiny reader (`cap_perfmon` or `cap_dac_read_search`); `kernel.perf_event_paranoid=0`; or a udev/tmpfiles rule making `energy_uj` group-readable.

**The script** (`scripts/power/rapl.sh`), on a quiet machine, since the counter is the whole package:

```sh
scripts/power/rapl.sh idle 60                                   # baseline W with nothing running
scripts/power/rapl.sh app-idle .cache/power 310 60              # iwannaread run on a still game screen: W over 60 s
scripts/power/rapl.sh lines .cache/power 310                    # the novel through run (OPUS-MT): J per translated line, gross
```

Net energy per line is `(joules − baseline_W × seconds) / lines`; app idle power is `app-idle W − baseline W`. Each mode appends a JSON line with the load average to `OUT/power.jsonl`. The arithmetic (including the counter's wrap at `max_energy_range_uj`) was checked against a fake counter (`IWR_RAPL_FILE`, `IWR_RAPL_SUDO=0`); the real counter was never read.

## Model-hash canary

`scripts/canary/models.sh` checks every pinned file in `models.toml` and `scripts/canary/dev-models.tsv` (a committed copy of `.cache/models/MANIFEST.tsv`: the test and benchmark models the app does not download):
- default, one HEAD per file at `https://huggingface.co/<repo>/resolve/<revision>/<file>`, redirects followed: status 200; the size (`X-Linked-Size` for LFS files, else the final `Content-Length`); and for LFS files the SHA-256 Hugging Face states (`X-Linked-Etag`, when 64 hex). A 40-hex etag is a git blob SHA-1 and isn't comparable, so small non-LFS files get their hash checked by `--full`;
- `--full`: downloads every file up to `--max-bytes` and compares its SHA-256, then deletes it.

2026-12-02: 37 of 37 files resolved, 16 LFS hashes matched ([`canary-head.tsv`](../verification/phase2/quality/canary-head.tsv)). Failure checks ([`canary-checks.txt`](../verification/phase2/quality/canary-checks.txt)): a wrong SHA-256 and a wrong size fail against Hugging Face, and so does a revision that does not exist (404); `--full` against a local server in the Hugging Face layout passed with the right hashes and failed with a wrong one. The full mode was never run against Hugging Face here (the lane allowed HEAD requests only).

CI: `weekly.yml`, which since 2026-12-17 holds the HEAD checks too (the daily HEAD-only job was a subset of it; [`ci.md`](ci.md)) (`--full --max-bytes 2 GiB`: about 700 MB downloaded; the 9 GB Sugoi GGUF keeps the HEAD checks). It needs no secret.

## CI

| Workflow | Job | What |
|---|---|---|
| `ci.yml` (merge queue, main, by hand; on a pull request only for the data each step reads) | `quality` | fetch the OCR models (cached), generate the synthetic set, CER gates, the mini games' OCR (tiny-skia), MT replay with chrF floors, mt-eval's parity tests; [`ci.md`](ci.md) says which change runs which step |
| `nightly.yml` (when main moved) | `bench` | the criterion microbenchmarks, report only |
| `weekly.yml` (Mondays) | `model-canary-full` | the canary with downloads |
| `rerecord.yml` (manual) | `openrouter` | the live cassette re-record; needs a secret the studio does not keep |

All four were checked with `actionlint` 1.7.12 (with shellcheck) and the new scripts with `shellcheck -S warning`: clean. Every command of the `quality` job and the canaries was run on this machine, all passing ([`ci-quality-local.txt`](../verification/phase2/quality/ci-quality-local.txt): CER gates, mini games' OCR, both cassettes' 10 floors, mt-eval's tests, the benches, and the re-record script exiting 3 with no key); none has run on GitHub (nothing pushed).

## Left to do

- Weekly cassette re-record: an `OPENROUTER_API_KEY` Actions secret (and the spend, about $0.75 a week), or running `scripts/eval/rerecord-cassettes.sh` by hand.
- CodSpeed: an account, its app on the repository, a token.
- RAPL: run `scripts/power/rapl.sh` with sudo on a quiet machine, or allow non-root reads.
- Direct Anthropic and DeepL time to first token: no keys (ROADMAP line unchanged).
- Manga109-s and a private screenshot set: still to be obtained.
