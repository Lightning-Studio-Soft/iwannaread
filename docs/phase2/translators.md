# Translators: speed and quality for the real-card PC

**Question.** Is there a translator that answers faster than the current default, Claude Haiku 5.5 through OpenRouter, and is still good enough? The target is "almost instant" on the real-card PC: Fedora 43 KDE, a 12 GB NVIDIA card with 12 GiB (about 11.5 GiB free), a Ryzen 5 9600X.

Run on 2026-10-18 on the workstation (not on the real-card PC), headless: every llama-server bound to 127.0.0.1, no windows opened. Evidence: `docs/verification/phase2/translators/` (every file starts with `translators-`).

## Answer

- **Gemma 4 12B, run locally, is the answer for the real-card PC.** With the product's prompt it scored chrF2 66.2 on the 300-line set against 63.0 for Haiku 5.5 in the same conditions, and MetricX-24 1.84 against 2.35 (lower is better; the best of all candidates). Its answers were clean: no speaker names, no commentary, no Japanese left. On 20 screen texts OCR read from the console game's official screenshots it made one error (a voice actor's name), Haiku two. It is Apache-2.0, 7.1 GB as Q4_K_M, and took 7.9 GiB of GPU memory with an 8k context here.
  - On this workstation's iGPU it is slow: TTFT p50 about 0.3 s with the right server flags, 0.5–1.5 s without. **On a 12 GB NVIDIA card it should show the first words about 0.06–0.14 s after a line is sent and finish a line in about 0.3–0.4 s. That is an estimate, not a measurement:** it scales this machine's numbers by public benchmarks of the two GPUs ([A 12 GB NVIDIA card: an estimate](#a-12-gb-nvidia-card-an-estimate)). Haiku took 0.66 s to the first word and 0.81 s for the line (p50, measured).
  - It needs two llama-server settings: thinking off (`chat_template_kwargs: {"enable_thinking": false}`), and no context checkpoints (`--ctx-checkpoints 0`, best with `--swa-full`). With the defaults it either never answers (it thinks until `max_tokens`) or spends 0.4–1.3 s per line on context checkpoints (measured here; what that costs on the user's GPU is unknown).
  - Where it is weaker than the cloud models: idioms (勉強していただけると as "do a bit more homework", 苦しゅうない as "it would not be a problem") and rough speech (chrF2 58.4 against Haiku's 61.9).
- **No cloud model was both much faster than Haiku and as good.**
  - Gemini 3.1 Flash-Lite was the best translator by chrF2 (66.9; MetricX 1.91, second to Gemma 4) and slightly faster than Haiku (TTFT p50 584 vs 657 ms), at about 4× Haiku's price ($0.32 vs $0.07 per 1,000 lines; OpenRouter served it with no prompt caching).
  - The really fast cloud answers (gpt-oss-120b on Groq or Cerebras, 250–320 ms; Qwen3.8-27B on Cerebras, about 340 ms) translated at about Sugoi's level (chrF2 56; Qwen3.8 58 on the first 100 lines, where Sugoi had 56 and Haiku 63), and Qwen3.8 on Cerebras costs about 18× Haiku.
- **Sugoi-14B-Ultra, Hy-MT2-7B, Qwen3.5-9B and Shisa v2.1 14B all land at chrF2 about 56**, well under Haiku's 63. MetricX disagrees for these: it puts Hy-MT2 (2.08), Sugoi (2.22) and Qwen3.5 (2.31) slightly ahead of Haiku (2.35) ([chrF and MetricX disagree about Haiku](#chrf-and-metricx-disagree-about-haiku)). Both metrics put Gemma 4 and Gemini 3.1 Flash-Lite on top. Hy-MT2-7B is by far the fastest (TTFT p50 85 ms here, about 30 ms estimated on the user's GPU), a fallback if speed must win over quality; it dropped most of a button bar on the screen-text check.
- **Next, on the real-card PC (only with the user's go-ahead):** `llama-bench` and one 300-line run of Gemma 4 12B with the flags above, to replace this estimate with a measurement.

## Candidates

### Local (llama.cpp GGUF, all fit 12 GiB)

Chosen from what Hugging Face actually had on 2026-10-18 (searched through its API; the candidates' metadata is in `translators-hf-candidates.tsv`): VN- or JA→EN-specialised models and current 7–14B multilingual instruct models.

| Model | GGUF (repo @ revision) | File | Base | Licence | Could ship |
|---|---|---|---|---|---|
| **Sugoi-14B-Ultra** Q4_K_M (S3's model, re-run) | `sugoitoolkit/Sugoi-14B-Ultra-GGUF` @ `d8dd836` | 8.99 GB | Qwen2.5-14B-Instruct, VN translation fine-tune | Apache-2.0 | yes |
| **Hy-MT2-7B** Q4_K_M | `tencent/Hy-MT2-7B-GGUF` @ `ab84726` | 4.62 GB | Tencent's translation model (2026-05), 33 languages | Apache-2.0 (`LICENSE.txt` in the repo) | yes |
| **Qwen3.5-9B** Q4_K_M | `unsloth/Qwen3.5-9B-GGUF` @ `3885219` | 5.68 GB | `Qwen/Qwen3.5-9B`, hybrid thinking (off here) | Apache-2.0 | yes |
| **Gemma 4 12B it** Q4_K_M | `unsloth/gemma-4-12b-it-GGUF` @ `fc034cf` | 7.12 GB | `google/gemma-4-12B-it` (2026-05) | Apache-2.0 (card: "License: Apache 2.0", `license_link` the Gemma 4 licence page) | yes |
| **Shisa v2.1 unphi4 14B** Q4_K_M | `mradermacher/shisa-v2.1-unphi4-14b-GGUF` @ `3f30448` | 8.89 GB | phi-4 with Shisa's JA/EN training (2025-11) | MIT | yes |

Each file was downloaded pinned to its commit, its SHA-256 checked against the Hugging Face LFS oid, and recorded in `.cache/models/MANIFEST.tsv` (with the READMEs and Tencent's licence file). New downloads: 26.3 GB.

Looked at and not run:
- **VNTL** (`lmg-anon/vntl-llama3-8b-v2-gguf`, 2025-01): trained on its own completion format (`<<JAPANESE>>`/`<<ENGLISH>>` blocks), not a chat prompt, and older than Sugoi-14B-Ultra. Through the product's chat prompt it would be measured off its format.
- **Sugoi-32B-Ultra**: about 19 GB at Q4, does not fit 12 GiB. No newer Sugoi release exists.
- **Gemma 4 26B-A4B, Qwen3.6-35B-A3B, Hy-MT2-30B-A3B** (MoE): 16–20 GB at Q4; they would need expert offload to the CPU.
- **TranslateGemma 12B**: Gemma licence, gated, and its own structured chat format.
- **shisa-de-2**: despite the name, a decision model (yes/no and option readout), not a translator.

### Cloud (OpenRouter), screened on 10 lines

OpenRouter listed 471 models on 2026-10-18 (`translators-openrouter-models.tsv`: id, prices, context, date added). Fast and cheap candidates were screened on the first 10 lines (scene s01), warm, one provider pinned each (`translators-screen-*`). chrF2 on 10 lines is noise (Haiku scored 49.5 there and 63–64 on 300 lines); the screen was for speed, errors and format.

| Model | Provider | Settings | TTFT p50 / p95 | Errors | Note |
|---|---|---|---|---|---|
| anthropic/claude-haiku-5.5 | Anthropic | reasoning low, cache_control | 607 / 819 ms | 0 | the baseline |
| openai/gpt-6-luna | OpenAI | reasoning none | 887 / 1077 ms | 0 | slower than Haiku |
| google/gemini-3.1-flash-lite | Google AI Studio | reasoning minimal | 569 / 858 ms | 0 | **picked** |
| google/gemini-3.5-flash-lite | Google AI Studio | reasoning minimal | 527 / 1036 ms | 0 | same speed, echoed `Mio「…」` on 9 of 10 |
| inception/mercury-2.5 | Inception | reasoning low | — | **8 of 10** | spent all 256 tokens reasoning |
| inception/mercury-2.5 | Inception | reasoning none | 473 / 509 ms | 0 | chrF2 38 on the 10 lines |
| openai/gpt-oss-120b | Cerebras | reasoning low | **255** / 489 ms | 0 | fastest; same model as Groq |
| openai/gpt-oss-120b | Groq | reasoning low | 273 / 709 ms | 0 | **picked** (cheaper than Cerebras) |
| openai/gpt-oss-20b | Groq | reasoning low | 489 / 681 ms | 0 | |
| qwen/qwen3.8-27b | Cerebras | reasoning off | 318 / 511 ms | 0 | **picked**, but $0.99/M input |
| google/gemma-4-31b-it | SambaNova | — | 1246 / 3743 ms | 0 | slow |
| tencent/hy-mt2-7b | Tencent | — | 869 / 975 ms | 0 | (also run locally) |
| qwen/qwen3.7-flash | Alibaba | reasoning off | 650 / 1107 ms | 0 | |
| deepseek/deepseek-v4.1-flash | Fireworks | reasoning off | 682 / 2478 ms | 0 | |
| mistralai/mistral-small-2603 | Mistral | — | — / 473 ms | 10, then 1 | rate-limited upstream (HTTP 429), then echoed names |

Prices per million tokens (input / output) at the time: Haiku 5.5 $0.10 / $0.50 (cache reads $0.01); Gemini 3.1 Flash-Lite $0.25 / $1.50; gpt-oss-120b on Groq $0.15 / $0.60, on Cerebras $0.35 / $0.75; Qwen3.8-27B on Cerebras $0.99 / $1.49 (cache reads at the same price).

## How it was measured

The S3 harness (`spikes/ttft`, [S3 report](../spikes/S3-time-to-first-token.md)) unchanged in what it measures: the 300-line set `eval/mt/vn-lines-v1.jsonl` scene by scene, warm (prefix cache pre-warmed per scene, block D append-only with batch drops), TTFT = first non-empty answer text after the request is sent. Percentiles are numpy-linear. chrF2/chrF2++ by `tools/mt-eval` (sacreBLEU-identical); MetricX-24 hybrid large on CPU (`tools/mt-eval/metricx`). The references were written by Claude Opus 5.5 and no human has reviewed them, so read every score as a comparison between systems, not as absolute quality.

Two prompt set-ups, each run for every candidate:

| Set-up | Block A (system prompt) | Clean-up of each answer (for scoring and for block D) |
|---|---|---|
| **S3** (comparable with the S3 report) | `spikes/ttft/src/prompt.rs` | S3's: joins lines, strips `Name:` and one pair of wrapping quotes |
| **Product** (what the app sends) | the product's `SYSTEM_PROMPT` from `crates/translate/src/context.rs` at `89e7f7c`, extracted verbatim (`translators-product-system-prompt.txt`) | `--strict-clean`: the product cleaner's rules for known names (`Name「…」`, `Name, "…"`, `Name:`, `Name -`) and first line only (`crates/translate/src/clean.rs` rules 2 and 4) |

The product set-up is the one that matters for the decision. It still differs from the app in two ways: the glossary is the whole scene's (the app adds terms as they appear), and there is no background summary refresh.

Settings:
- **Local:** llama.cpp 0.6.0 (build 11429, `d812350`), Vulkan, from the `flake.lock` nixpkgs; `llama-server -ngl 999 -c 8192 -np 1 -fa auto --jinja`, as S3. The same sampling for every model, S3's: temperature 0.1, top-k 40, top-p 0.95, min-p 0.05, repeat penalty 1.1, seed 42, `max_tokens` 256. Hybrid-thinking models get `chat_template_kwargs: {"enable_thinking": false}`.
- **Cloud:** OpenRouter's OpenAI-compatible API, one provider pinned with `allow_fallbacks: false`, provider default temperature (as S3's Haiku run), `max_tokens` 256. Haiku keeps S3's top-level `cache_control` and reasoning effort low.
- **Machine:** AMD Ryzen AI MAX+ 395 with a Radeon 8060S iGPU (RADV, Mesa 26.2.4), shared with other users (`translators-hardware.txt`). Every run's log records `/proc/loadavg` at start and end; local runs also have a 1 Hz sampler (`translators-local-*-sampling.csv`). The 1-minute load ran from 6 to 148 during the day, and local latency moves with it (see S3's load analysis).
- **Network:** from this workstation's home connection. DNS lookup of openrouter.ai about 97 ms (uncached), TCP connect about 16 ms, TLS about 23 ms; the harness reuses connections.

Harness changes, all in `spikes/ttft` (24 tests pass, clippy clean):
- `--system-prompt-file` replaces block A.
- `--strict-clean` uses `backend::clean_output_strict` (tested in `clean_output_strict_rules`).
- OpenRouter's `delta.reasoning` counts as thinking, like llama.cpp's `reasoning_content` (test `openai_reasoning_deltas_are_thinking`); it never counted as a token.
- New scripts in `spikes/ttft/scripts/` (shellcheck clean):
  - `compare-local.sh NAME GGUF [EXTRA_JSON]`: llama-server with S3's settings, a warm run, chrF, the format check, llama-bench; `PROMPT_FILE`, `STRICT`, `SERVER_ARGS`, `LIMIT`, `SUFFIX`, `LINES`/`SCENES_FILE` (another eval set).
  - `compare-openrouter.sh NAME MODEL EXTRA_JSON`: the same through OpenRouter, plus the recorded cost and the key's spend counter (`STOP_AT` refuses to start above a spend).
  - `format-check.sh`, `compare-summary.sh`, `compare-estimate.sh`, `compare-plot.sh`, and `or-usage.sh` (the key's spend counter; the key goes to curl on stdin).

`format-check.sh` counts the defects S3 found, which chrF barely sees: speaker name at the start of the raw answer (`Mio: …`, `Mio「…」`, `Kaede, "…"`) and still there after the clean-up; wrapping quotes; more than one line; commentary (the product cleaner's `is_meta` markers plus "translat", "japanese", "note:", "romaji"); kana or kanji left; empty; over three times the reference's length.

## Results

### Product prompt (what the app would show)

300 lines, warm; Qwen3.8 on Cerebras 100 lines (the first 100, s01–s07) to stay within budget. Local latency is this workstation's iGPU, not the user's GPU.

| Candidate | Where | chrF2 | chrF2, first 100 | MetricX-24 ↓ | TTFT p50 / p95 | Total p50 | Problems left | Cost / 1,000 lines | Memory here | Load (1 min) |
|---|---|---|---|---|---|---|---|---|---|---|
| **Gemini 3.1 Flash-Lite** | cloud | **66.86** | 67.08 | 1.91 | 584 / 777 ms | 634 ms | 1: Chinese "呵呵" left in a line | $0.318 | — | 31–42 |
| **Gemma 4 12B** | local | **66.20** | 64.52 | **1.84** | 1458 / 2876 ms | 2241 ms | 0 | free | 7.9 GiB | 83–134 |
| Gemma 4 12B, `--swa-full --ctx-checkpoints 0` | local | 65.82 | 64.37 | 1.82 | 309 / 584 ms | 1023 ms | 0 | free | 10.1 GiB | 20–97 |
| **Claude Haiku 5.5** | cloud | 62.99 | 62.88 | 2.35 | 657 / 966 ms | 808 ms | 0 | $0.072 | — | 49–60 |
| Qwen3.8-27B (Cerebras) | cloud | — | 58.33 | (first 100: 2.08) | 348 / 832 ms | 375 ms | 0 (2 lines failed: HTTP 429) | $1.333 | — | 39–42 |
| Sugoi-14B-Ultra | local | 56.90 | 55.95 | 2.22 | 143 / 386 ms | 657 ms | 2: Chinese "正义" left; "Manager," (the speaker) for a name | free | 10.0 GiB | 6–22 |
| gpt-oss-120b (Groq) | cloud | 56.28 | 54.35 | 2.16 | 261 / 806 ms | 305 ms | 1: its reasoning as the answer ("Wait original: …") | $0.153 | — | 31–60 |
| Hy-MT2-7B | local | 56.11 | 51.59 | 2.08 | **85** / 241 ms | 458 ms | 0 | free | 5.9 GiB | 6–36 |
| Qwen3.5-9B | local | 56.06 | 54.19 | 2.31 | 530 / 1002 ms | 968 ms | 0 | free | 5.7 GiB | 38–90 |
| Shisa v2.1 14B | local | 56.02 | 53.57 | 2.43 | 299 / 746 ms | 1065 ms | 1: "Mom," at the start (the speaker); 19 notes after a line break, cut | free | 10.0 GiB | 72–134 |

"Memory here" is the rise in GPU memory (GTT) when the model loaded with `-c 8192`: weights, KV cache and compute buffers. "Problems left" are what the format check still finds after the strict clean-up; "multi-line" means the raw answer had a second line (Shisa's translator notes), which the app would not show.

![Warm TTFT per candidate, ordered by chrF2](../verification/phase2/translators/translators-ttft-vs-chrf.png)

*`translators-ttft-vs-chrf.png`: one row per candidate, best chrF2 at the top. On each row the warm TTFT on a log scale: the filled marker is the measured p50 (blue local on this iGPU, orange cloud), the whisker reaches p95, and the open circle is the 12 GB NVIDIA card estimate for local models (not measured).* Gemma 4 is drawn from its `--swa-full --ctx-checkpoints 0` run; with the default server its p50 was 1458 ms (load 83–134). Qwen3.8 on Cerebras is left out (100 lines only). Local rows were measured at different loads (last column of the table above), so compare them with care.

### S3 prompt (comparable with S3)

| Candidate | chrF2 | chrF2++ | MetricX-24 ↓ | TTFT p50 / p95 | Total p50 | Speaker name: raw / left after clean-up | Other problems | Load |
|---|---|---|---|---|---|---|---|---|
| Gemini 3.1 Flash-Lite | 66.31 | 65.31 | 2.09 | 543 / 745 ms | 609 ms | 13 / 13 (`Koharu「…」`, s20) | — | 32–60 |
| Claude Haiku 5.5 | 64.38 | 63.01 | 2.57 | 621 / 977 ms | 777 ms | 80 / 10 | 5 self-corrections ("Wait, the output contract says no speaker name…") | 16–17 |
| Gemma 4 12B | 63.99 | 60.25 | 3.76 | 619 / 1305 ms | 1430 ms | 217 / 214 (`Mio「…」`) | — | 14–24 |
| Qwen3.8-27B (Cerebras, 100 lines) | first 100: 57.85 | | (first 100: 2.59) | 339 / 965 ms | 367 ms | 13 / 13 (`Hina "…"`) | — | 32–73 |
| Sugoi-14B-Ultra | 56.69 | 55.45 | 2.43 | 251 / 423 ms | 822 ms | 21 / 15 | — | 27–68 |
| gpt-oss-120b (Groq) | 55.82 | 54.52 | 2.15 | 317 / 823 ms | 366 ms | 3 / 0 | — | 17–60 |
| Hy-MT2-7B | 55.53 | 53.80 | 2.29 | 79 / 212 ms | 413 ms | 36 / 15 | — | 10–23 |
| Qwen3.5-9B | 55.36 | 53.58 | 2.57 | 249 / 521 ms | 710 ms | 38 / 30 | — | 9–17 |
| Shisa v2.1 14B | 43.65 | 40.72 | 8.37 | 162 / 557 ms | 1647 ms | 51 / 31 | **190 lines with translator notes** ("*(Note: …)*"), 54 with kana or kanji left | 19 |

- **Sugoi reproduces S3 exactly:** chrF2 56.69 and MetricX 2.43, the same as S3's warm run ten days earlier (same GGUF, llama.cpp build, prompt and seed).
- **The product prompt and clean-up fix the format problems for every model.** Speaker names left after the clean-up fall from up to 214 per model (Gemma 4) to 0–1 (raw: 0–25), the self-corrections and Shisa's notes are gone from what would be shown, and Gemma 4 rises from 63.99 to 66.20, mostly because its answers no longer carry `Name「…」`.
- **The echo spreads through block D**, as S3 found: once Gemini wrote `Koharu「…」` in s20, it kept doing so for the rest of the scene; Qwen3.8 did the same in s03.
- **Haiku moved by 1.4 chrF2 between the two set-ups.** It samples at the provider's default temperature. agent-notes/pipeline.md ("Translation prompts") records the live 20-line VN check varying by about ±0.8 between identical runs, and once spanning 52.9–59.7 over four runs on one day. Differences of a point or two between cloud runs are not meaningful; the local runs are deterministic.

### chrF and MetricX disagree about Haiku

Both metrics put Gemma 4 12B (MetricX 1.82–1.84, chrF2 65.8–66.2) and Gemini 3.1 Flash-Lite (1.91, 66.9) on top. They disagree about Haiku: chrF2 ranks it third (63.0), clearly ahead of the models at 56, while MetricX ranks it behind Hy-MT2-7B, gpt-oss, Sugoi and Qwen3.5 (2.35 against 2.08–2.31). Per line, Haiku has more lines MetricX scores as bad (40 lines above 5, against 17 for Gemma 4, 23 for Gemini, 28 for Sugoi) but a median like Sugoi's (1.64 against 1.62). Its worst-scored lines are free renderings or dropped clauses:

| Line | Reference | Haiku 5.5 (product prompt) | MetricX |
|---|---|---|---|
| s17-05 | You flatter me. Shall I help you get dressed? | Shall I help you change, Young Master? | 9.6 |
| s20-12 | What are you talking about? I'm the one who should thank you. Having you as president was a real help. | No, I'm the one who owes you. You were a huge help as president, you know. | 10.5 |
| s01-03 | Quit nagging. The school store's yakisoba bread is the best thing ever. | Yakisoba bread is justice, okay? Shut up. | 9.5 |

Both metrics compare against one model-written reference per line, so this needs a fluent reader to settle. It does not change the recommendation: Gemma 4 leads on both.

### Per register (product prompt, chrF2)

| Candidate | casual | polite | keigo | rough | archaic | dialect | narration |
|---|---|---|---|---|---|---|---|
| Gemini 3.1 Flash-Lite | **67.98** | 70.71 | 64.98 | **62.34** | **63.61** | **64.89** | 68.18 |
| Gemma 4 12B | 64.51 | **73.15** | **68.80** | 58.36 | 61.74 | 60.21 | **70.12** |
| Claude Haiku 5.5 | 62.58 | 64.36 | 68.24 | 61.92 | 57.21 | 61.09 | 64.19 |
| Sugoi-14B-Ultra | 56.36 | 61.32 | 57.76 | 51.39 | 55.07 | 53.20 | 58.06 |
| Hy-MT2-7B | 54.63 | 60.14 | 59.87 | 52.24 | 49.94 | 60.50 | 58.21 |
| gpt-oss-120b (Groq) | 53.74 | 63.80 | 60.27 | 49.44 | 54.34 | 47.97 | 56.88 |

(n: casual 103, polite 55, keigo 37, rough 33, archaic 37, dialect 8, narration 27.) Gemma 4 is weakest, relative to the cloud models, on rough speech.

### Reading the outputs

The hard lines S3 named, product prompt:

| Line | Reference | Gemma 4 12B | Gemini 3.1 Flash-Lite | Haiku 5.5 | Hy-MT2-7B | Sugoi |
|---|---|---|---|---|---|---|
| s09-13 勉強していただけると (give us a discount) | …if you could bring the price down a little more. | …if you could do a bit more homework on this. | …if you could sharpen your pencil a bit more. | …if you could sharpen your pencil a little more on the price. | …if you could do a bit more research. | …we could use a bit more polish from you. |
| s13-14 苦しゅうない | Mm, very well. I shall accept. | Hmm, it would not be a problem. | Hmm, I suppose that would be acceptable. | Aye, go on, I'd not object. | Mm, it's not too bitter. | Sure, why not. |
| s08-13 お福殿 | Ofuku-dono, please step back inside. | Ofuku-dono, please step back into the rear. | Ofuku-dono, pray, retreat to the back. | Ofuku-dono, step back into the back, would you. | Ofuku-dono, retreat inside. | Ofuku, go inside. |

The cloud models catch idioms the local ones miss: both read 勉強 as haggling ("sharpen your pencil"), and no local model did; 苦しゅうない came out literally or loosely from every local model. Gemma 4 keeps the honorifics, and its errors are mistranslations rather than format problems.

### On-screen text (the console game's menus)

The eval set is dialogue; the console game is mostly menus and short labels. The 20 OCR'd screen texts of `crates/translate/tests/live_screen_text.rs` (a commercial game's official screenshots) were run once each through the finalists, product prompt and strict clean-up, with a 5-entry scene glossary (`translators-screen-text-{lines,scenes}.jsonl`, `translators-*-screentext.jsonl`). This is an approximation of area mode (no `<screen>` notes), and there are no references, so the answers were read by hand:

| Candidate | Clear errors in 20 | Which |
|---|---|---|
| Gemini 3.1 Flash-Lite | 1 | "Confirm Confirm" in a button bar; the only one to read the voice actor's name right |
| Gemma 4 12B | 1 | the voice actor's name |
| Claude Haiku 5.5 | 2 | dropped the subject from a song title; the voice actor's name |
| Sugoi-14B-Ultra | 2 | a literal reading of an OCR-damaged heading; the voice actor's name |
| gpt-oss-120b (Groq) | 5 | junk after three labels ("Collection......", a game term with "---", "+Option(Note: no further user input)------"); "Raku Challenge" for the misread チャレンジ; the voice actor's name |
| Hy-MT2-7B | 4 | the button bar 選択Rイラスト切替サブメニューボイス再生決定 became just "Confirm"; a game term misspelt despite the glossary; "Easy Challenge" for the misread チャレンジ; the voice actor's name |

Not counted: keeping OCR's stray "—", "-" or "+" before a label, which most models did. Apart from gpt-oss's "(Note: …)", no answer talked about the text instead of translating it. All six runs are side by side in `translators-screen-text-answers.tsv`.

## Local speed

### llama-bench on this iGPU

Flash attention on, `-ngl 999`, 3 repetitions (`translators-llama-bench-*.txt`), and at the warm operating point, 32 new tokens on 1,024 cached ones, 5 repetitions (`translators-llama-bench-depth.txt`). Load 9–42.

| Model | Size | pp512 | pp64 | pp32 | tg32 | pp32 @ d1024 | tg16 @ d1024 |
|---|---|---|---|---|---|---|---|
| Sugoi-14B-Ultra | 8.37 GiB | 678 | 507 | 269 | 23.1 | 125 | 21.2 |
| Hy-MT2-7B | 4.30 GiB | 1199 | 964 | 553 | 43.5 | 474 | 39.2 |
| Qwen3.5-9B | 5.28 GiB | 1131 | 835 | 491 | 36.6 | 422 | 35.3 |
| Gemma 4 12B | 6.62 GiB | 681 | 466 | 264 | 23.0 | 273 (FA off: 245) | 24.4 (FA off: 22.4) |
| Shisa v2.1 14B | 8.28 GiB | 608 | 428 | 245 | 23.4 | 248 | 22.4 |

(tokens per second.) Gemma 4 12B generates no faster than the 14B models, although its file is 1.7 GiB smaller; its 262k-token vocabulary (a large output layer) is the likely reason, not checked.

### Gemma 4 and Qwen3.5 need server settings

In the server, Gemma 4's warm prompt step took 0.5–1.4 s for about 45 new tokens, while llama-bench does that work in about 0.17 s (273 tok/s at depth 1,024). Qwen3.5 showed the same gap (0.23–0.56 s against about 0.1 s). Both models have caches that cannot simply be cut back to a shorter prefix (Gemma 4 has sliding-window attention layers, Qwen3.5 recurrent layers), so llama-server keeps *context checkpoints* of them (`--ctx-checkpoints`, default 32 per slot). Turning checkpoints off removed most of Gemma 4's extra time, so making them is the likely cost. 30 lines each, product prompt (`translators-local-*-tune-*`):

| Model | Server flags | Prompt tokens / time per line (p50) | TTFT p50 / p95 | Memory here |
|---|---|---|---|---|
| Gemma 4 12B | defaults | 47 / 517 ms | 539 / 1002 ms | 7.9 GiB |
| Gemma 4 12B | `--swa-full` | 47 / 306 ms | 352 / 558 ms | 9.9 GiB |
| Gemma 4 12B | `--ctx-checkpoints 0` | 47 / **137 ms** | **160** / 1117 ms | 7.9 GiB |
| Gemma 4 12B | `--swa-full --ctx-checkpoints 0` (300 lines, load 20→97) | 43 / 279 ms | 309 / 584 ms | 10.1 GiB |
| Qwen3.5-9B | defaults | 45 / 559 ms | 581 / 772 ms | 5.7 GiB |
| Qwen3.5-9B | `--ctx-checkpoints 0` | **1,313** / 1276 ms | 1286 / 1658 ms | 5.7 GiB |

- Gemma 4 without checkpoints is fast, but where the prompt changes inside the sliding window it re-reads everything: the first line after a scene's pre-warm and one batch drop took 1.7–1.9 s (1,037 and 1,257 tokens). With `--swa-full` the cache can be cut anywhere, so it never needs a checkpoint; that costs about 2.2 GiB more at 8k context. The product's prompt is about 1.2–1.8k tokens, so `-c 4096` would take most of that back (not measured).
- Qwen3.5 cannot reuse its cache at all without checkpoints, so it stays slow in the server.

### A second pass at lower load

The day's load made local runs hard to compare, so a script waited for the 1-minute load to fall under 15 and then ran the first 100 lines of each local model back to back, product set-up, Gemma 4 with `--swa-full --ctx-checkpoints 0` (`translators-local-*-product-quiet.*`). MetricX, which was running on the CPU, was paused (`SIGSTOP`) 18 s after the pass began and resumed after it. Other users' load came back during the pass:

| Model | Load (1 min) during its run | TTFT p50 / p95 | Total p50 |
|---|---|---|---|
| Hy-MT2-7B | 15–20 | 90 / 215 ms | 453 ms |
| Gemma 4 12B (`--swa-full --ctx-checkpoints 0`) | 19–42 | 291 / 426 ms | 990 ms |
| Sugoi-14B-Ultra | 41 | 254 / 421 ms | 835 ms |
| Qwen3.5-9B | 39–56 | 579 / 888 ms | 1054 ms |
| Shisa v2.1 14B | 55 | 302 / 731 ms | 1032 ms |

Their first-100 chrF2 equals the full product runs' first 100 lines, as deterministic runs should (Gemma 4 here 64.37, the same as its 300-line run with these flags). Sugoi's two product runs show the load effect on this iGPU: 143 ms p50 at load 6–22, 254 ms at 41.

### A 12 GB NVIDIA card: an estimate

**Nothing here was measured on the real-card PC.** The estimate takes llama.cpp's own timings from the runs above (median over steady warm lines: the prompt step for the line's new tokens, the time per generated token, the answer length), keeps the harness overhead (TTFT minus the prompt step: HTTP, sampling, streaming, 10–40 ms) and divides the GPU parts by a speed-up:

- **Generation (R_TG = 2.9):** public llama-bench results for llama 7B Q4_0 give 140 tok/s for the RTX 3080 and 151–178 for the 3090 with CUDA ([llama.cpp discussion 15013](https://github.com/ggml-org/llama.cpp/discussions/15013)), and 51.8–54.4 tok/s for the Ryzen AI Max+ 300 iGPU with Vulkan ([discussion 10879](https://github.com/ggml-org/llama.cpp/discussions/10879)). The 3080 Ti (912 GB/s, 80 SMs) sits between the 3080 (760 GB/s) and the 3090 (936 GB/s). Memory bandwidth agrees: 912 GB/s against 256 GB/s for this machine's LPDDR5X is 3.6× in theory, and generation reaches about 65–80% of it on both.
  - **Cross-check on the user's GPU model:** a third-party site (no backend named, "updated March 2026") reports 69.9 tok/s generation for Qwen3 14B at Q4_K on a 12 GB NVIDIA card at 4k context, and 115 tok/s for Qwen3 8B ([hardware-corner](https://www.hardware-corner.net/gpu-llm-benchmarks/rtx-3080-ti/)). Sugoi is the same size class (Qwen2.5 14B, 8.4 GiB): 23.1 tok/s here × 2.9 = 67 tok/s.
- **Prompt (R_PP = 3.3):** the same discussions give pp512 of about 5,000–5,900 tok/s (3080/3090, CUDA) against 1,487–1,704 (the iGPU, Vulkan). The third-party site gives 2,600 tok/s for Qwen3 14B on a 4k prompt on the 3080 Ti, 3.8× Sugoi's pp512 here.
- **Pessimistic:** R = 2.5 for both, for a 3080 Ti that does worse than its neighbours on these models, or a Vulkan build instead of CUDA.

`spikes/ttft/scripts/compare-estimate.sh`, output in `translators-estimate-3080ti.csv`:

| Model | Run the timings come from (load) | Here: new prompt tokens / prompt step / per token | Here: TTFT p50 | **Estimate: TTFT** | **Estimate: whole line** | Pessimistic: TTFT / line |
|---|---|---|---|---|---|---|
| Hy-MT2-7B | product, 300 lines (6–36) | 25 / 75 ms / 23.5 ms | 84 ms | **33 ms** | **131 ms** | 41 / 154 ms |
| Hy-MT2-7B | product, 100 lines (15–20) | 25 / 78 ms / 24.5 ms | 89 ms | 34 ms | 144 ms | 42 / 169 ms |
| Sugoi-14B-Ultra | product, 300 lines (6–22) | 28 / 130 ms / 41.2 ms | 143 ms | **52 ms** | **208 ms** | 65 / 246 ms |
| Sugoi-14B-Ultra | product, 100 lines (41) | 28 / 235 ms / 45.5 ms | 254 ms | 87 ms | 275 ms | 110 / 328 ms |
| Gemma 4 12B, `--swa-full --ctx-checkpoints 0` | product, 100 lines (19–42) | 44 / 260 ms / 47.1 ms | 290 ms | **105 ms** | **333 ms** | 130 / 394 ms |
| Gemma 4 12B, `--swa-full --ctx-checkpoints 0` | product, 300 lines (20–97) | 43 / 279 ms / 49.6 ms | 309 ms | 115 ms | 337 ms | 142 / 400 ms |
| Gemma 4 12B, `--ctx-checkpoints 0` | 30 lines (22–33) | 47 / 137 ms / 42.2 ms | 160 ms | 62 ms | 287 ms | 75 / 337 ms |
| Qwen3.5-9B | S3 set-up, 300 lines (9–17) | 42 / 234 ms / 28.2 ms | 246 ms | 82 ms | 209 ms | 105 / 252 ms |
| Qwen3.5-9B | product, 100 lines (39–56) | 42 / 563 ms / 35.3 ms | 581 ms | 190 ms | 349 ms | 245 / 428 ms |
| Shisa v2.1 14B | product, 100 lines (55) | 36 / 283 ms / 47.7 ms | 303 ms | 102 ms | 333 ms | 130 / 397 ms |

Answers average 12–15 tokens. So with a warm cache on a 3080 Ti, Gemma 4 12B should show its first words about 0.06–0.14 s after a line is sent and finish the line in about 0.3–0.4 s, and Hy-MT2-7B in about 0.03–0.04 s and 0.13–0.17 s. Haiku 5.5 took 0.66 s to the first word and 0.81 s for the line (p50, measured). The estimate scales numbers taken under other users' load, so a quiet run here, and an idle GPU, would likely come out faster; the checkpoint copy (Qwen3.5, Gemma 4 with defaults) may not scale with the GPU at all.

The estimate does not cover: CUDA versus Vulkan on NVIDIA (public numbers for llama 7B on a 3090 put them within about 15%), how CUDA handles Gemma 4's checkpoints, and the OCR model that now also runs on the user's GPU (`docs/phase2/ocr-gpu.md`), which shares its memory and time.

**Memory on the user's card.** Measured here as the GTT rise at load with `-c 8192`; CUDA's buffers differ somewhat. Gemma 4 12B: 7.9 GiB with the default cache, 10.1 GiB with `--swa-full`. Against about 11.5 GiB free, and with OCR on the same GPU, the default cache (or `--swa-full` with `-c 4096`, not measured) leaves room; Sugoi and Shisa at 10.0 GiB would be tight.

## Cost of this comparison

OpenRouter spend recorded from the responses' `usage.cost`: **$0.60** over 27 runs (screens, full runs with both set-ups, screen text); `translators-openrouter-spend.tsv` has every run with the key's usage counter before and after. The key is shared by the household, so its counter rose by $0.61 over the session, some of it others' use. The budget was $1.00.

| Model (product prompt) | Recorded cost | Per 1,000 lines | Cached share of prompt tokens |
|---|---|---|---|
| Claude Haiku 5.5 (300) | $0.0216 | $0.072 | 85% |
| gpt-oss-120b, Groq (300) | $0.0460 | $0.153 | 76% |
| Gemini 3.1 Flash-Lite (300) | $0.0953 | $0.318 | 0% |
| Qwen3.8-27B, Cerebras (100) | $0.1333 | $1.333 | 74% (no discount) |

Gemini got no cache hits through OpenRouter (prompts of 974–1,386 tokens, no `cache_control`); explicit caching might cut its price, not tested.

## Failures and caveats

- **Gemma 4 thinks by default** under llama.cpp's `--jinja`: in the first run, 24 of 25 lines spent all 256 tokens on reasoning and gave no answer (`translators-local-gemma4-12b-thinking-default.*`, stopped after 25 lines). `enable_thinking: false` fixed it.
- **Mercury 2.5 at reasoning effort low** answered 2 of 10 lines; it reasoned to the 256-token limit. At effort none it answered all but scored chrF2 38 on the 10 lines.
- **Mistral Small 2603** was rate-limited upstream (HTTP 429 on 10 of 10, then 1 of 10); **Qwen3.8 on Cerebras** returned 429 on 2 of 100 lines. Both are shared-pool limits on OpenRouter's key, which a product key would also hit.
- **One gpt-oss request took 17.7 s** (Groq, product run, max); its p95 stays at 806 ms.
- **The machine was busy.** The 1-minute load went up to 148 during the local runs (other users' jobs). Local TTFT doubled between runs of the same model at different loads (Qwen3.5: 249 ms at load 9–17, 530 ms at 38–90; Gemma 4 with the default server: 619 ms at 14–24, 1458 ms at 83–134). The quality numbers do not depend on it: local runs are deterministic (Sugoi matched S3 to the digit).
- **The first MetricX attempt** with 16 threads under load 66–80 ran 10 minutes on one file and was stopped; all scores come from the re-run with 4 threads.
- **Not covered:** cold TTFT (first line after start), the app's own pipeline (glossary injection, summary refresh, area mode's `<screen>` notes), long sessions, and a human judgement of the translations.

## Commands

Everything from the repo root. The OpenRouter key comes from the gitignored `.env` and is never printed or written; `or-usage.sh` passes it to curl on stdin.

```sh
nix develop -c cargo build --release --manifest-path spikes/ttft/Cargo.toml
nix develop -c cargo build --release --manifest-path tools/mt-eval/Cargo.toml
nix develop -c bash -c 'cd spikes/ttft && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test'

# Models (pinned; sizes and SHA-256 in .cache/models/MANIFEST.tsv), e.g.
curl -L -C - --retry 5 -o .cache/models/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf \
  https://huggingface.co/unsloth/gemma-4-12b-it-GGUF/resolve/fc034cfff751157913579611efad8462ac1be606/gemma-4-12b-it-Q4_K_M.gguf

export OUT=docs/verification/phase2/translators
P=$OUT/translators-product-system-prompt.txt
NT='{"chat_template_kwargs":{"enable_thinking":false}}'
m=.cache/models

# Local, S3 set-up (also runs llama-bench), then the product set-up
nix develop -c spikes/ttft/scripts/compare-local.sh sugoi-14b-ultra $m/sugoitoolkit__Sugoi-14B-Ultra-GGUF/Sugoi-14B-Ultra-Q4_K_M.gguf
nix develop -c spikes/ttft/scripts/compare-local.sh hy-mt2-7b $m/tencent__Hy-MT2-7B-GGUF/Hy-MT2-7B-Q4_K_M.gguf
nix develop -c spikes/ttft/scripts/compare-local.sh qwen35-9b $m/unsloth__Qwen3.5-9B-GGUF/Qwen3.5-9B-Q4_K_M.gguf "$NT"
nix develop -c spikes/ttft/scripts/compare-local.sh gemma4-12b $m/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf "$NT"
nix develop -c spikes/ttft/scripts/compare-local.sh shisa21-14b $m/mradermacher__shisa-v2.1-unphi4-14b-GGUF/shisa-v2.1-unphi4-14b.Q4_K_M.gguf
PROMPT_FILE=$P STRICT=1 SUFFIX=-product NO_BENCH=1 nix develop -c spikes/ttft/scripts/compare-local.sh gemma4-12b \
  $m/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf "$NT"          # and the other four the same way
PROMPT_FILE=$P STRICT=1 SUFFIX=-product-tuned NO_BENCH=1 SERVER_ARGS="--swa-full --ctx-checkpoints 0" \
  nix develop -c spikes/ttft/scripts/compare-local.sh gemma4-12b $m/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf "$NT"
# Server-flag trials: LIMIT=30 SUFFIX=-tune-{default,swafull,nocheckpoints} SERVER_ARGS=... (same command)
# Lower-load pass: LIMIT=100 SUFFIX=-product-quiet, Gemma 4 with SERVER_ARGS="--swa-full --ctx-checkpoints 0"

# Cloud: screen (10 lines), then full runs in both set-ups
p() { printf '{"provider":{"order":["%s"],"allow_fallbacks":false}%s}' "$1" "$2"; }
SCENES=s01 LIMIT=10 nix develop -c spikes/ttft/scripts/compare-openrouter.sh screen-gptoss120b-cerebras openai/gpt-oss-120b "$(p Cerebras ',"reasoning":{"effort":"low"}')"
HAIKU='{"cache_control":{"type":"ephemeral"},"provider":{"order":["Anthropic"],"allow_fallbacks":false},"reasoning":{"effort":"low"}}'
for v in "" "-product"; do
  [ -n "$v" ] && export PROMPT_FILE=$P STRICT=1
  nix develop -c spikes/ttft/scripts/compare-openrouter.sh or-haiku55$v anthropic/claude-haiku-5.5 "$HAIKU"
  nix develop -c spikes/ttft/scripts/compare-openrouter.sh or-gptoss120b-groq$v openai/gpt-oss-120b "$(p Groq ',"reasoning":{"effort":"low"}')"
  nix develop -c spikes/ttft/scripts/compare-openrouter.sh or-gemini31-flash-lite$v google/gemini-3.1-flash-lite "$(p 'Google AI Studio' ',"reasoning":{"effort":"minimal"}')"
  LIMIT=100 nix develop -c spikes/ttft/scripts/compare-openrouter.sh or-qwen38-27b-cerebras$v qwen/qwen3.8-27b "$(p Cerebras ',"reasoning":{"enabled":false}')"
done

# Screen text (20 blocks): LINES/SCENES_FILE with either script, e.g.
LIMIT=20 LINES=$OUT/translators-screen-text-lines.jsonl SCENES_FILE=$OUT/translators-screen-text-scenes.jsonl \
  PROMPT_FILE=$P STRICT=1 nix develop -c spikes/ttft/scripts/compare-openrouter.sh or-haiku55-screentext anthropic/claude-haiku-5.5 "$HAIKU"

# llama-bench at the warm operating point
nix shell github:NixOS/nixpkgs/e7439b6b14ad3cc35d05608ebca9bce01a25f5f8#llama-cpp-vulkan -c llama-bench \
  -m $m/unsloth__gemma-4-12b-it-GGUF/gemma-4-12b-it-Q4_K_M.gguf -ngl 999 -fa 1 -p 32 -n 16 -d 1024 -r 5

# MetricX-24 (CPU), summary, estimate, chart
tools/mt-eval/metricx/run-metricx.sh $OUT/translators-local-gemma4-12b-product.jsonl $OUT/translators-metricx-local-gemma4-12b-product.json --threads 4
nix develop -c spikes/ttft/scripts/compare-summary.sh --json $OUT/translators-summary.json RUN... > $OUT/translators-summary.csv
nix develop -c spikes/ttft/scripts/compare-estimate.sh RUN... > $OUT/translators-estimate-3080ti.csv
nix develop -c spikes/ttft/scripts/compare-plot.sh $OUT/translators-summary.json $OUT/translators-estimate-3080ti.csv $OUT/translators-ttft-vs-chrf.png \
  local-{sugoi-14b-ultra,hy-mt2-7b,qwen35-9b,shisa21-14b}-product local-gemma4-12b-product-tuned or-{haiku55,gptoss120b-groq,gemini31-flash-lite}-product
```

## Evidence (`docs/verification/phase2/translators/`)

| Files | What they hold |
|---|---|
| `translators-summary.{csv,json}` | One row per run: timings, chrF2 (300 and first 100), MetricX, format counts, cost, load |
| `translators-<run>.jsonl` | One record per request: timings, raw and cleaned answer, reference, usage (tokens, cached tokens, cost), llama.cpp timings |
| `translators-run-<run>.log` | The harness's output with the load at start and end, and for local runs the GPU memory before and after loading |
| `translators-chrf-<run>.{json,txt}`, `-lines.csv` | chrF2/chrF2++ overall, per register, per scene, per line |
| `translators-metricx-<run>.json`, `translators-metricx.log` | MetricX-24 per line and per register, with its self-check; the scoring log with loads |
| `translators-format-<run>.json` | The format check's counts and example line ids |
| `translators-local-<run>-{props.json,sampling.csv}` | llama-server's effective settings; 1 Hz GPU busy, GTT and load |
| `translators-llama-bench-<model>.txt`, `translators-llama-bench-depth.txt` | llama-bench throughput |
| `translators-estimate-3080ti.csv` | The 12 GB NVIDIA card estimate and its inputs |
| `translators-ttft-vs-chrf.png` | The chart |
| `translators-screen-*` | The 10-line cloud screen |
| `translators-*-screentext.jsonl`, `translators-screen-text-{lines,scenes}.jsonl`, `translators-screen-text-answers.tsv` | The on-screen text check |
| `translators-local-*-tune-*` | The llama-server flag trials |
| `translators-local-*-product-quiet.*` | The 100-line lower-load pass |
| `translators-local-gemma4-12b-thinking-default.*` | The failed first Gemma 4 run (thinking on) |
| `translators-openrouter-spend.tsv` | Recorded cost per cloud run and the key's counter |
| `translators-product-system-prompt.txt` | Block A of the product set-up, verbatim from `context.rs` at `89e7f7c` |
| `translators-hardware.txt` | CPU, GPU, driver, llama.cpp version, network timings |
| `translators-openrouter-models.tsv`, `translators-hf-candidates.tsv` | OpenRouter's model list and prices on 2026-10-18; the Hugging Face repositories considered, with revision, date and licence |
