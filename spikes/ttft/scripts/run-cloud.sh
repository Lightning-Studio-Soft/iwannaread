#!/usr/bin/env bash
# Spike S3, cloud part: Claude Haiku 5.5 (effort low, prompt caching) and
# DeepL (latency_optimized, with context) over the eval set.
#
# Keys come only from the environment and are never written anywhere:
#   ANTHROPIC_API_KEY   for the Anthropic Messages API
#   DEEPL_API_KEY       for DeepL (keys ending in ":fx" use api-free.deepl.com)
# A backend whose key is missing is recorded as `"kind":"blocked"` and skipped.
#
# Usage, from the repo root:   spikes/ttft/scripts/run-cloud.sh
# Env: OUT (docs/verification/phase0/ttft), LIMIT (300 lines per run)
# Cost at 2026-10 prices: roughly 1.5k prompt tokens x 300 lines x 2 modes on
# Haiku 5.5 ($0.10/MTok input, cache reads $0.01/MTok) is well under $0.20;
# DeepL bills about 8k source characters (context is free).
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase0/ttft}
limit=${LIMIT:-300}
mkdir -p "$out"

nix develop -c cargo build --quiet --release --manifest-path spikes/ttft/Cargo.toml || exit 1
nix develop -c cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml || exit 1
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval

run() { # name, args...
  local name=$1; shift
  echo "== $name"
  $ttft run "$@" --limit "$limit" --out "$out/cloud-$name.jsonl" --run-id "cloud-$name" 2>&1 | tee "$out/run-cloud-$name.log"
  local rc=${PIPESTATUS[0]}
  if [ "$rc" -eq 3 ]; then echo "   blocked (missing key), recorded in $out/cloud-$name.jsonl"; fi
  return 0
}

# Anthropic: warm = cache pre-warmed per scene and appended to; cold = a
# unique nonce first in every request, so every request is a cache miss.
run anthropic-warm --backend anthropic --model claude-haiku-5-5 --effort low --mode warm
run anthropic-cold --backend anthropic --model claude-haiku-5-5 --effort low --mode cold
# DeepL has no prompt cache; one run. TTFT = full response time (no streaming).
run deepl --backend deepl --deepl-model-type latency_optimized --mode warm

inputs=()
for f in "$out"/cloud-anthropic-warm.jsonl "$out"/cloud-anthropic-cold.jsonl "$out"/cloud-deepl.jsonl; do
  [ -s "$f" ] && inputs+=(--input "$f")
done
$ttft summarize "${inputs[@]}" --out-json "$out/summary-cloud.json"

for name in anthropic-warm anthropic-cold deepl; do
  f="$out/cloud-$name.jsonl"
  if grep -q '"kind":"line"' "$f" 2>/dev/null; then
    policy=(--only-present)
    $mteval score --hyps "$f" "${policy[@]}" --out-json "$out/chrf-cloud-$name.json" --out-csv "$out/chrf-cloud-$name-lines.csv" | tee "$out/chrf-cloud-$name.txt"
  fi
done
