#!/usr/bin/env bash
# Spike S3, cloud part via OpenRouter: Claude Haiku 5.5 through OpenRouter's
# OpenAI-compatible API, pinned to the Anthropic provider, with automatic
# prompt caching (top-level cache_control) and reasoning effort low.
#
# The key is read from OPENROUTER_API_KEY (the repo's gitignored .env is
# sourced if present) and never printed or written.
#
# Usage, from the repo root:   spikes/ttft/scripts/run-openrouter.sh
# Env: OUT (docs/verification/phase0/ttft), LIMIT (300 lines per run)
# Cost: about $0.00004 per warm line and $0.0002 per cold line (2026-10 prices).
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase0/ttft}
limit=${LIMIT:-300}
mkdir -p "$out"
if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f .env ]; then set -a; . ./.env; set +a; fi
[ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }

nix develop -c cargo build --quiet --release --manifest-path spikes/ttft/Cargo.toml || exit 1
nix develop -c cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml || exit 1
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval
extra='{"cache_control":{"type":"ephemeral"},"provider":{"order":["Anthropic"],"allow_fallbacks":false},"reasoning":{"effort":"low"}}'

run() { # name mode
  local name=$1 mode=$2
  echo "== $name"
  { echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
    $ttft run --backend openai --base-url https://openrouter.ai/api/v1 --api-key-env OPENROUTER_API_KEY \
      --model anthropic/claude-haiku-5.5 --extra-body "$extra" --mode "$mode" \
      --limit "$limit" --out "$out/cloud-openrouter-$name.jsonl" --run-id "cloud-openrouter-$name" 2>&1
    echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"; } | tee "$out/run-cloud-openrouter-$name.log"
}

run haiku55-warm warm
run haiku55-cold cold

$ttft summarize --input "$out/cloud-openrouter-haiku55-warm.jsonl" --input "$out/cloud-openrouter-haiku55-cold.jsonl" \
  --out-json "$out/summary-cloud-openrouter.json"
for name in haiku55-warm haiku55-cold; do
  $mteval score --hyps "$out/cloud-openrouter-$name.jsonl" --only-present \
    --out-json "$out/chrf-cloud-openrouter-$name.json" --out-csv "$out/chrf-cloud-openrouter-$name-lines.csv" |
    tee "$out/chrf-cloud-openrouter-$name.txt"
done
