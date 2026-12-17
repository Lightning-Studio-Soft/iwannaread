# Phase 1: the `iwr-translate` crate

**Scope.** Turn spike S3 into product code: streaming backends for Anthropic, any OpenAI-compatible endpoint and DeepL; the four-block context engine; answer cleaning; generation-ID cancellation; and a tier 0 offline fallback (OPUS-MT on ONNX Runtime). Everything lives in `crates/translate`.

Work done 2026-10-08 on the workstation (headless: no windows, no overlays, no session buses touched). Evidence is in [`docs/verification/phase1/translate/`](../verification/phase1/translate/).

## Status

| Item | Status | Evidence |
|---|---|---|
| `AnthropicTranslator`: Messages API over raw HTTPS + SSE, `claude-haiku-5-5`, `output_config.effort: low`, no sampling params, 3 cache breakpoints, `max_tokens: 0` pre-warm | **Done, mock-tested only.** There is no Anthropic key on this machine, so it has never talked to the real API | `tests/backends.rs` (12 tests use the Anthropic backend, on docs-transcribed and constructed fixtures) |
| `OpenAiCompatTranslator`: OpenRouter preset (Haiku 5.5, provider pinned to Anthropic, `reasoning.effort: low`, `cache_control`) and llama.cpp preset | **Done, live-tested** through OpenRouter | live run below; `tests/backends.rs` (recorded llama-server and OpenRouter streams) |
| `DeepLTranslator`: `latency_optimized`, with `context` | **Done, mock-tested only** (no DeepL key) | `tests/backends.rs` |
| Context engine: blocks A–D, glossary injected only when a term appears, scene summary refreshed in the background, batch drops, pre-warm per scene | **Done, live-tested** | unit tests in `src/context.rs`; `live-openrouter-append-only.txt` |
| Answer cleaning before the display and block D, with format validation | **Done.** The S3 speaker echo is fixed on a real recording and on 4 of 20 live lines | `src/clean.rs` tests; `tests/backends.rs` (`openrouter_recorded_stream`); live run |
| Generation-ID cancellation | **Done.** Mutation-checked: disabling the guard fails 5 tests | `tests/cancel_fallback.rs` |
| Tier 0: OPUS-MT ja→en on `ort`; `FallbackTranslator` | **Done.** Bit-exact with PyTorch greedy decoding on 300/300 lines | `opus-mt-parity.txt`, `opus-mt-{int8,fp32}-*`, `tests/opus_mt.rs` |
| fmt, clippy `-D warnings`, `cargo test --workspace`, `cargo deny`, Windows and macOS cross-checks, Windows tests under Wine | **All pass** | `checks.txt`, `test-linux-workspace.txt`, `test-windows-wine.txt` |

**Not done or not verified:**
- Direct Anthropic and DeepL time to first token, and any live call to them (no keys). This is the open ROADMAP item from S3.
- The answer cleaner can still *show* a speaker label once for a speaker whose English name it doesn't know yet. Block D never holds one, and the engine then learns the name. See [Answer cleaning](#answer-cleaning).
- Every chrF number here uses the model-authored references in `eval/mt/`, which are still pending human review.

## Public API

```rust
// The trait (Phase 0 draft, extended).
pub trait Translator: Send + Sync {
    fn id(&self) -> &str;
    fn translate_stream(&self, request: TranslationRequest) -> DeltaStream; // Text..., then Done(Completion) or Err
    fn prewarm(&self, context: &Context) -> BoxFuture<'static, Result<Option<Usage>, TranslateError>>; // default: no-op
}
pub enum Delta { Text(String), Done(Box<Completion>) }   // was `Done` without data
pub struct Completion { text, raw, issues: Vec<FormatIssue>, translator, usage: Option<Usage>, fallback: Option<String>, timing: Timing }
pub struct Context { system, glossary, scene_summary, turns: Vec<Turn>, new_terms, speaker_labels }  // the four blocks
pub trait Summarizer { fn summarize(&self, SummaryRequest) -> BoxFuture<'static, Result<String, TranslateError>>; }

// Backends. Keys are always passed in (`ApiKey` never prints the secret).
AnthropicTranslator::new(ApiKey, AnthropicConfig::default())            // + Summarizer
OpenAiCompatTranslator::new(Some(key), OpenAiCompatConfig::openrouter_haiku())  // or ::llama_cpp(url, model), ::new(url, model); + Summarizer
DeepLTranslator::new(ApiKey, DeepLConfig::default())
opus_mt::OpusMtTranslator::load(model_dir, &OpusMtConfig::default())    // Linux, feature "opus-mt" (default)

// Composition.
FallbackTranslator::new(primary, tier0, Duration::from_millis(…))
LatestOnly::new(translator) / GenerationGate::{advance, guard, latest, is_current}
TranslationSession::new(translator, ContextEngine::new(ContextConfig::default()))
    .with_summarizer(llm.clone()).with_gate(gate)
    .begin_scene(summary).await      // block D cleared, block C set, cache pre-warmed
    .translate(generation, segment)  // DeltaStream; the line is recorded in block D on Done
    .engine()                        // lock: add_glossary, stats, turns, block_b, summary

// Cleaning and validation, also usable on their own.
clean::{StreamCleaner, CleanContext, clean_answer, validate}
```

