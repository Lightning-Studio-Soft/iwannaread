# Local translation models, December 2026: what to recommend per GPU

**Question.** The last comparison ([translators.md](translators.md), 2026-10-18) chose Gemma 4 12B and found Hy-MT2-7B the fastest. Seven weeks on, llama.cpp has moved on by 1,578 commits and new translation models exist. What should iwannaread 1.0's local engine recommend for about 6, 8, 12 and 16 GB of GPU memory, and is anything usable on CPU alone?

Run on 2026-12-05 on the workstation (Ryzen AI MAX+ 395, Radeon 8060S iGPU, RADV), headless: every llama-server bound to 127.0.0.1, no windows. Evidence: `docs/verification/phase2/local-models-2026-12/` (every file starts with `lm-`). The machine was shared all day (1-minute load 17 to 161), so every speed number carries its load and the speed pass was repeated back to back ([Speed](#speed)).

## Answer

| GPU memory | Recommend | File | Loaded (here) | chrF2 / MetricX-24 ↓ | TTFT p50 / whole line p50 |
|---|---|---|---|---|---|
| about 6 GB | **Hy-MT3-1.8B** Q4_K_M | 1.35 GB | 2.1 GB | 51.1 / 2.49 | 82 ms / 359 ms |
| about 8 GB | **Gemma 4 E4B QAT** (q4_0) | 5.15 GB | 5.8 GB (1 slot), 6.0 GB (2 slots) | 62.2 / 2.01 | 100–178 ms / 526–704 ms |
| about 12 GB | **Gemma 4 12B QAT** (q4_0) | 6.98 GB | 8.9 GB (1 slot), 10.3 GB (2 slots) | 66.0 / 1.82 | 232 ms / 1.18 s |
| about 16 GB | **Gemma 4 12B QAT** again; the 26B-A4B QAT only with 18 GB or more free | 14.4 GB | 15.4 GB (1 slot), 16.2 GB (2 slots) | 66.7 / 1.79 | 116–143 ms / 445–565 ms |
| CPU only (4 cores) | **Hy-MT3-1.8B**; Gemma 4 E4B QAT if two seconds a line is fine | | | 44.2 / – (30 lines) | 240 ms / 0.82 s (E4B: 290 ms / 2.2 s) |

- **Nothing new beats Gemma 4 12B at 12 GB or below.** Re-run on the latest llama.cpp, the 12B scores chrF2 65.8 (66.2 in October) and MetricX 1.82 (1.84). Google's quantisation-aware q4_0 build of it scores the same (66.0 / 1.82) in a smaller file, so recommend that one.
- **The 26B-A4B (a mixture of experts with 4B active) is the best model that is also fast**: chrF2 66.7, MetricX 1.79, the lowest TTFT of the big models (143 ms at load 24–48, 116 ms at load 107–161). But it needs 15.4–16.2 GB loaded here, which does not leave room for OCR on a 16 GB card. It is the pick for 20 GB or more, or for 16 GB with expert offload (`--n-cpu-moe`, not measurable on this unified-memory machine).
- **The quality ceiling is a fine-tune of Qwen3.8-27B for Japanese to English**: chrF2 68.9 (69.0 once a stray closing quote is removed), above Gemini 3.1 Flash-Lite's 66.9 and the cassette Haiku 5.5's 64.2, with MetricX 1.83. It is slow (TTFT p50 0.87–0.96 s here), takes 15.3–15.7 GB, and is an "uncensored" fine-tune by one individual with an unnamed training set. Offer it as an optional download for 24 GB cards, never as a default or bundled ([Candidates](#candidates)).
- **Hy-MT3 is a small step over Hy-MT2** (7B: chrF2 56.7 against 55.7, MetricX 2.24 against 2.14) and loses to Gemma 4 E4B in the same memory (62.2). Hy-MT3's value is the 1.8B at 6 GB and the 30B-A3B (59.5), which is too big for 16 GB and much worse than the 26B-A4B.
- **Not recommended** (measured, below): Index-Translate-omni 9B and 2B, the Rikai 1.4B model; PLaMo 3 Translate and LFM3 for their licences.
- **The real-card PC (12 GB NVIDIA card, 12 GB):** stays Gemma 4 12B, now the QAT file. Nothing here was measured on the real-card PC.

Every number is a comparison between systems: the references were written by Claude Opus 5.5 and no human has reviewed them (translators.md "How it was measured").

## llama.cpp

**Used: build b13007** (commit `8f50b1db9`, 2026-12-05, "1.1.1-dev"), the official `llama-b13007-bin-ubuntu-vulkan-x64.tar.gz` (SHA-256 `4370a434692765106f6be3f57992286e4193bd868c282ee99e82a6b2c7275379`, matches GitHub's digest), run directly on NixOS through nix-ld; it found the 8060S as `Vulkan0`. The newest release tag is **v1.1.1** (2026-12-04, `1579b02`); binaries are published under build tags, and b13007 was the newest one that day. The flake's nixpkgs still has llama.cpp 0.6.0 (b11429), so the survey did not use it except for the A/B below.

What changed since b11429 (1,578 commits, `git log b11429..b13007`), only what matters here:

| Area | Change | Effect on iwannaread |
|---|---|---|
| Server | Default port is now **9931** (#30159, v0.7.0); `-m`/`--model` is required (v0.8.0+); `--jinja` is on by default; `-fit` (fit unset arguments to free memory) is on by default; a router mode exists. | `local-model.sh` passes `--port 18473` and `-m`, so it is unaffected. Do not rely on `llama-server` defaults. |
| Context checkpoints | `--ctx-checkpoints` still defaults to 32; new `-cms/--checkpoint-min-step` (default 8,192 tokens); checkpoints are reference-counted instead of deep-copied (#30137); "vulkan: fix amd iGPU slow checkpoint read" (#30049); several SWA cache fixes. | **Not enough on its own:** Gemma 4 12B with default flags still showed TTFT p50 1,173 ms against 301 ms with `--swa-full --ctx-checkpoints 0` (October: 1,458 against 309). Keep both flags. |
| Vulkan | Many Flash Attention and matmul changes for RDNA3/4 (#31323, #33683, #30146, #30280), stream-k matmul (#28528), mul_mat_vec quantised paths. | Measured below: no gain for this workload. |
| Models | Gemma 4 graph optimisations (#31356, #32342) and 12B label fix (#33275); Hy-MT3 loads as `hunyuan-dense`/MoE with no change; Qwen3.8 and the new Qwen4 (#33626); LFM3, Granite Switch, GLM-5.x. | All candidates below load and answer on b13007. Qwen4-35B-A3B is 35 GB at Q4 (an extra 11.5 GB shard on top of the experts): not run. |
| Reasoning | New `-rea/--reasoning on\|off\|auto` and `--reasoning-effort`. | Not tested; the request-side `chat_template_kwargs {"enable_thinking": false}` still works and was used for every thinking model. |

**Speed, same machine, same minute (A/B, `lm-ab-old-vs-new.txt`).** `llama-bench -fa 1 -ngl 999 -p 512,32 -n 32 -r 3`, old (b11429 from the flake) and new alternating, two rounds, load 42–55:

| Model | pp512 old → new | pp32 old → new | tg32 old → new |
|---|---|---|---|
| Hy-MT2-7B Q4_K_M | 829, 839 → 626, 688 | 350, 183 → 343, 343 | 32.4, 33.7 → 35.5, 35.8 |
| Gemma 4 12B QAT q4_0 | 632, 613 → 549, 458 | 301, 309 → 318, 286 | 23.5, 20.1 → 23.3, 20.7 |

Large-batch prompt processing (pp512) is 13–25% slower on the 8060S in b13007; the short prompts and token generation that a translated line uses (about 30–45 new tokens, 14 generated) are unchanged within noise (Hy-MT2 generation +6–10%). There is no speed reason to upgrade and none to avoid it.

**`scripts/remote/local-model.sh` is still valid.** Its server line (`-ngl 999 -c 4096*N -np N -fa auto --jinja --swa-full --ctx-checkpoints 0 --host 127.0.0.1 --port …`) loaded and answered on b13007 with 1 and 2 slots for five models with no warnings (`lm-mem-probe.tsv`). To move to b13007 change `release=llama-b13007` and `release_sha=4370a434692765106f6be3f57992286e4193bd868c282ee99e82a6b2c7275379` (the tarball unpacks to `llama-b13007/`). The Ubuntu build was not run on Fedora here.

## Candidates

Searched through the Hugging Face API on 2026-12-05 (`lm-hf-survey-query.py`; `lm-hf-survey.tsv`; `lm-hf-candidates.tsv` has revision, date, licence and gating of every repository considered). 3,217 repositories created since 2026-10-18 matched a translation, Japanese, VN or model-maker search; the new ones that matter:

| Model | Repo @ commit | Quant, size | Licence (read at that revision) | Result |
|---|---|---|---|---|
| **Hy-MT3-7B** (2026-11-17) | `tencent/Hy-MT3-7B-GGUF@4447cb3fa166b0a9b7219fe942a7fa979ac46423` | Q4_K_M, 5.15 GB | Apache-2.0 (card and `LICENSE.txt`) | chrF2 56.7, MetricX 2.24; beaten by Gemma 4 E4B |
| **Hy-MT3-1.8B** | `tencent/Hy-MT3-1.8B-GGUF@02969629feae5b30a9c084179517a5de188f8862` | Q4_K_M, 1.35 GB | Apache-2.0 | 51.1 / 2.49; fastest, the 6 GB pick |
| **Hy-MT3-30B-A3B** | `tencent/Hy-MT3-30B-A3B-GGUF@f42e8581c94e4d1b2259d6171fa199a7fae56edd` | Q4_K_M, 19.5 GB | Apache-2.0 | 59.5 / 2.14, TTFT 293 ms; too big for 16 GB, far below the 26B-A4B; file removed |
| **Gemma 4 E4B QAT** | `google/gemma-4-E4B-it-qat-q4_0-gguf@4b4a2c1d584be7264f87aac328a1bc739ce81b6c` | q4_0, 5.15 GB | Apache-2.0 (card; its licence link is the Gemma 4 page, which is the Apache-2.0 text) | 62.2 / 2.01 |
| **Gemma 4 12B QAT** | `google/gemma-4-12B-it-qat-q4_0-gguf@29d097773436b69ff9feafd636ab4cf873786537` | q4_0, 6.98 GB | Apache-2.0 (same) | 66.0 / 1.82 |
| **Gemma 4 26B-A4B QAT** | `google/gemma-4-26B-A4B-it-qat-q4_0-gguf@d1c082be9cf3c8a514acf63b8761f4b41935842e` | q4_0, 14.4 GB | Apache-2.0 (same) | 66.7 / 1.79 |
| **Qwen3.8-27B heretic JA→EN** (VN-style fine-tune, 2026-11-30) | `mradermacher/Qwen3.8-27B-Ultra-Uncensored-Heretic-Japanese-to-English-Translator-GGUF@fe90bfbe4b164d6d82e2183b975622e5e297e097` (quant of `llmfan46/…`) | IQ4_XS, 15.4 GB | Apache-2.0 (card; base `Qwen/Qwen3.8-27B`) | 68.9 / 1.83; see the caveats |
| Qwen3.8-27B base (control) | `unsloth/Qwen3.8-27B-GGUF@4af51b3542f775b0a8e4b310bfb3f17e01c306c9` | UD-IQ4_XS, 14.4 GB | Apache-2.0 | 63.8 / 2.03: the fine-tune adds 5 chrF2; file removed |
| Index-Translate-omni 9B / 2B (2026-11-05) | `IndexTeam/Index-Translate-omni-9B-GGUF@69f4182…`, `…-2B-GGUF@41eb7bb…` | Q4_K_M, 5.63 / 1.56 GB | Apache-2.0 | 9B: 58.5 / 1.97, TTFT 413 ms (slower than Gemma E4B at lower quality); 2B: 36.3 / 6.66, copied speaker names in 3 lines; files removed |
| Rikai JP→EN 1.4B (2026-11-04) | `rikai-translate/rikai-jp-eng-Bench-265-1.4B@a5f6a57b8496f04f36352d308abd579bc054624b` | Q4_K_M, 0.93 GB | MIT | 17.4 / 9.99; left Japanese in 109 of 300 lines (it expects its own prompt); file removed |
| Baseline: Gemma 4 12B Q4_K_M | `unsloth/gemma-4-12b-it-GGUF@fc034cfff751157913579611efad8462ac1be606` | Q4_K_M, 7.12 GB | Apache-2.0 | 65.8 / 1.82; file removed (the QAT file replaces it) |
| Baseline: Hy-MT2-7B | `tencent/Hy-MT2-7B-GGUF@ab8472660ac61fac25f1af43fac2599d52a8a775` | Q4_K_M, 4.62 GB | Apache-2.0 | 55.7 / 2.14; kept (an earlier download, not this survey's) |

Looked at and not run:
- **Licence excludes them:** PLaMo 3 Translate 0.8B/2B/8B/31B (`pfnet`, 2026-10-27): the PLaMo Community Licence allows commercial use only after registering with PFN and below ¥1 billion revenue; LFM3 (`LiquidAI`, "lfm1.0"); `catsaiagency/Noir-0.8B-ja-en` ("catsai-model-license"); TranslateGemma (Gemma-terms licence, gated upstream).
- **Wrong shape:** `tencent/Hy-SimulMT-30B-A3B` (simultaneous translation, no licence tag); `tencent/TiMiHOKGameTranslator` (no licence, no GGUF); `fumetodev/Index-Translate-2B-JP-Manga-Finetune-v1` (2026-10-11, manga; its card says it needs its own Chinese prompt and answers English only, so the product's prompt would measure it off its format; downloaded 1.3 GB, removed); `athomeow/gemma4-26b-a4b-vn-translate-test` (no licence or card); `enjay27/Hy-MT3-Blue-Protocol-Translator-JA-KO` (Korean target).
- **Too big:** Qwen4-35B-A3B (35 GB at Q4), Index-Translate-omni-35B, Gemma 4 31B and PLaMo 31B (both above 16 GB at Q4).
- **VN-specialised fine-tunes since 2026-10-18** that I found through the API: the Qwen3.8-27B heretic above, and small community fine-tunes of Hy-MT/Gemma/Index with no licence tag or card. No new 7–14B VN model from a known lab turned up; the search is by name and tags, so a model with an unrelated name could be missed.

**The heretic fine-tune, honestly.** Its card says: Qwen3.8-27B "decensored" with the Heretic project's Arbitrary-Rank Ablation (refusals 4/100 against 100/100), then fine-tuned on an unnamed Japanese to English dataset. Apache-2.0 on the card allows redistribution and commercial use; the training data's licence is unknown, and the model is one individual's upload. It leaves a stray closing `"` on 116 of 300 lines (it imitates `「…」`); the product cleaner would have to drop an unmatched trailing quote (chrF2 69.03 with that done, `lm-chrf-local-qwen38-27b-heretic-jaen-product-unquoted.json`). It is the only model here that rendered 苦しゅうない archaically ("thou mayest be at ease") and it is as good as Gemma on MetricX (1.83 against 1.82), so its chrF2 lead of 3 points is less certain than it looks.

## How it was measured

As translators.md "How it was measured": the 300-line `eval/mt/vn-lines-v1.jsonl` scene by scene, warm, the product's `SYSTEM_PROMPT` verbatim from `translators-product-system-prompt.txt` (unchanged in `crates/translate/src/context.rs`; only `set_source_note` was added since), `--strict-clean`, S3's sampling (temperature 0.1, top-k 40, top-p 0.95, min-p 0.05, repeat penalty 1.1, seed 42, `max_tokens` 256), `llama-server -ngl 999 -c 8192 -np 1 -fa auto --jinja`, thinking off for Gemma 4 and Qwen. chrF2 by `tools/mt-eval`, MetricX-24 hybrid large on CPU (4 threads; the model files were no longer in `.cache/models` and were re-downloaded at the revisions `tools/mt-eval/README.md` names). Gemma 4 runs use `--swa-full --ctx-checkpoints 0` except the first baseline row. Tooling changes: `compare-local.sh` takes `PREFIX` and `LLAMA_DIR` (a release build), `compare-summary.sh` takes `PREFIX`; new `hf-fetch.sh` (pinned download, SHA-256 against the LFS oid, MANIFEST line, `--remove`), `run-model-survey.sh`, `mem-probe.sh`, `lang-check.py`, `screen-answers.py` (all in `spikes/ttft/scripts/`).

GPU sharing: before every run `run-model-survey.sh` waits while another `llama-server` or `ollama` runs; `lm-foreign-processes.log` records what it found (nothing, at every start). Loads were 17–161 (1-minute, start/end of each run in `lm-summary.csv`), so read TTFT as a ratio, not an absolute.

Haiku 5.5 is not re-run: its chrF2 is the cassette replay through the product's session, `eval/mt/gates.json`, 2026-12-02: **64.17** (chrF2++ 63.02). The live run of 2026-10-18 (translators.md) gave chrF2 62.99, MetricX 2.35 and TTFT p50 657 ms, whole line 808 ms; no cloud calls were made.

## Results

### Product prompt, 300 lines

Sorted by chrF2. TTFT and whole-line time are the first run of each model; the 1-minute load at start/end is in the last column. "Loaded" is the GPU memory rise (GTT) at `-c 8192 -np 1`.

| Model | chrF2 | chrF2++ | first 100 | MetricX-24 ↓ | TTFT p50 / p95 | Line p50 / p95 | Loaded | Load |
|---|---|---|---|---|---|---|---|---|
| Qwen3.8-27B heretic JA→EN IQ4_XS | **68.89** | 66.69 | 65.91 | 1.83 | 965 / 3,295 ms | 2,368 / 5,213 ms | 15.6 GB | 70 / 76 |
| Gemma 4 26B-A4B QAT, swa-full + no checkpoints | 66.68 | 65.67 | 65.84 | **1.79** | 143 / 335 ms | 565 / 1,025 ms | 16.3 GB | 49 / 25 |
| Gemma 4 12B QAT, same flags | 65.99 | 64.88 | 65.59 | 1.82 | 232 / 721 ms | 1,183 / 2,122 ms | 10.2 GB | 35 / 105 |
| Gemma 4 12B Q4_K_M, same flags (baseline) | 65.77 | 64.72 | 64.80 | 1.82 | 301 / 754 ms | 1,209 / 2,436 ms | 10.2 GB | 63 / 32 |
| Gemma 4 12B Q4_K_M, default flags (baseline) | 65.77 | 64.67 | 63.58 | 1.83 | 1,173 / 2,776 ms | 2,093 / 3,941 ms | 8.1 GB | 26 / 47 |
| Qwen3.8-27B base UD-IQ4_XS (control) | 63.76 | 62.75 | 62.81 | 2.03 | 891 / 3,109 ms | 1,999 / 4,528 ms | 14.2 GB | 48 / 86 |
| Gemma 4 E4B QAT, same flags | 62.22 | 60.95 | 58.56 | 2.01 | 100 / 370 ms | 526 / 1,080 ms | 6.1 GB | 78 / 61 |
| Hy-MT3-30B-A3B Q4_K_M | 59.51 | 57.80 | 57.50 | 2.14 | 293 / 605 ms | 778 / 1,330 ms | 19.5 GB | 30 / 50 |
| Index-Translate-omni-9B Q4_K_M | 58.48 | 56.77 | 54.93 | 1.97 | 413 / 726 ms | 919 / 1,463 ms | 5.9 GB | 47 / 62 |
| Hy-MT3-7B Q4_K_M | 56.69 | 55.26 | 53.86 | 2.24 | 155 / 419 ms | 669 / 1,106 ms | 6.5 GB | 89 / 44 |
| Hy-MT2-7B Q4_K_M (baseline) | 55.66 | 54.16 | 50.87 | 2.14 | 184 / 516 ms | 784 / 1,361 ms | 6.0 GB | 33 / 57 |
| Hy-MT3-1.8B Q4_K_M | 51.06 | 49.36 | 49.67 | 2.49 | 82 / 272 ms | 359 / 673 ms | 2.1 GB | 61 / 115 |
| Index-Translate-omni-2B Q4_K_M | 36.25 | 34.42 | 36.31 | 6.66 | 120 / 332 ms | 361 / 729 ms | 1.7 GB | 63 / 49 |
| Rikai JP→EN 1.4B Q4_K_M | 17.41 | 15.42 | 18.21 | 9.99 | 42 / 163 ms | 206 / 538 ms | 1.6 GB | 37 / 35 |

For reference from translators.md (2026-10-18, same prompt): Gemini 3.1 Flash-Lite 66.86 / 1.91, Haiku 5.5 live 62.99 / 2.35, Sugoi-14B-Ultra 56.90 / 2.22, Qwen3.5-9B 56.06 / 2.31.

Against October, the two baselines moved by less than half a point (Gemma 4: 66.20 to 65.77; Hy-MT2: 56.11 to 55.66, MetricX 2.08 to 2.14): the build changed their numerics slightly, so differences under one point between runs of different builds are noise. Gemma 4 with the `--swa-full --ctx-checkpoints 0` flags and without them score the same (65.77), as they should.

Format problems left after the product clean-up were zero for every model except the three that failed: Index-2B (3 lines with a speaker name, 3 multi-line), Rikai (109 lines with Japanese left), and the heretic's stray quote. Raw speaker-name echoes before the clean-up: Gemma E4B 0, 26B-A4B 1, 12B 2–12, Hy-MT3-7B 7, Hy-MT2 17, Hy-MT3-1.8B 26, heretic 26.

### Speed

Second pass: the first 100 lines of each finalist back to back, same server flags, `lm-summary-pass2-cpu.csv` (loads 31–161: other users' jobs came and went during the pass):

| Model | TTFT p50 / p95 | Line p50 / p95 | Load start / end |
|---|---|---|---|
| Hy-MT2-7B | 100 / 284 ms | 503 / 701 ms | 33 / 32 |
| Hy-MT3-7B | 163 / 284 ms | 674 / 979 ms | 31 / 50 |
| Gemma 4 E4B QAT | 178 / 713 ms | 704 / 1,534 ms | 51 / 85 |
| Gemma 4 12B Q4_K_M | 356 / 847 ms | 1,454 / 2,894 ms | 97 / 87 |
| Gemma 4 12B QAT | 233 / 596 ms | 1,043 / 2,081 ms | 89 / 159 |
| Gemma 4 26B-A4B QAT | **116 / 218 ms** | 445 / 631 ms | 161 / 107 |
| Qwen3.8-27B heretic | 867 / 2,048 ms | 2,174 / 3,038 ms | 100 / 33 |

The MoE's speed held at a load of 161. A dense 27B is 7× slower to the first word than the 26B-A4B for 2 chrF2 more; on this GPU, "almost instant" excludes it. llama-bench (b13007, `lm-llama-bench-*.txt`; load and spread in the files): Gemma 4 26B-A4B pp512 1,244 / tg32 51.4 tok/s; 12B QAT 405 / 17.0; E4B 1,531 / 42.9; Hy-MT3-7B 592 / 24.5; Hy-MT3-1.8B 2,521 / 93.2; Qwen3.8-27B heretic 217 / 10.4. The A4B generates about three times as fast as the 12B because only 4B parameters are read per token.

**Memory with the app's flags** (`lm-mem-probe.tsv`; `-c 4096` per slot, `-np` = slots, `--swa-full --ctx-checkpoints 0`, GTT rise after load and one request): 1 slot / 2 slots: 26B-A4B QAT 15.4 / 16.2 GB; Qwen3.8-27B heretic 15.3 / 15.7; 12B QAT 8.9 / 10.3; Hy-MT3-7B 6.1 / 6.6; E4B QAT 5.8 / 6.0. These are Vulkan buffers on this machine; CUDA's differ somewhat, and OCR and the overlay need GPU memory on top (not measured here). An attempt to keep E4B's per-layer embeddings on the CPU (`-ot per_layer_token_embd.weight=CPU`) changed nothing here, which on a unified-memory GPU proves nothing about a discrete one.

### CPU only

`taskset -c 0-3`, `--device none -ngl 0 -t 4`, 30 lines, product prompt (`lm-*-product-cpu4.*`, `lm-cpu-bench.txt`); other users' load was 17–44, so these are rough. The machine's Zen 5 cores are faster than a typical laptop's.

| Model | pp512 / tg16 tok/s | TTFT p50 / p95 | Line p50 / p95 | chrF2 on those 30 lines |
|---|---|---|---|---|
| Hy-MT3-1.8B Q4_K_M | 274 / 33.7 | 240 / 683 ms | 817 / 1,786 ms | 44.2 |
| Gemma 4 E4B QAT | 205 / 15.8 | 290 / 1,965 ms | 2,203 / 20,483 ms | 50.8 |
| Hy-MT3-7B Q4_K_M | 50 / 6.1 | 910 / 3,134 ms | 3,349 / 11,196 ms | 48.7 |

CPU only **is usable for Hy-MT3-1.8B**: under a second a line, and the quality of a 1.8B (it mistranslates idioms and names more often; chrF2 51 on 300 lines against Gemma 12B's 66). E4B is better but takes about two seconds a line with a 20 s worst case (load spikes). The 7B is too slow on four cores. (These 30-line chrF2 values are not comparable with the 300-line ones.)

### Spanish and German (30 lines, no reference)

Every tenth line of the eval set (`lm-lines-30.jsonl`) with the product prompt's "English" replaced by "Spanish" / "German" (`lm-system-prompt-es.txt`, `-de.txt`). `lang-check.py` flags an answer that has more English than target-language stop words or any kana/kanji; its flagged lines were all read by hand (`lm-lang-check-{es,de}.tsv`):

| Model | Spanish: in language / Japanese left | German: in language / Japanese left | Notes |
|---|---|---|---|
| Gemma 4 26B-A4B QAT | 30 / 0 | 30 / 0 | German: wrapping `„…“` on 1 line |
| Gemma 4 12B QAT | 30 / 0 | 29 / 1 | German s06-10 kept the Japanese speaker prefix `アルベルト「…」`; Spanish: 3 speaker-name echoes |
| Gemma 4 12B Q4_K_M | 30 / 0 | 30 / 0 | |
| Gemma 4 E4B QAT | 30 / 0 | 30 / 0 | cleanest on format |
| Hy-MT3-7B | 30 / 0 | 30 / 0 | translated the speaker's name and echoed it: `Rey: "…"`, `König: „…“` (s06-10), which the cleaner cannot know to strip |

The heuristic flagged 0–4 lines per model (Spanish 1–4, German 0–3), every one a false alarm: short or punctuation-heavy lines such as "¿Aló? ¿Mio?", "Echt jetzt, ausgerechnet jetzt ...!" or "Äh!? I-Ich bitte um Verzeihung!" that the stop-word lists miss; the one true Japanese leak (12B QAT, s06-10) it caught. So all five models stay in the language; the findings are the two format leaks above. Gemma 4 has the register right more often ("¡No me jodas!" for a swear, "Echt jetzt, ausgerechnet jetzt…"), but with no reference this is a read of 30 lines, not a score.

### On-screen text (20 blocks)

The 20 OCR'd menu texts of `crates/translate/tests/live_screen_text.rs`, product prompt, same read by hand (`lm-screen-text-answers.tsv`, 11 models side by side). Every model got the voice actor's name wrong (translators.md: only Gemini read it right). Items I scored by hand, with the Japanese in view; the same read for every model:

| Model | Clear errors | Which (item numbers in `lm-screen-text-answers.tsv`) |
|---|---|---|
| Gemma 4 12B Q4_K_M, 12B QAT, 26B-A4B QAT | 0 | |
| Qwen3.8-27B heretic | 0 | |
| Hy-MT3-30B-A3B | 0 | the button bar (11) keeps the doubled 選択 as "Selection, Selection" |
| Qwen3.8-27B base | 1 | 解放 as "Unleash" (18) |
| Hy-MT3-7B | 0 | but a trailing full stop on 17 of 20 labels ("Help.", "Unlock.", "Story.") |
| Gemma 4 E4B QAT | 2 | a song title garbled (9); the button bar's order scrambled: "… Quick Play Confirm Rewards Return" (11) |
| Index-Translate-omni-9B | 2 | a heading read literally (13); "Arrange" for チャレンジ (14) |
| Hy-MT2-7B | 3 | the 選択R…決定 button bar collapsed to "Confirm" (2, as in October); a game term misspelt (7); "+オプション" became "Options" (8) |
| Hy-MT3-1.8B | 4 | the button bars turned into sentences ("Confirm switching to selected R illustration submenu and voice playback.", "… Confirm return?") (2, 11); the song title without its subject (9); "Liberation" (18) |

Items 13 and 14 are OCR garbage in the source (人助[け, 楽ャレンジ), so "Fun Challenge" or "Easy Challenge" are not scored as errors. The voice actor's name (10) is wrong in all 11.

Hy-MT3-7B's full stops would show in the overlay unless the cleaner strips them from short labels.

### Hard lines (product prompt)

| Line | Reference | Gemma 12B QAT | Gemma 26B-A4B | Qwen3.8 heretic | Hy-MT3-7B |
|---|---|---|---|---|---|
| s09-13 勉強していただけると | …bring the price down a little more. | …put in a bit more effort | …sharpen that price a bit more | …you'd studied this a little more | …do a bit more homework |
| s13-14 苦しゅうない | Mm, very well. I shall accept. | Hmm, I suppose it wouldn't hurt. | Very well, I shall accept. | Mm, thou mayest be at ease. | Mm-hmm, not too bitter. |
| s08-13 お福殿 | Ofuku-dono, please step back inside. | …please retreat to the back. | …get back into the house. | …go back inside. | …retreat to the back. |

On 勉強 the 26B-A4B, E4B and Hy-MT3-30B read it as haggling over the price (in October only the cloud models did); the others did not. On 苦しゅうない the 26B-A4B and the base Qwen3.8 matched the reference ("Very well, I shall accept."), E4B and Hy-MT3-30B got the sense of consent, the heretic made it archaic, and the 12B QAT and Hy-MT3-7B got it wrong.

## Ollama

Official library entries (ollama.com, 2026-12-05; not pulled here, and the library's weights were not compared byte for byte with the Hugging Face files): `gemma4:e4b-it-qat`, `gemma4:12b-it-qat`, `gemma4:26b-a4b-it-qat` (also `gemma4:12b-it-q4_K_M`); `qwen3.8:27b` and `27b-q4` (the base model, not the fine-tune); `qwen4:35b-a3b`. There is **no official Hy-MT3 or Hy-MT2 entry** and none for the heretic fine-tune; Ollama pulls any Hugging Face GGUF as `hf.co/<owner>/<repo>:<quant>`, e.g. `hf.co/tencent/Hy-MT3-1.8B-GGUF:Q4_K_M` (documented by Ollama, not tried here). Not tried: whether Ollama's `gemma4` tags match the Hugging Face QAT files, or how the app should switch thinking off through Ollama.

## What the iwr-local-ai lane should take from this

- Default list by free GPU memory: 6 GB Hy-MT3-1.8B, 8 GB Gemma 4 E4B QAT, 12 and 16 GB Gemma 4 12B QAT, 20 GB or more Gemma 4 26B-A4B QAT. CPU-only: Hy-MT3-1.8B.
- Server flags: keep `--swa-full --ctx-checkpoints 0` for Gemma 4; thinking off on every request; pass `--port` and `-m` explicitly.
- Cleaner: strip an unmatched trailing quote and a full stop after a short label; handle a translated speaker name before a colon (`Rey: "…"`).
- Pin llama.cpp b13007 (or later) and `release_sha` above; per-model hashes, sizes and commits are in the Answer's tables and `lm-manifest.tsv`.

## Failures and caveats

- **Load.** 17–161 during local runs; local TTFT varies 2× with it (Gemma 4 12B: 301 ms at load 63→32, 356 ms in the second pass at 97→87, 233 ms for the QAT at 89→159). The quality numbers are deterministic and unaffected.
- **The sample.** 300 lines of one set of references, unreviewed. chrF2 and MetricX disagree on the heretic (+3 chrF2, +0.01 MetricX over Gemma 12B) and on Index-9B (MetricX 1.97 is better than Hy-MT3-7B's and close to Gemma E4B's 2.01 while chrF2 trails by 4), so treat gaps under 2 chrF2 as ties.
- **Not measured:** a 12 GB NVIDIA card or any discrete GPU (so no PCIe cost for expert offload and no CUDA memory), Fedora with the Ubuntu build, cold TTFT, the app's own pipeline (glossary, summary refresh, area mode), long sessions.
- **A script slip:** the first queue's wait loop matched its own shell and never started the Spanish runs; they were restarted with `pgrep -x`. A `pkill -f` killed my own shell once. No run was lost.
- **Disk:** mid-survey, `.cache/models` moved to `/data/iwannaread/models` (a symlink stays at the old path; 56 GB there at the end) and llama.cpp builds and scratch went to `/data/iwannaread/model-survey/`. The losers' files were deleted and are marked `removed 2026-12-05` in `MANIFEST.tsv` (copy: `lm-manifest.tsv`). Kept: the picks above, Hy-MT2-7B and the MetricX files.

## Commands

From the repo root, inside `nix develop --builders ""`. Models are pinned by `spikes/ttft/scripts/hf-fetch.sh OWNER/REPO FILE…` (SHA-256 checked against the LFS oid, MANIFEST line written).

```sh
# llama.cpp b13007, the official Vulkan build
curl -L -o l.tgz https://github.com/ggml-org/llama.cpp/releases/download/b13007/llama-b13007-bin-ubuntu-vulkan-x64.tar.gz
sha256sum l.tgz   # 4370a434692765106f6be3f57992286e4193bd868c282ee99e82a6b2c7275379
export LLAMA_DIR=$PWD/.cache/llama/b13007/llama-b13007
# One candidate: 300 lines + llama-bench, then the 20 screen texts
NT='{"chat_template_kwargs":{"enable_thinking":false}}'
SUFFIX=-product-tuned spikes/ttft/scripts/run-model-survey.sh gemma4-12b-qat \
  .cache/models/google__gemma-4-12B-it-qat-q4_0-gguf/gemma-4-12b-it-qat-q4_0.gguf "$NT" "--swa-full --ctx-checkpoints 0"
# MetricX (CPU, 4 threads), summary
tools/mt-eval/metricx/run-metricx.sh docs/verification/phase2/local-models-2026-12/lm-local-gemma4-12b-qat-product-tuned.jsonl \
  docs/verification/phase2/local-models-2026-12/lm-metricx-local-gemma4-12b-qat-product-tuned.json --threads 4
OUT=docs/verification/phase2/local-models-2026-12 PREFIX=lm spikes/ttft/scripts/compare-summary.sh --json $OUT/lm-summary.json RUN…
# Spanish / German (30 lines, no reference)
OUT=$OUT PREFIX=lm STRICT=1 NO_BENCH=1 LIMIT=30 LINES=$OUT/lm-lines-30.jsonl SCENES_FILE=eval/mt/vn-scenes-v1.jsonl \
  PROMPT_FILE=$OUT/lm-system-prompt-es.txt SUFFIX=-product-es SERVER_ARGS="--swa-full --ctx-checkpoints 0" \
  spikes/ttft/scripts/compare-local.sh gemma4-12b-qat <gguf> "$NT"
python3 -I spikes/ttft/scripts/lang-check.py es $OUT/lm-local-*-product-es.jsonl
# CPU only: taskset -c 0-3 with SERVER_ARGS="--device none -ngl 0 -t 4"; memory: spikes/ttft/scripts/mem-probe.sh NAME GGUF SLOTS
# Old vs new llama.cpp: nix shell --builders "" github:NixOS/nixpkgs/<flake.lock rev>#llama-cpp-vulkan -c llama-bench … against $LLAMA_DIR/llama-bench, alternating
```

## Evidence (`docs/verification/phase2/local-models-2026-12/`)

| Files | What they hold |
|---|---|
| `lm-summary.{csv,json}`, `lm-summary-pass2-cpu.{csv,json}` | One row per run: timings, chrF2, MetricX, format counts, load |
| `lm-local-<run>.jsonl`, `lm-run-local-<run>.log`, `-props.json`, `-sampling.csv` | Per-request records, the harness log with load and GPU memory, server settings, 1 Hz sampler |
| `lm-chrf-local-<run>.{json,txt}`, `-lines.csv`, `lm-metricx-local-<run>.json`, `lm-metricx.log`, `lm-format-local-<run>.json` | Scores and format checks |
| `*-product-screentext.*`, `lm-screen-text-answers.tsv` | The 20 screen texts |
| `*-product-es.*`, `*-product-de.*`, `lm-lang-check-{es,de}.tsv`, `lm-lines-30.jsonl`, `lm-system-prompt-{es,de}.txt` | Spanish and German |
| `*-product-pass2.*`, `*-product-cpu4.*`, `lm-cpu-bench.txt`, `lm-llama-bench-*.txt`, `lm-ab-old-vs-new.txt`, `lm-mem-probe.tsv` | Speed, CPU, memory, old vs new llama.cpp |
| `lm-hf-survey*.{tsv,py}`, `lm-hf-candidates.tsv` | The Hugging Face survey and the repositories considered |
| `lm-manifest.tsv`, `lm-foreign-processes.log`, `lm-pass2-order.log` | Downloaded files (repo, commit, file, size, SHA-256, removal), other processes seen at each start |
