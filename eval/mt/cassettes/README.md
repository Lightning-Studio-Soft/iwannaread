# MT cassettes

Recorded model answers for every line of `eval/mt/vn-lines-v1.jsonl`, so the MT eval runs in CI with no network and no keys.

| Cassette | Model | Recorded | Source |
|---|---|---|---|
| `openrouter-haiku55.jsonl` | `anthropic/claude-haiku-5.5` through OpenRouter, provider Anthropic | 2026-10-08 | spike S3's warm run (`docs/verification/phase0/ttft/cloud-openrouter-haiku55-warm.jsonl`) |
| `llama-sugoi14b.jsonl` | Sugoi-14B-Ultra Q4_K_M on llama.cpp's server | 2026-10-08 | spike S3's warm run (`docs/verification/phase0/ttft/local-warm.jsonl`) |

## Format

JSONL. The first record is `{"kind":"meta", "client", "cassette", "model", "recorded", "source", "note"}`; `client` (`openrouter` or `llama.cpp`) picks the request settings the replay uses. Every other record is `{"id", "raw_text"}`: the model's raw answer to that line, before any cleaning. The answers are model output for the CC0 eval lines; they hold no keys, prompts or request ids.

## How the replay works

`crates/translate/tests/mt_replay.rs` sends every line, scene by scene with its glossary and summary, through the product's `TranslationSession` and `OpenAiCompatTranslator` to a loopback server. The server checks that each streaming request carries the line's Japanese and streams the recorded answer back as OpenAI chunks, three characters per event; the pre-warm gets a short answer. So the replay tests the request building, the SSE parser, the answer cleaner and the session, against fixed model text. It does not test the prompt: an answer is keyed by line, not by request.

`scripts/eval/mt-replay.sh` runs it and scores each cassette with `tools/mt-eval`, failing when chrF falls below a floor in `../gates.json`. CI runs it on every push (`.github/workflows/ci.yml`, job `quality`).

## Re-recording (weekly, a maintainer's decision)

The S3 answers came from the spike's prompt, not the product's. A live re-record replaces them with answers to today's prompt:

```sh
nix develop -c scripts/eval/rerecord-cassettes.sh openrouter        # needs OPENROUTER_API_KEY (.env); about $0.75
nix develop -c scripts/eval/rerecord-cassettes.sh llama http://127.0.0.1:18473/v1   # a local Sugoi-14B server, no key
```

Then look at the new scores, set the floors in `../gates.json` (corpus 0.3 below, buckets of 27+ lines 1.5 below), and commit both with the reason. `.github/workflows/rerecord.yml` holds the same steps as a manual workflow; it needs an `OPENROUTER_API_KEY` Actions secret, which the studio does not keep (CI has no secrets), so it stays manual until a maintainer decides.
