#!/usr/bin/env bash
# Re-record the MT cassettes against the live APIs (the weekly job; a
# maintainer's decision: it needs OPENROUTER_API_KEY and spends about $0.75).
#   nix develop -c scripts/eval/rerecord-cassettes.sh [openrouter] [llama URL]
# openrouter: all 300 eval lines through the product's session
#   (crates/translate/tests/live_openrouter.rs with IWR_LIVE_LINES=300) →
#   eval/mt/cassettes/openrouter-haiku55.jsonl.
# llama URL: Sugoi-14B on a running llama.cpp server (spikes/ttft/scripts/
#   llama-server.sh, e.g. http://127.0.0.1:18473/v1) through spike S3's
#   harness → eval/mt/cassettes/llama-sugoi14b.jsonl. Local, no key.
# The key comes from the environment or the gitignored .env and is never
# printed. Afterwards: IWR_MT_NO_GATE=1 scripts/eval/mt-replay.sh, look at the
# scores, update eval/mt/gates.json, and commit the cassettes with the reason.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
work=${IWR_RERECORD_DIR:-$root/.cache/rerecord}
mkdir -p "$work"
today=$(date -u +%F)
meta() { # client cassette model source
  jq -cn --arg client "$1" --arg name "$2" --arg model "$3" --arg src "$4" --arg day "$today" \
    '{kind:"meta", client:$client, cassette:$name, model:$model, recorded:$day, source:$src,
      note:"raw model answers per eval line, replayed by crates/translate/tests/mt_replay.rs"}'
}
want=${1:-openrouter}
if [ "$want" = openrouter ]; then
  env_file=${ENV_FILE:-$root/.env}
  # shellcheck source=/dev/null
  if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f "$env_file" ]; then set -a; . "$env_file"; set +a; fi
  [ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }
  IWR_LIVE_OUT="$work/openrouter" IWR_LIVE_LINES=300 OPENROUTER_API_KEY=$OPENROUTER_API_KEY \
    cargo test --release -p iwr-translate --test live_openrouter -- --ignored --nocapture
  { meta openrouter openrouter-haiku55 "anthropic/claude-haiku-5.5 through OpenRouter (provider Anthropic)" \
      "scripts/eval/rerecord-cassettes.sh (live_openrouter.rs, 300 lines)"
    jq -c 'select(.kind == "line") | {id, raw_text}' "$work/openrouter.jsonl"; } > "$work/openrouter-haiku55.jsonl"
  n=$(grep -c '"raw_text"' "$work/openrouter-haiku55.jsonl")
  [ "$n" -eq 300 ] || { echo "only $n of 300 lines recorded; cassette not replaced" >&2; exit 1; }
  mv "$work/openrouter-haiku55.jsonl" eval/mt/cassettes/openrouter-haiku55.jsonl
elif [ "$want" = llama ]; then
  url=${2:?llama needs the server URL, e.g. http://127.0.0.1:18473/v1}
  cargo build --release --manifest-path spikes/ttft/Cargo.toml
  spikes/ttft/target/release/ttft run --backend openai --model sugoi-14b-ultra-q4km \
    --base-url "$url" --temperature 0.1 \
    --extra-body '{"top_k":40,"top_p":0.95,"min_p":0.05,"repeat_penalty":1.1,"seed":42}' \
    --mode warm --out "$work/llama.jsonl"
  { meta llama.cpp llama-sugoi14b "Sugoi-14B-Ultra Q4_K_M through llama.cpp's server" \
      "scripts/eval/rerecord-cassettes.sh (spikes/ttft, warm)"
    jq -c 'select(.kind == "line" and .raw_text != null) | {id, raw_text}' "$work/llama.jsonl"; } > "$work/llama-sugoi14b.jsonl"
  n=$(grep -c '"raw_text"' "$work/llama-sugoi14b.jsonl")
  [ "$n" -eq 300 ] || { echo "only $n of 300 lines recorded; cassette not replaced" >&2; exit 1; }
  mv "$work/llama-sugoi14b.jsonl" eval/mt/cassettes/llama-sugoi14b.jsonl
else
  echo "usage: $0 [openrouter | llama URL]" >&2; exit 2
fi
IWR_MT_NO_GATE=1 scripts/eval/mt-replay.sh "$work/replay"
echo "Re-recorded. Compare the scores above with eval/mt/gates.json before committing."
