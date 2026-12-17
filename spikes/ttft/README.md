# Spike S3: time-to-first-token harness

A Rust CLI that translates `eval/mt` scene by scene and records time to first token (TTFT) for each line. It is its own Cargo workspace. The report and the verdicts are in [`docs/spikes/S3-time-to-first-token.md`](../../docs/spikes/S3-time-to-first-token.md).

```sh
nix develop -c cargo build --release --manifest-path spikes/ttft/Cargo.toml
spikes/ttft/target/release/ttft run --backend openai|anthropic|deepl --mode warm|cold [--scenes s01,s02] [--limit N] --out run.jsonl -v
spikes/ttft/target/release/ttft summarize --input run.jsonl [--input other.jsonl] --out-json summary.json
spikes/ttft/target/release/ttft dump-request --backend anthropic --scene s01 --line 4 --prewarm   # secrets redacted
```

`run` also takes `--system-prompt-file FILE` (replace block A, e.g. with the product's prompt), `--strict-clean` (clean answers with the product cleaner's rules for known names and keep the first line only); `--lines`/`--scenes-file` choose another eval set.

| Script | What it does |
|---|---|
| `scripts/llama-server.sh` | Starts llama.cpp's server (nixpkgs `llama-cpp-vulkan`, pinned via `flake.lock`) with Sugoi-14B-Ultra Q4_K_M on 127.0.0.1:18473. It is headless. |
| `scripts/run-local.sh` | The full local measurement: hardware info, a GPU and load sampler, the server, a warm run and a cold run, the summary, and chrF. Writes to `docs/verification/phase0/ttft/`. |
| `scripts/run-cloud.sh` | The Anthropic (warm and cold) and DeepL runs. Each backend needs its key in the environment; a missing key is recorded as `blocked`. |
| `scripts/plot.sh` | Draws the TTFT ECDF chart with gnuplot. |
| `scripts/compare-local.sh`, `scripts/compare-openrouter.sh` | The translator comparison ([`docs/phase2/translators.md`](../../docs/phase2/translators.md)): one GGUF on llama-server, or one OpenRouter model, warm, with chrF and the format check. |
| `scripts/format-check.sh` | Counts speaker-name echoes, wrapping quotes, extra lines, commentary and leftover Japanese in a run. |
| `scripts/compare-summary.sh`, `scripts/compare-estimate.sh`, `scripts/compare-plot.sh` | One table over many runs; an RTX 3080 Ti latency estimate from llama.cpp's timings; the comparison chart. |
| `scripts/or-usage.sh` | The OpenRouter key's spend so far (the key goes to curl on stdin). |

## Backends

- **anthropic**: raw HTTPS and SSE against `/v1/messages`, using `claude-haiku-5-5` and `output_config.effort: "low"`. It sends no `temperature`, `top_p` or `top_k`, and leaves thinking at the model default unless `--thinking` is given. There are three cache breakpoints: block A, blocks B+C, and automatic caching (top-level `cache_control`) on the newest line. Warm mode pre-warms each scene with `max_tokens: 0`. The key is read from `ANTHROPIC_API_KEY`.
- **deepl**: `POST /v2/translate` with `model_type: latency_optimized`, `source_lang: JA`, `target_lang: EN-US`, and a `context` holding the scene summary, the glossary names, the previous 8 lines and the current speaker. The response is not streamed, so TTFT equals the full response time. `:fx` keys go to `api-free.deepl.com`. The key is read from `DEEPL_API_KEY`.
- **openai**: any `/v1/chat/completions` endpoint, streamed, with `stream_options.include_usage`. `--extra-body` passes server-specific sampling fields. llama.cpp's `timings` field (`prompt_n`, `cache_n`, …) is recorded when present.

## Measurement

For each request the harness records `ttfb_ms` (response headers received), `first_event_ms`, `first_thinking_ms`, `ttft_ms` (the first non-empty answer text) and `total_ms`, all measured from the moment the request is sent, with the JSON already serialised. A connection that fails before any response byte arrives (a stale keep-alive) is retried at most twice. Timing still starts at the first attempt, and the record notes `retries`.

- **warm**: the prefix is stable and each scene starts with a cache pre-warm. Block D grows append-only; when it exceeds 10 turns it drops to the last 5 in one batch, so the cache misses once instead of on every line.
- **cold**: a unique `[request <id>]` line goes first in every prompt, so no prefix cache can hit. This is the first line after an app start or a cache expiry.

## Tests

`cargo test` covers 24 tests:

- the SSE parser (chunk boundaries, CRLF, UTF-8);
- request shapes for all three backends, with secret redaction;
- parsing of a **recorded** llama-server stream, of Anthropic streams **transcribed** from its docs (basic, thinking, error), and of a constructed cache-usage stream;
- DeepL response parsing;
- the window logic;
- the strict clean-up (`clean_output_strict_rules`) and reasoning deltas from llama.cpp and OpenRouter;
- end-to-end runs of the real measurement loop against a local mock HTTP server: Anthropic pre-warm plus stream, OpenAI cold mode, DeepL plus an HTTP 456 error, and the keep-alive retry.

`tests/fixtures/README.md` gives each fixture's provenance.