`TranslationSession` is the intended entry point for the pipeline:
- Feed it each settled line with a fresh `Generation`. Stale lines end with `Err(Superseded)`.
- Show `Delta::Text`s append-only.
- On `Done`, the completion says which translator answered (`translator`), whether tier 0 was used (`fallback`), what the cleaner fixed (`issues`), the cache usage (`usage`) and where the time went (`timing`).
- `preview_request`/`preview_prewarm` on each backend return the exact wire request with the key redacted, for logs.

## Context engine

The report's four blocks, in cache order:

| Block | Here | Changes |
|---|---|---|
| A | `context::SYSTEM_PROMPT`: the S3 prompt plus a one-shot "never write the speaker" example and a note about the `(New terms: …)` line. The OCR caveat and the honorific policy are included; `HonorificPolicy::Drop` selects a second variant | never |
| B | glossary entries that have *appeared*, `JP \| EN \| notes` | at a rebase |
| C | scene summary | at a rebase |
| D | completed turns: user `Name「text」` (narration: bare text), assistant = cleaned text | +1 turn per line; batch drop at a rebase |

**Every change to the prefix is deferred to a rebase.** A rebase happens when block D reaches `max_turns` (default 20; it is cut to `keep_turns`, default 10, in one batch) or when a scene begins. In between:
- A glossary term that appears for the first time goes into *that line's user turn* as `(New terms: 美緒 = Mio (note))`. It stays in block D like any turn, and moves into block B at the next rebase.
- A refreshed summary waits as "pending" and replaces block C at the next rebase.

Between rebases every request is the previous request plus its answer plus one new line. The cache therefore misses once per rebase, instead of on every glossary hit or summary refresh. On llama.cpp a miss costs about 1.75 ms per token (S3).

On the live wire this holds exactly. `live-openrouter-append-only.txt` checks consecutive requests: 16 of 19 are pure appends. The three exceptions are gen 9 and gen 13 (batch drops, where the new terms and the refreshed summary land) and gen 16 (scene change).

