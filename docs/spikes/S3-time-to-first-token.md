# Spike S3: time to first token

**Question.** How long after a line settles do the first translated words arrive?

**Pass criteria** (from `ROADMAP.md`, Phase 0):
- Cloud: p95 ≤ 400 ms with Claude Haiku 5.5 at `effort: low`, and with DeepL.
- Local: ≤ 1 s with a warm cache on a desktop GPU.

Run on 2026-10-08 on the workstation, headless: llama-server bound to 127.0.0.1 only, and no windows or overlays opened.

## Verdicts

| Backend | Verdict | Key numbers (TTFT) | Notes |
|---|---|---|---|
| **Local**: llama.cpp Vulkan, Sugoi-14B-Ultra Q4_K_M on the Radeon 8060S, through the OpenAI-compatible backend | **PASS** (warm) | warm, 300 lines: **p50 235 ms, p95 407 ms, max 774 ms**; all 300 under 1 s. Cold, 300 lines: p50 1904 ms, p95 2994 ms | Warm passes with a wide margin, even under heavy load from other sessions (1-minute load average 9.9–59.8, mean 35.7, on 32 threads). Cold fails the 1 s budget, as expected: it reprocesses a prompt of about 800–1,300 tokens. The context engine's pre-warm exists so that cold TTFT only happens at app start or after the cache is evicted. |
| **Claude Haiku 5.5 via OpenRouter** (`anthropic/claude-haiku-5.5`, provider pinned to Anthropic, reasoning effort low, automatic prompt caching) | **FAIL** (p95 > 400 ms) → fallback chosen | warm, 300 lines: **p50 642 ms, p95 812 ms**; cold: p50 633 ms, p95 870 ms; 0 errors | See [Cloud via OpenRouter](#cloud-via-openrouter-2026-10-08). The prompt cache hits on 261 of 300 warm lines, yet warm ≈ cold, so prompt processing is not the bottleneck. chrF2 63.28 warm / 61.98 cold, above the local model's 56.7. Cost for both runs: $0.078. |
| **Anthropic** Messages API direct, `claude-haiku-5-5`, `effort: low`, prompt caching | **BLOCKED** | none | `ANTHROPIC_API_KEY` is not set on this machine. The backend is implemented. Request building, SSE parsing and the full measurement loop are tested against fixtures transcribed from Anthropic's docs and against a local mock server, but have never talked to the real API. |
| **DeepL** `/v2/translate`, `model_type: latency_optimized`, with `context` | **BLOCKED** | none | `DEEPL_API_KEY` is not set. Implemented and tested in the same way. |
| **Any OpenAI-compatible** chat endpoint | works | see Local | This is the code path the local measurement used. |

The blocked attempts are recorded, not faked: `docs/verification/phase0/ttft/cloud-*.jsonl` each hold one `"kind":"blocked"` record with the reason. [Running the cloud part](#running-the-cloud-part) says what you need to do.

Translation quality of the local run (chrF against the model-authored references, which are pending human review): **chrF2 56.69, chrF2++ 55.45** (warm run); cold run **chrF2 56.94, chrF2++ 55.51**. MetricX-24 (lower is better): **2.43** warm, **2.58** cold.

## Cloud via OpenRouter (2026-10-08)

The user supplied an `OPENROUTER_API_KEY` in the gitignored `.env`. `spikes/ttft/scripts/run-openrouter.sh` runs the harness's OpenAI-compatible backend against `https://openrouter.ai/api/v1` with:
- `model: anthropic/claude-haiku-5.5`;
- `provider: {order: ["Anthropic"], allow_fallbacks: false}`, so no Bedrock or Vertex routing;
- `reasoning: {effort: "low"}`, which produced 0 reasoning tokens warm and 47 in total cold;
- top-level `cache_control: {type: "ephemeral"}`.

Run from Ocala, Florida, US, over a link with 23 ms TCP connect to both openrouter.ai and api.anthropic.com.

| Run | Lines | Errors | TTFT p50 | TTFT p95 | max | Cache-hit lines | chrF2 / chrF2++ |
|---|---|---|---|---|---|---|---|
| warm | 300 | 0 | 642 ms | 812 ms | 1345 ms | 261 | 63.28 / 62.01 |
| cold | 300 | 0 | 633 ms | 870 ms | 3520 ms | 0 | 61.98 / 60.76 |

Findings:
- **The response headers arrive with the first token** (TTFB ≈ TTFT to within 1 ms), so the client cannot separate OpenRouter's gateway time from the model's first-token time. About 600 ms of each request is server-side; the network round trip is only about 23 ms.
- **Caching works but doesn't help TTFT** here: warm ≈ cold. For prompts of about 1,300 tokens, first-token latency is dominated by fixed per-request cost, not prompt processing.
- **Quality is better than the local model** (chrF2 63.3 vs 56.7 against the same references).

**Verdict: the cloud criterion (p95 ≤ 400 ms) fails for Haiku 5.5 via OpenRouter. Fallback chosen** (the design report's S3 fallback):
1. The low-latency default is the **local LLM** when the GPU allows it. It passes: warm p95 407 ms, under the 1 s local budget.
2. **Cloud LLMs hide their latency.** Start the request speculatively during the 150–300 ms settle window; show translation-memory hits instantly; keep "first words within about 500 ms of settling" as a UX target, not a guarantee. Cloud's advantage is quality.
3. Measure **direct Anthropic** (no gateway) and **DeepL** as soon as keys exist: `spikes/ttft/scripts/run-cloud.sh`. If direct Anthropic comes in under 400 ms p95, it becomes the cloud default.

Evidence:
- `docs/verification/phase0/ttft/cloud-openrouter-haiku55-{warm,cold}.jsonl`, with per-request timings and full usage including `cached_tokens` and cost;
- `summary-cloud-openrouter.json`;
- `chrf-cloud-openrouter-*`;
- `run-cloud-openrouter-*.log`, with load averages.

## What was measured

**TTFT** is the time from sending the HTTP request, with the body already serialised, to the first SSE event carrying non-empty answer text. Thinking or reasoning deltas and empty role chunks do not count. Every record also stores `ttfb_ms` (headers received), `first_event_ms`, `first_thinking_ms` and `total_ms`. For DeepL, which does not stream, TTFT equals the full response time.

**Prompt shape.** This is the report's context engine. The order is cache-friendly: the stable parts come first and the newest line comes last.

| Block | Contents | Here |
|---|---|---|
| A | Static system prompt: localiser role, output contract, input format, OCR caveat, register rules, honorific policy (keep), context rules | `spikes/ttft/src/prompt.rs` `SYSTEM_PROMPT`. It has no eval-set names, so it doesn't leak references. |
| B | Glossary, `JP \| EN \| notes` | the scene's glossary from `eval/mt/vn-scenes-v1.jsonl` |
| C | Scene summary | the scene's `summary` |
| D | Recent turns as user/assistant pairs, with the speaker in the source line (`美緒「…」`) | the model's **own** previous answers, append-only, at most 10 turns; on overflow it drops to the last 5 in one batch |

On Anthropic, A and B+C are system blocks with explicit `cache_control` breakpoints, and the top-level `cache_control` (automatic caching) puts the third breakpoint on the newest line. On OpenAI-compatible endpoints, A+B+C form the system message. Exact requests, with secrets redacted, are in `request-{anthropic,openai,deepl}-s01-04.json`.

**Warm versus cold.**
- *Warm* is steady state: a cache pre-warm (A+B+C) at the start of each scene, then lines in order, so every request is the previous request plus its answer plus one new line.
- *Cold* puts a unique `[request <id>]` line at the very start of every prompt, so no prefix cache can hit. It stands for the first line after app start, or after the cache expired.
- Each mode translated all 300 lines, in scene order, with its own outputs as block D.

**Percentiles** use linear interpolation (numpy's default). "Steady" means warm lines that are neither a scene's first line nor right after a batch drop.

## Hardware and driver

From `docs/verification/phase0/ttft/hardware.txt`, captured at run time:

- AMD Ryzen AI MAX+ 395 (16 cores, 32 threads) with a Radeon 8060S (Strix Halo, RDNA 3.5 iGPU) and 125 GiB of RAM. The GPU has a 512 MiB VRAM carve-out; everything else lives in GTT (64 GiB).
- Linux 7.2.9 (NixOS). Vulkan 1.4.354, driver **RADV, Mesa 26.2.4** (`AMD Radeon 8060S Graphics (RADV STRIX_HALO)`, conformance 1.4.5.3).
- llama.cpp **0.6.0, build 11429 (d812350)**, from nixpkgs `llama-cpp-vulkan` at the `flake.lock` revision `e7439b6b`. llama.cpp saw `Vulkan0: AMD Radeon 8060S Graphics (RADV STRIX_HALO) (64556 MiB, 17311 MiB free)`.
- The model is on the GPU: GTT use rose from 49.04 GB to 59.81 GB when the model loaded (+10.8 GB, equal to the 9.0 GB of weights plus the KV cache and compute buffers). `llama-bench` (`llama-bench.txt`) reports backend `Vulkan` with `ngl 999` and measures pp512 677 tok/s, pp64 472 tok/s, pp32 256 tok/s and tg32 23.7 tok/s.
- **The machine is shared.** Other sessions already held 49 GB of GTT, and the 1-minute load average ran from 9.9 to 59.8 (mean 35.7) during the runs. See [Load](#load-from-other-sessions-shifts-local-ttft).

## Model and licence

| | |
|---|---|
| Model | **Sugoi-14B-Ultra**, GGUF `Sugoi-14B-Ultra-Q4_K_M.gguf` (Q4_K_M, 14.8 B parameters, Qwen2 architecture) |
| Source | `sugoitoolkit/Sugoi-14B-Ultra-GGUF` @ `d8dd836bf519a604530779cbf5ce13ffb35c3eeb` |
| Size | 8,988,110,080 bytes (8.37 GiB) |
| SHA-256 | `d34cdc5f1be98091fdef6cedaf0a84978ca17c785a7b99c57ca22e44d4687b77`, recomputed locally and equal to the Hugging Face LFS oid |
| Licence | **Apache-2.0** (model card front matter and HF metadata). Base model `sugoitoolkit/Sugoi-14B-Ultra-HF`, fine-tuned from `Qwen/Qwen2.5-14B-Instruct`, also Apache-2.0. Redistribution is allowed and there is no NC term. |
| Stored at | `.cache/models/sugoitoolkit__Sugoi-14B-Ultra-GGUF/`, recorded in `.cache/models/MANIFEST.tsv` |
| Server | `llama-server -ngl 999 -c 8192 -np 1 -fa auto --jinja` (one slot, so the prefix cache is deterministic) |
| Sampling | as the model card recommends: temperature 0.1, top-k 40, top-p 0.95, min-p 0.05, repeat penalty 1.1, seed 42; `max_tokens` 256 |

## Results

### TTFT, local (`docs/verification/phase0/ttft/summary-local.json`, `ttft-local.csv`)

| Mode | Lines | Errors | TTFT p50 | TTFT p95 | mean | min | max | total p50 | total p95 |
|---|---|---|---|---|---|---|---|---|---|
| **warm** | 300 | 0 | **235 ms** | **407 ms** | 232 | 135 | 774 | 784 | 1243 |
| warm, steady subset | 260 | 0 | 234 ms | 276 ms | | | | | |
| **cold** | 300 | 0 | **1904 ms** | **2994 ms** | 2067 | 1324 | 3194 | 2518 | 3634 |

Prompt tokens evaluated per request (llama.cpp `timings.prompt_n`) versus reused from the KV cache (`cache_n`):

| Mode | evaluated p50 / p95 | cached p50 / p95 |
|---|---|---|
| warm | 28 / 215 | 1,037 / 1,210 |
| cold | 1,066 / 1,238 | 11 / 11 (only the chat-template prefix before the nonce) |

![TTFT distribution, local warm vs cold](../verification/phase0/ttft/ttft-local-ecdf.png)

*`ttft-local-ecdf.png`: the empirical CDF of TTFT per line on a log x axis. Blue is warm and orange is cold, with each run's p50 and p95 in the legend; the dashed line is the 1 s pass threshold.* Every warm line sits left of the line (max 774 ms) and every cold line right of it (min 1,324 ms). The two steps in the warm curve are the load effect described below.

How warm TTFT is made up (evidence in the records' `server_timings`):
- **Steady lines** (260 of 300) evaluate only 17–47 new tokens (the previous answer plus the new line) on top of 797–1,300 cached ones.
- Server-side prompt time fits **≈ 148 ms + 1.75 ms per evaluated token** (least squares over the 300 warm lines). The harness adds 6–26 ms (median 12 ms) on top: HTTP, tokenising and the first sampled token.
- **Scene-first lines** follow the scene pre-warm and evaluate 17–31 tokens (TTFT 135–243 ms).
  - The first pre-warm of the run evaluated all of A+B+C (826 tokens).
  - The other 19 evaluated only 76–150 tokens: blocks B+C plus the placeholder, because block A stayed cached across scenes. The cache-friendly order works.
- **Batch drops** happen on the 12th line of each scene, where block D shrinks from 10 turns to 5. They evaluate 176–265 tokens, with TTFT from 387 to 774 ms. They are **all 11 of the warm lines above 500 ms**, and still under 1 s.
- Generation runs at about 21 tokens/s and answers average 13 tokens, so a whole line takes about 784 ms (p50).

### Load from other sessions shifts local TTFT

The warm distribution is bimodal: about 160 ms or about 250 ms for the same prompt size. A 1 Hz sampler (`gpu-sampling.csv`: GPU busy %, GTT, 1-minute load) shows that the slow mode tracks the machine's load average, which comes from other sessions on this shared workstation (CPU work, and possibly GPU work: the busy % includes everyone). While the model was loaded, GTT use moved only within 58.0–60.3 GB. From `ttft-vs-load.txt`:

| Run | Lines | 1-min load < 24 | 24–32 | 32–40 | ≥ 40 |
|---|---|---|---|---|---|
| warm, all lines: p50 / p95 | 294 | 160 / 372 ms (n 44) | 170 / 388 (n 63) | 173 / 361 (n 52) | **250 / 605** (n 135) |
| warm, steady lines: p50 / p95 | 254 | 160 / 263 ms (n 38) | 167 / 269 (n 55) | 173 / 268 (n 45) | **250 / 277** (n 116) |
| cold: p50 / p95 | 291 | 1,838 / 2,229 ms (n 112) | 1,783 / 2,852 (n 16) | 1,882 / 2,929 (n 46) | **2,452 / 3,087** (n 117) |

(Lines whose start second had a sampler reading. Over the two runs the 1-minute load ranged from 9.9 to 59.8, mean 35.7, on 32 hardware threads.)

**Quiet confirmation run.** The load later fell to about 9, so a 60-line warm run of s01–s04 was made under the same settings (`local-warm-quiet.jsonl`, `gpu-sampling-quiet.csv`, load 8.4–14.2): **TTFT p50 157 ms, p95 397 ms, max 445 ms**. Its 52 steady lines took 138–202 ms (median 157), and its p95 is set by the 4 batch-drop lines (396–445 ms).

So the PASS was measured under adverse conditions. An idle desktop should sit at the fast mode, and the p95 of steady warm lines stays under 280 ms in every load bucket.

### Translation quality (chrF, `chrf-local-*.json`, per-line `chrf-local-*-lines.csv`)

Signature: `nrefs:1|case:mixed|eff:yes|nc:6|nw:{0,2}|space:no|impl:mt-eval-0.1.0 (sacreBLEU-2.6.0-compatible)`. The references are model-authored and pending review (`eval/mt/README.md`), so read these as relative numbers.

| Run | chrF2 | chrF2++ | casual | polite | keigo | rough | archaic | dialect | narration | honorific lines |
|---|---|---|---|---|---|---|---|---|---|---|
| warm | **56.69** | **55.45** | 57.36 | 62.16 | 56.77 | 49.41 | 53.67 | 53.81 | 56.44 | 57.54 |
| cold | 56.94 | 55.51 | 57.02 | 61.94 | 57.21 | 49.60 | 53.44 | 56.50 | 58.70 | 57.88 |

(The per-register columns are chrF2; n per bucket: casual 103, polite 55, keigo 37, rough 33, archaic 37, dialect 8, narration 27, honorific 49.)

What the scores hide, from reading the outputs:
- **The speaker-echo failure propagates through block D.** In 14 warm lines the model wrote the speaker into its answer as `Kaede, "…"`: s03-02, then 12 of the 15 lines of s20. Once it happened in s20-02, the model's own earlier answers in block D taught it to keep doing it. The harness's output clean-up strips `Name:` and wrapping quotes, but not this form. **The product's sanitiser must be strict, and block D must hold sanitised text,** or one formatting slip becomes a scene-long habit. As a post-hoc what-if, not the official score: stripping `^Name, "(.*)"$` from those 14 lines only moves warm chrF2 from 56.69 to 56.79 (chrF2++ from 55.45 to 55.67). Character-level chrF barely notices a defect that a player would see on 12 of 15 lines, so the eval also needs a format check: no speaker prefix and no wrapping quotes.
- Idioms are where the eval earns its keep. 勉強していただけると (business slang for "give us a discount", s09-13) came out as "we could use someone a bit more knowledgeable", and 苦しゅうない (s13-14) as "Sure, why not." Rough speech is the weakest bucket (49.4).
- The honorific policy was mostly followed. Haruto-kun, Koharu-chan, Kaede-senpai, Onii-chan, Leon-sama and Mori-sensei appear as the references have them. -dono was dropped once: s08-13 came out as "Ofuku, go inside."

### MetricX-24 (stretch)

**Run, CPU only, in reasonable time.** `google/metricx-24-hybrid-large-v2p6` (Apache-2.0, fp32 checkpoint, SHA-256 `f584e231…2878` equal to the HF LFS oid) and the `google/mt5-large` SentencePiece model, via nixpkgs torch 2.13.0 and transformers 5.17.0 (`tools/mt-eval/metricx/`). Loading takes about 1 s; scoring 300 lines takes 20–24 s on 16 threads (0.07–0.08 s per line).

| Run | MetricX-24 mean (0 best, 25 worst) | casual | polite | keigo | rough | archaic | dialect | narration |
|---|---|---|---|---|---|---|---|---|
| warm | **2.43** | 2.00 | 2.35 | 2.27 | 3.98 | 2.54 | 2.96 | 2.28 |
| cold | **2.58** | 2.62 | 2.19 | 2.33 | 3.87 | 2.33 | 2.93 | 2.22 |

Checks behind these numbers:
- A built-in self-check scores a reference against itself at 0.93, an empty candidate at 10.28, and an unrelated sentence at 12.05.
- Sentence-level MetricX and chrF correlate at Pearson r = −0.48 on the warm run, the expected sign.
- The worst-scored lines are real errors. s08-14 (しゃしゃり出る) became "You're not gonna run like a scared dog?", and in s05-07 the irony of 世話になった was lost.
- Two transformers 5 warnings were checked rather than ignored:
  - "incorrect regex pattern" comes from a Mistral-specific heuristic. The HF fast tokenizer agrees with SentencePiece on 300 of 300 inputs, and the script tokenises with SentencePiece anyway.
  - "will NOT tie" `shared`/`lm_head` is correct: the checkpoint config has `tie_word_embeddings: false`. Under that setting MetricX's `MT5ForRegression` applies no `d_model**-0.5` scaling, and neither does transformers 5's MT5.
- **Not verified:** a numeric comparison against Google's reference code (transformers 4.x). The scores rest on the port described in `metricx24.py` and on the checks above.

## Running the cloud part

You need one or both keys **in the environment**. The harness never writes them anywhere, and dumps redact them.

```sh
cd ~/dev/iwannaread
export ANTHROPIC_API_KEY=...        # Anthropic Console key
export DEEPL_API_KEY=...           # DeepL key; keys ending ":fx" go to api-free.deepl.com automatically
spikes/ttft/scripts/run-cloud.sh   # Haiku 5.5 warm + cold (300 lines each), DeepL (300 lines)
```

This builds both tools, runs the three passes, and writes the following to `docs/verification/phase0/ttft/`:
- `cloud-anthropic-warm.jsonl`, `cloud-anthropic-cold.jsonl` and `cloud-deepl.jsonl`;
- `summary-cloud.json`, with p50/p95 per backend and mode;
- `chrf-cloud-*.json`.

A backend without a key is recorded as blocked and skipped. Expected cost at 2026-10 prices is well under $0.20 for Haiku (about 1.5k prompt tokens × 600 requests, mostly cache reads at $0.01/MTok) and about 8k billed source characters for DeepL (`context` is free).

To run just one backend:

```sh
spikes/ttft/target/release/ttft run --backend anthropic --mode warm --out a.jsonl -v
spikes/ttft/target/release/ttft run --backend deepl --out d.jsonl -v
spikes/ttft/target/release/ttft summarize --input a.jsonl --input d.jsonl
```

**Cloud pass check:** in `summary-cloud.json`, `ttft_ms.p95 ≤ 400` for anthropic/warm and for deepl. For Anthropic, also check:
- `usage.cache_read_input_tokens > 0` on warm lines. If it stays at 0, block A + B is under the 512-token cache minimum or something invalidates the prefix.
- `first_thinking_ms`. Adaptive thinking is on by default at `effort: low` and counts against TTFT. If it fires often, re-run with `--thinking disabled`, which Haiku 5.5 accepts at `low`.

The cache pre-warm sends `max_tokens: 0` without streaming. The docs say this is rejected when "extended thinking is enabled"; whether the default adaptive thinking counts is untested. A failed pre-warm is logged as a `prewarm` record with the error and does not stop the run. Re-run with `--prewarm-max-tokens 1` if that happens.

## Implementation notes and verification of the harness

- **Anthropic wire format**, checked against the current docs fetched on 2026-10-08:
  - [effort](https://platform.claude.com/docs/en/build-with-claude/effort) is `output_config.effort`, GA, with no beta header; Haiku 5.5 defaults to `medium`;
  - [streaming](https://platform.claude.com/docs/en/build-with-claude/streaming) events are `message_start`, `content_block_start/delta/stop`, `message_delta` (with cumulative usage), `message_stop`, `ping` and `error`, plus `thinking_delta` and `signature_delta`, and empty thinking text under `display: "omitted"`;
  - [prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching): `cache_control: {"type":"ephemeral"}` on system blocks, top-level automatic caching, at most 4 breakpoints, a 20-block lookback, a **512-token minimum on Haiku 5.5**, `max_tokens: 0` pre-warm, and the usage fields `cache_read_input_tokens` and `cache_creation_input_tokens`;
  - headers are `x-api-key` and `anthropic-version: 2023-06-01`;
  - no `temperature`, `top_p` or `top_k` is sent, since non-default values return 400 on Haiku 5.5.
- **DeepL**, from [the /v2/translate reference](https://developers.deepl.com/api-reference/translate): `Authorization: DeepL-Auth-Key …`, `text[]`, `source_lang`, `target_lang`, `context` (not billed), `model_type`; the response carries `translations[].text` and `model_type_used`. The endpoint does not stream.
- **Tests** (`cargo test` in `spikes/ttft`, 22 passing):
  - SSE parser edge cases;
  - request shapes for all three backends, including that the API key never appears in dumps;
  - parsing of a **recorded** llama-server stream, of Anthropic streams **transcribed verbatim** from the docs (basic, thinking, mid-stream `overloaded_error`) and of a constructed cache-usage stream;
  - DeepL response parsing;
  - four **end-to-end runs of the real measurement loop against a local mock HTTP server**: Anthropic pre-warm then stream, checking headers, bodies, TTFT ≥ the injected delays and cache usage; OpenAI cold mode with its nonce; DeepL plus an HTTP 456 quota error; and the keep-alive retry.
  - Fixture provenance is in `spikes/ttft/tests/fixtures/README.md`.
- **A bug found and fixed during the spike:**
  - In the first full run, 22 of 300 warm requests failed 0.14–0.57 ms after sending (typically 0.17 ms). reqwest had reused a pooled keep-alive connection that llama-server (cpp-httplib, `Keep-Alive: timeout=5, max=100`) had already closed.
  - The harness now retries, at most twice, only errors raised before any response byte, and times from the first attempt. In the final runs, 33 (15 warm, 18 cold) requests needed one retry, and no request failed.
  - The aborted run is kept in `aborted-run-keepalive/`, with `NOTE.txt`.
- **chrF scorer:** `tools/mt-eval` matches sacreBLEU 2.6.0 bit for bit on 40 pairs × 6 configurations through the Python API, and with zero difference through the CLI (`chrf-sacrebleu-parity.{csv,json}`; see `tools/mt-eval/README.md`).

## Commands

Everything runs from the repo root. `nixpkgs` is pinned to the `flake.lock` revision.

```sh
# Model (8.99 GB): resumable download, then verify against the HF LFS oid
mkdir -p .cache/models/sugoitoolkit__Sugoi-14B-Ultra-GGUF && cd $_
curl -L -C - --retry 5 --retry-all-errors -o Sugoi-14B-Ultra-Q4_K_M.gguf \
  https://huggingface.co/sugoitoolkit/Sugoi-14B-Ultra-GGUF/resolve/d8dd836bf519a604530779cbf5ce13ffb35c3eeb/Sugoi-14B-Ultra-Q4_K_M.gguf
echo "d34cdc5f1be98091fdef6cedaf0a84978ca17c785a7b99c57ca22e44d4687b77  Sugoi-14B-Ultra-Q4_K_M.gguf" | sha256sum -c
cd -

# Local measurement: hardware info, sampler, server, warm + cold, summary, chrF
spikes/ttft/scripts/run-local.sh
spikes/ttft/scripts/plot.sh                                   # -> ttft-local-ecdf.png
spikes/ttft/scripts/load-analysis.sh > docs/verification/phase0/ttft/ttft-vs-load.txt

# Quiet confirmation run (when the load is low): server, then 60 warm lines of s01-s04
# (gpu-sampling-quiet.csv came from the same 1 Hz loop as run-local.sh)
spikes/ttft/scripts/llama-server.sh .cache/ttft/quiet-server.log &
spikes/ttft/target/release/ttft run --backend openai --model sugoi-14b-ultra-q4km \
  --base-url http://127.0.0.1:18473/v1 --temperature 0.1 \
  --extra-body '{"top_k":40,"top_p":0.95,"min_p":0.05,"repeat_penalty":1.1,"seed":42}' \
  --mode warm --scenes s01,s02,s03,s04 --out docs/verification/phase0/ttft/local-warm-quiet.jsonl
kill %1   # or kill the llama-server PID (pgrep -x llama-server); don't use pkill -f with a pattern that is in your own command line

# Vulkan throughput for the same GGUF
nix shell github:NixOS/nixpkgs/e7439b6b14ad3cc35d05608ebca9bce01a25f5f8#llama-cpp-vulkan -c llama-bench \
  -m .cache/models/sugoitoolkit__Sugoi-14B-Ultra-GGUF/Sugoi-14B-Ultra-Q4_K_M.gguf -ngl 999 -fa 1 -p 512,64,32 -n 32 -r 3

# MetricX-24 on CPU (model files and hashes: tools/mt-eval/README.md)
for m in warm cold; do
  tools/mt-eval/metricx/run-metricx.sh docs/verification/phase0/ttft/local-$m.jsonl \
    docs/verification/phase0/ttft/metricx-local-$m.json --threads 16 --batch-size 8
done

# Cloud (needs keys, see above); in this run it recorded "blocked"
spikes/ttft/scripts/run-cloud.sh

# Harness and scorer checks
nix develop -c bash -c 'cd spikes/ttft && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test'
nix develop -c bash -c 'cd tools/mt-eval && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test'
tools/mt-eval/scripts/parity-report.sh
```

## Evidence (`docs/verification/phase0/ttft/`)

| File | What it shows |
|---|---|
| `local-warm.jsonl`, `local-cold.jsonl` | One record per request: timings, HTTP status, retries, the cleaned and raw answer, the reference, usage, and llama.cpp `timings` (prompt_n, cache_n, prompt_ms, predicted_ms) |
| `summary-local.json` | p50/p95/mean/min/max for TTFT, total and TTFB, plus the steady subset and the evaluated and cached prompt tokens |
| `ttft-local.csv` | A flat per-line table of the above |
| `ttft-local-ecdf.png` | The distribution chart |
| `gpu-sampling.csv`, `ttft-vs-load.txt` | 1 Hz GPU busy %, GTT use and load average, and TTFT per load bucket |
| `hardware.txt`, `llama-server-props.json`, `llama-server.log` | CPU, kernel, Mesa/RADV, `vulkaninfo --summary`, llama.cpp version and devices, GTT before and after load, the server's effective settings, and the server log |
| `run-local-*.log` | The harness's own summary lines |
| `chrf-local-*.json`, `chrf-local-*-lines.csv`, `chrf-local-*.txt` | chrF/chrF++ overall, per bucket and per line |
| `cloud-*.jsonl`, `run-cloud-*.log` | The blocked cloud attempts, with their reasons |
| `request-*-s01-04.json` | The exact request (and pre-warm) each backend sends for line s01-04, with secrets redacted |
| `chrf-sacrebleu-parity.*`, `chrf-parity-*.txt` | Scorer parity with sacreBLEU |
| `aborted-run-keepalive/` | The first, aborted run that exposed the keep-alive bug |
| `local-warm-quiet.jsonl`, `summary-local-quiet.json`, `gpu-sampling-quiet.csv`, `run-local-warm-quiet.log` | The 60-line warm run at low load |
| `llama-bench.txt` | Vulkan-backend throughput (pp512/pp64/pp32/tg32) for the same GGUF |
| `metricx-local-{warm,cold}.json`, `metricx-local-*.log` | MetricX-24 per line, per register, self-check, tokenizer agreement, timings and versions |
| `summary-cloud.json` | The cloud summary, all three groups `blocked` |
