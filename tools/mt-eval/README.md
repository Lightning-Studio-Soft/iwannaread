# mt-eval

Scores machine-translation hypotheses against `eval/mt/vn-lines-v1.jsonl` with **chrF** and **chrF++**, using the same algorithm as sacreBLEU 2.6.0 and producing bit-identical scores. It is its own Cargo workspace.

```sh
# Build
nix develop -c cargo build --release --manifest-path tools/mt-eval/Cargo.toml

# Score a run (JSONL with `id` and `hyp`; the S3 harness output works as-is)
tools/mt-eval/target/release/mt-eval score --hyps run.jsonl \
  --out-json scores.json --out-csv per-line.csv
#   --only-present      score only the lines that have a hypothesis
#   --missing-as-empty  count missing lines as empty output (default: missing lines are an error)
#   --hyp-field NAME    take the text from another field

# sacreBLEU-style plain-text mode (one segment per line), e.g. for parity checks
tools/mt-eval/target/release/mt-eval txt --hyp hyp.txt --ref ref.txt --word-order 2 --sentence-level
```

`score` prints corpus chrF2 and chrF2++ with a sacreBLEU-style signature, plus buckets by register and by honorific flag. With `--out-json` it also writes per-scene buckets. Records without an `id` (the harness's pre-warm and blocked records) and records whose text is `null` (failed requests) are skipped.

## Definition

The defaults are sacreBLEU's: character n-grams up to order 6, beta = 2, and word order 0 for chrF or 2 for chrF++. No lowercasing, and whitespace is excluded from character n-grams. Precision and recall are macro-averaged over the effective orders, and a corpus score sums the per-segment statistics before computing F-beta. `src/chrf.rs` is a literal port of `sacrebleu/metrics/chrf.py` and `helpers.py`, and handles these edge cases the same way:

- Strings are handled as Unicode code points, and whitespace follows Python's `str.split()`, which also treats U+001C to U+001F as whitespace (unlike Rust's `char::is_whitespace`).
- For chrF++ word n-grams, one ASCII punctuation mark is peeled off the end of each word or, failing that, off its start.
- When the reference has no n-grams of some order, that order's hypothesis count is reported as 0.
- `txt` mode reads files the way the sacreBLEU CLI does: universal newlines, then `rstrip()` on every line.

## Verified against sacreBLEU

| Check | Result |
|---|---|
| `cargo test --test sacrebleu_parity`: 40 sentence pairs × 6 configurations (chrF, chrF++, lowercase, eps-smoothing, whitespace, chrF1+ with 4/1 orders), sentence- and corpus-level, against the Python API | **bit-identical** (max abs diff 0) |
| `scripts/parity-report.sh`: the sacreBLEU **CLI** versus `mt-eval txt` on the same 40 pairs, chrF and chrF++ | max abs diff 0 (sentence and corpus) |

The pairs (`tests/fixtures/parity-pairs.json`) cover identical, empty-hypothesis, empty-reference, single-character, accented, Japanese, tab and U+3000 whitespace, U+001F, zero-width space, punctuation-peeling, ellipsis, dash, quote, repeated n-gram, trailing whitespace and emoji cases, plus 16 realistic MT outputs for eval lines. The evidence is in `docs/verification/phase0/ttft/chrf-sacrebleu-parity.{csv,json}` and `chrf-parity-{hyp,ref}.txt`. Regenerate the expected values with:

```sh
tools/mt-eval/scripts/sacrebleu-parity.sh   # Python API -> tests/fixtures/sacrebleu-parity.json
tools/mt-eval/scripts/parity-report.sh      # CLI comparison -> docs/verification/phase0/ttft/
```

Both use the nixpkgs revision pinned in `flake.lock`. `nix shell nixpkgs#python3Packages.sacrebleu` puts only the `sacrebleu` script on `PATH`, not a `python3` that can import it. The API check therefore runs `python3.withPackages (p: [ p.sacrebleu ])`.

One trap found on the way: serde_json's default float parser can be off by one ULP. The `float_roundtrip` feature is required for exact comparisons.

## Why there is no Japanese tokenizer

The references are English. chrF works on characters with whitespace removed, and chrF++ adds whitespace-split word n-grams, so neither needs a tokenizer for English output. The report's `ja-mecab` refers to sacreBLEU's **BLEU** tokenizer for **Japanese output** (EN→JA). BLEU needs word segmentation, and Japanese has no spaces. If the project ever scores EN→JA, use `sacrebleu --tokenize ja-mecab` for BLEU; chrF still works on Japanese unsegmented, but chrF++'s word n-grams would be meaningless.

## MetricX-24 (stretch)

`metricx/metricx24.py` runs `google/metricx-24-hybrid-large-v2p6` (Apache-2.0, mT5-large, 4.9 GB fp32) on CPU, using nixpkgs' torch and transformers. It ports the input format from `metricx24/predict.py`: `source: … candidate: … reference: …`, the mT5 tokenizer, max length 1536, the final EOS dropped. It also ports `MT5ForRegression`'s scoring: one decoder step, the logit of token 250089, clamped to [0, 25]. Lower is better. Before scoring, a self-check requires a reference scored against itself to land near 0 and an empty or unrelated candidate to score much worse, which catches broken weight loading.

```sh
# Files (Apache-2.0), into .cache/models/<owner>__<repo>/:
#   google/metricx-24-hybrid-large-v2p6 @ 51e875ba5c525c81627cfd135ee10f43c87dce00
#     config.json, pytorch_model.bin (4,918,511,321 B, sha256 f584e231b25a20d7766f03fa464d0b990e235b8514a3de2034002132c04a2878)
#   google/mt5-large @ 50b7223e98fcd124b0cabb1ec81bc6324c7df107
#     spiece.model, special_tokens_map.json, tokenizer_config.json, config.json
tools/mt-eval/metricx/run-metricx.sh docs/verification/phase0/ttft/local-warm.jsonl out.json --threads 16
```

**Status: runs on CPU.** On 2026-10-08 it scored the S3 local runs in 20–24 s per 300 lines on 16 threads. Loading takes about 1 s; the per-line cost is 0.07–0.08 s. Means were 2.43 (warm) and 2.58 (cold); see `docs/spikes/S3-time-to-first-token.md` and `docs/verification/phase0/ttft/metricx-local-*.json`.

What was checked:
- The self-check gives 0.93 for an identical candidate, 10.3 for an empty one and 12.0 for an unrelated one.
- Sentence-level MetricX correlates with chrF at r = −0.48.
- Tokenisation uses `spiece.model` through SentencePiece. The HF fast tokenizer agreed on 300 of 300 inputs; transformers 5's "incorrect regex pattern" warning is a Mistral heuristic and does not apply.
- The checkpoint's `tie_word_embeddings: false` means no output scaling in either MetricX or transformers 5.

What was not checked: a numeric comparison against Google's reference code under transformers 4.x.

spiece.model is stored in plain git (no LFS), so check it with `git hash-object spiece.model`, which must equal `26a2a78808e998e45d2e0c184265897e6695b914`.