**Summary refresh** (block C):
- After `summary_every` lines (default 50, in the design's 40–60 range), the session spawns a background `Summarizer` call: previous summary + names + the new lines → 60–120 words.
- The call is separate from the translation prompt, so it never disturbs the cache.
- Live: 3.1 s, $0.00023, and it produced a usable summary (`live-openrouter.jsonl`, record `"kind":"summary"`).

**Pre-warm** per scene:
- Anthropic: the same system blocks with `max_tokens: 0`, no streaming, and no top-level `cache_control`, matching the skill and docs guidance.
- OpenAI-compatible: the system message plus a placeholder turn, `max_tokens: 1`.
- Live, both pre-warms read 1,242 and 1,330 cached tokens.

## Answer cleaning

S3 found the speaker echo spreading through block D. `clean::StreamCleaner` sits between every backend and the caller.

**Rules:**
- Drop leading whitespace.
- Drop a speaker label at the very start: `Name:`, `Name：`, `[Name]`, `Name, "…`, `Name「…`.
- Drop one opening quote, unless the source line itself starts with one. Its closer is held back and dropped if it ends the answer.
- Show only the first line.
- Drop trailing whitespace.

**Validation.** Every fix and every remaining problem is reported in `Completion.issues`:
- fixes: `SpeakerLabelRemoved`, `WrappingQuotesRemoved`;
- problems: `UnbalancedQuote`, `ExtraLines{meta}` (the model's "Wait, the output contract says…" self-corrections, all seen in S3), `MetaCommentary`, `Empty`, `Untranslated`.

`ContextEngine::record` runs the full cleaner once more before anything enters block D. It is idempotent for this crate's backends and a safety net for others. When the first line is meta-commentary, the corrected last line is used for block D. The S3 raw outputs are unit-test fixtures (`Kaede, "…"`, `Mio: "…"`, `Mori-sensei, "…"`, `[King]`, `国王「…」`, self-corrections).

**The hold-back trade-off, measured.** To stay append-only, the cleaner must not show text that might turn out to be a label.
- Holding for *any* capitalised first word cost a median **258 ms** in the second live run, because OpenRouter sends a one-word first chunk and the next one ~250 ms later.
- The final policy:
  - The cleaner always waits while the answer could still be a **known** name: the name box, its glossary translation and its parts, narration labels, and labels the engine **learned** for that speaker.
  - It waits for **generic** capitalised labels only when the speaker has no known English name.
- Live result:
  - median hold **0 ms**;
  - TTFT p50 **644 ms**, equal to the 642 ms S3 measured through the spike harness;
  - all 4 echoed labels (Mio, Haruto, Mio, Kaede, all known names) were held about 330 ms and stripped;
  - no label reached the display.
- The cost: an unknown speaker's first echoed label can be *shown* once. Block D still gets it stripped, and the engine learns it (`echoed_labels_are_learned_per_speaker`, `learned_labels_are_held_for`).

## Cancellation

`GenerationGate` holds the newest generation in a `tokio::sync::watch`. `gate.guard(g, stream)` and `LatestOnly` hand out an item only while `g` is still the newest, re-checking after each item is produced. When both are ready, cancellation wins. When a newer generation appears, the stream yields one `Err(Superseded{generation, by})` and ends, and the inner stream is dropped, which closes the HTTP connection.

Tests, in `tests/cancel_fallback.rs` on Tokio's paused clock:
- a newer generation cuts an older stream;
- a stale request never reaches the backend;
- a silent stream is cancelled at the moment the gate moves, not when it wakes;
- six lines 150 ms apart with a consumer polling every live stream at once: every received text belonged to the newest generation at that moment;
- over real HTTP, the mock server saw the client hang up mid-stream.

**Mutation check:** with `guard` short-circuited, 5 of these tests fail.

## Tier 0: OPUS-MT

**Model.** `Xenova/opus-mt-ja-en` @ `1a906cfaaf7c8f4193f67f5885c082aa6dbd9d16`, the transformers.js ONNX export of Helsinki-NLP's `opus-mt-ja-en`.

**Licence.** The OPUS-MT project releases its models under **CC-BY 4.0** (Helsinki-NLP/OPUS-MT-train README); the HF model card says Apache-2.0. Both allow redistribution; attribution is required, and nothing is non-commercial.

**Tokenizer.** The repo's `tokenizer.json` is **not** used:
- its normalizer is a `Precompiled` map with a null charsmap;
- its `unk_id` is 2, which is `.`.

Instead, `opus_mt/spm.rs` parses `source.spm` (a small protobuf reader) and runs SentencePiece's Unigram Viterbi. Unknown runs merge into one `<unk>`, and normalization is NFKC plus SentencePiece's NMT rules. Pieces map to ids through `vocab.json`, then `</s>` is appended. This is exactly what `MarianTokenizer` does: I read its source (transformers 5.17.0) to confirm there is no Moses step in `_tokenize`.

**Decoding.** Greedy decoding with the merged decoder's KV cache (`use_cache_branch`). Pieces stream to the caller from Tokio's blocking pool; dropping the stream stops the decoder.

**Verified against an independent implementation** (`crates/translate/scripts/opus-mt-parity.sh`). Hugging Face transformers on PyTorch, with the *original* Helsinki-NLP weights (`pytorch_model.bin`, SHA-256 equal to the HF LFS oid), compared with our ONNX fp32 path with the loop guard off:

```
tokenizer: pieces identical 300/300, input ids identical 300/300
greedy decode: output ids identical 300/300, text identical 300/300
```

**Loop guard.** Plain greedy decoding loops on two lines ("No, no, no, …" for 152 tokens), in PyTorch too.
- The guard caps the output at 3 × input + 16 tokens.
- Once a period of 1–4 tokens has repeated 5 times, it bans the token that would repeat it once more, for that step only.
- A first version that *stopped* decoding at 4 repeats cut 「ふはははは！ 愚かなり…」 to "Ha ha ha ha ha". The final version keeps "…! You're stupid and a child of men", and turns the loop into "Hey, hey, hey, hey, hey, hey. Where are you looking? Cora."

**Quality and speed** (`crates/translate/scripts/opus-mt-eval.sh`, `opus-mt-rss.sh`; 4 intra-op threads, no spinning, `taskset -c 0-3`):

| Weights | chrF2 / chrF2++ (300 lines) | first piece p50 | per line p50 / p95, 50 lines at load ≈5 | per line p50 / p95, 300 lines at load 7–13 | peak RSS | load time |
|---|---|---|---|---|---|---|
| **int8 (default)** | **34.74 / 33.74** | 10 ms | 102 / 194 ms | 122 / 261 ms | 562 MB | 0.26 s |
| fp32 | 35.46 / 34.43 | 8 ms | 60 / 112 ms | 74 / 134 ms | 1,087 MB (865 MB, prepacking off) | 0.55–0.95 s |

- For comparison, Haiku 5.5 scored 63.3 and Sugoi-14B 56.7 in S3 against the same references. That is the "weak on VN dialogue" the report expects; tier 0 is only a fallback.
- fp32 is faster on this Zen 5 CPU. The int8 export uses dynamic quantization, and its footprint stays at 562 MB whatever the ORT optimisation level or prepacking. The fallback stays resident, so the default is int8.
- Both run comfortably inside a fallback deadline.

**Fallback semantics.** `FallbackTranslator::new(primary, tier0, deadline)` waits up to `deadline` for the primary's first text. If the primary fails or answers empty first, tier 0 starts at once. After the deadline, both race, and whichever shows text first wins; the other is dropped. A primary error after its first text is passed on, never papered over with tier 0 (the design's "never flash a tier 0 draft").

The 8 fallback tests cover every branch. `tests/opus_mt.rs` runs the real model behind a silent primary and checks `fallback == "no first token within 200 ms"`.

## Live OpenRouter run

Command: `crates/translate/scripts/live-openrouter.sh`. The key is sourced from `.env` in the shell only, and the test asserts that neither output file contains it.

The run translated 20 lines (scene s01 and the first 5 lines of s02) with the full engine. The windows were shrunk (`max_turns 8`, `keep_turns 4`, `summary_every 8`) so the run exercises 2 batch drops, a summary refresh and a scene change.

| Metric | Value |
|---|---|
| Lines OK | 20/20 |
| Prompt-cache hits | **20/20** lines (1,169–1,813 cached tokens), both pre-warms read the cache |
| TTFT (request sent → first shown text) | p50 **644 ms**, p95 1,028 ms, min 506, max 1,103 |
| First raw model text | p50 629 ms, p95 836 ms (S3 harness: p50 642, p95 812) |
| Cleaner hold | p50 0 ms; p95 336 ms; max 411 ms (the 4 lines with a held, stripped label) |
| Labels removed | 4 (s01-02 `Mio:`, s01-03 `Haruto:`, s01-13 `Mio:`, s02-05 `Kaede:`); none shown, block D clean (0 validation failures) |
| Engine | 4 rebases (2 batch drops, 2 scene starts), 1 summary applied |
| Cost | $0.00104 reported per request (20 lines + 2 pre-warms + 1 summary), $0.00093 by the key-usage delta |
| chrF2 on these 20 lines | 50.4 (single 20-line runs scored 50.4–58.2 across 3 runs: too few lines to compare) |

The total spend for this work was about $0.003: three 20-line runs plus one recorded fixture request. The budget was $0.05.

**TTFT p95 is set by the label holds.** The model's own first text is as fast as in S3, and the 4 echoed lines wait about one chunk interval for the label to end. Reducing the echo at the source would bring p95 down.

**Prompt echo rate.** The raw echo rate was 4–5 of 20 lines, even with the one-shot example in block A. The one-request fixture recording (`openrouter-recorded.sse`, minimal system prompt) echoed too: `Mio: "Hey, Haru, bread again?"`. Trying a structured-metadata turn format (speaker outside the line) is a cheap follow-up; the cleaner makes it a latency question, not a correctness one.

## Reproduce

All commands run from the repo root. In a worktree, set `MODELS=/path/to/main/.cache/models` and `ENV_FILE=/path/to/main/.env`.

```sh
nix develop -c cargo fmt --all -- --check && nix develop -c cargo clippy --workspace --all-targets -- -D warnings
IWR_OPUS_MT_DIR=$PWD/.cache/models/Xenova__opus-mt-ja-en nix develop -c cargo test --workspace   # offline; OPUS-MT tests SKIP without the model
nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-translate                  # under Wine
for t in x86_64-pc-windows-msvc aarch64-apple-darwin; do nix develop -c cargo check --target $t -p iwr-translate; done
crates/translate/scripts/opus-mt-eval.sh        # chrF + latency, int8 and fp32
crates/translate/scripts/opus-mt-rss.sh         # peak RSS, prepacking on/off
crates/translate/scripts/opus-mt-parity.sh      # vs PyTorch (needs the Helsinki-NLP files below)
crates/translate/scripts/live-openrouter.sh     # live, about $0.001
crates/translate/scripts/check-append-only.sh docs/verification/phase1/translate/live-openrouter-requests.jsonl
crates/translate/scripts/record-openrouter-fixture.sh   # re-records tests/fixtures/openrouter-recorded.sse
```

Models, pinned and verified against the HF tree hashes (`.cache/models/MANIFEST.tsv` has every file with its SHA-256):

```sh
rev=1a906cfaaf7c8f4193f67f5885c082aa6dbd9d16; d=.cache/models/Xenova__opus-mt-ja-en; mkdir -p $d/onnx
for f in config.json generation_config.json tokenizer_config.json special_tokens_map.json source.spm target.spm vocab.json \
         onnx/encoder_model_quantized.onnx onnx/decoder_model_merged_quantized.onnx onnx/encoder_model.onnx onnx/decoder_model_merged.onnx; do
  curl -sSL -C - --retry 5 -o $d/$f https://huggingface.co/Xenova/opus-mt-ja-en/resolve/$rev/$f; done
# Reference weights for the parity check only (not shipped):
rev=0770961a39ba6bd66305b149c3f4110bcafca2e6; d=.cache/models/Helsinki-NLP__opus-mt-ja-en; mkdir -p $d
for f in config.json generation_config.json tokenizer_config.json vocab.json source.spm target.spm pytorch_model.bin README.md; do
  curl -sSL -C - --retry 5 -o $d/$f https://huggingface.co/Helsinki-NLP/opus-mt-ja-en/resolve/$rev/$f; done
```

Runtime files for tier 0, int8: `config.json`, `source.spm`, `vocab.json`, `onnx/encoder_model_quantized.onnx` (50.7 MB) and `onnx/decoder_model_merged_quantized.onnx` (58.0 MB).

## Evidence (`docs/verification/phase1/translate/`)

| File | What it shows |
|---|---|
| `checks.txt` | fmt, clippy `-D warnings`, `cargo deny`, Windows-MSVC and macOS cross-checks: all exit 0 |
| `test-linux-workspace.txt` | `cargo test --workspace` with the OPUS-MT model present: all pass (iwr-translate: 32 unit, 19 backend, 13 cancel/fallback, 3 session, 2 OPUS-MT; the live test ignored) |
| `test-windows-wine.txt` | the crate's tests as Windows executables under Wine: all pass (OPUS-MT is Linux-only) |
| `opus-mt-parity.txt`, `opus-mt-parity.log`, `opus-mt-parity-*.jsonl` | tokenizer and greedy-decode parity with PyTorch, 300/300 |
| `opus-mt-{int8,fp32}.jsonl`, `*-summary.json`, `*-chrf.{txt,json}`, `*-chrf-lines.csv`, `*.log` | per-line output, timings, load average and loop-guard hits; chrF overall and per register |
| `opus-mt-rss.txt` | peak RSS and latency, int8/fp32 × prepacking on/off |
| `live-openrouter.jsonl` | every request of the live run: pre-warms, 20 lines (raw and cleaned text, issues, timings, cache usage, cost, block sizes), the summary call, and a summary record |
| `live-openrouter-requests.jsonl` | each exact wire request, with `authorization: <redacted>` |
| `live-openrouter-append-only.txt` | the append-only check over those requests |
| `live-openrouter.log`, `live-openrouter-chrf.{txt,json}` | console log with load averages; chrF of the 20 lines |
