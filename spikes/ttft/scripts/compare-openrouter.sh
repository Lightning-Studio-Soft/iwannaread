#!/usr/bin/env bash
# Translator comparison (docs/phase2/translators.md), cloud part: one model
# through OpenRouter's OpenAI-compatible API, warm mode, the S3 prompt shape.
#
# Usage (repo root, inside `nix develop`):
#   spikes/ttft/scripts/compare-openrouter.sh NAME MODEL 'EXTRA_JSON'
# Env:
#   OUT          evidence dir (docs/verification/phase2/translators)
#   LIMIT        lines (300); SCENES (all), e.g. s01,s02 for a screening subset
#   PROMPT_FILE  replace block A with this file (ttft --system-prompt-file)
#   STRICT=1     clean answers with the product cleaner's name rules (ttft --strict-clean)
#   STOP_AT      refuse to start when the key's total spend (USD) is at or above this
#   LINES, SCENES_FILE  another eval set (ttft --lines/--scenes-file); without references chrF is skipped
#
# The key is read from OPENROUTER_API_KEY (the repo's gitignored .env is
# sourced if present) and never printed or written. Writes
# translators-NAME.jsonl, translators-run-NAME.log, translators-chrf-NAME.json,
# translators-format-NAME.json and one row of translators-openrouter-spend.tsv.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root" || exit 1
name=$1 model=$2 extra=$3
out=${OUT:-docs/verification/phase2/translators}
limit=${LIMIT:-300}
scenes=${SCENES:-all}
mkdir -p "$out"
if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f .env ]; then set -a; . ./.env; set +a; fi
[ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval
[ -x "$ttft" ] && [ -x "$mteval" ] || { echo "build spikes/ttft and tools/mt-eval (release) first" >&2; exit 1; }
prompt_args=()
[ -n "${PROMPT_FILE:-}" ] && prompt_args=(--system-prompt-file "$PROMPT_FILE")
[ -n "${STRICT:-}" ] && prompt_args+=(--strict-clean)
[ -n "${LINES:-}" ] && prompt_args+=(--lines "$LINES" --scenes-file "${SCENES_FILE:?SCENES_FILE with LINES}")

before=$(spikes/ttft/scripts/or-usage.sh) || { echo "cannot read the key's usage" >&2; exit 1; }
if [ -n "${STOP_AT:-}" ] && awk -v u="$before" -v s="$STOP_AT" 'BEGIN { exit !(u >= s) }'; then
  echo "spend $before >= STOP_AT $STOP_AT: not starting $name" >&2; exit 4
fi

jsonl=$out/translators-$name.jsonl
{
  echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg) model: $model extra: $extra scenes: $scenes limit: $limit prompt: ${PROMPT_FILE:-S3 built-in} clean: $([ -n "${STRICT:-}" ] && echo strict || echo S3)"
  $ttft run --backend openai --base-url https://openrouter.ai/api/v1 --api-key-env OPENROUTER_API_KEY \
    --model "$model" --extra-body "$extra" --mode warm --scenes "$scenes" --limit "$limit" \
    "${prompt_args[@]}" --out "$jsonl" --run-id "translators-$name" 2>&1
  echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
} | tee "$out/translators-run-$name.log"

after=$(spikes/ttft/scripts/or-usage.sh || echo NaN)
recorded=$(jq -s '[.[] | .usage.cost? // 0] | add // 0' "$jsonl")
lines=$(jq -s '[.[] | select(.kind == "line")] | length' "$jsonl")
spend=$out/translators-openrouter-spend.tsv
[ -s "$spend" ] || printf 'finished\trun\tmodel\tlines\tkey_usage_before\tkey_usage_after\trecorded_cost\n' > "$spend"
printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$(date -Iseconds)" "$name" "$model" "$lines" "$before" "$after" "$recorded" >> "$spend"
echo "spend: recorded \$$recorded for $lines lines; key usage $before -> $after"

if [ -z "${LINES:-}" ]; then
  $mteval score --hyps "$jsonl" --only-present --out-json "$out/translators-chrf-$name.json" \
    --out-csv "$out/translators-chrf-$name-lines.csv" | tee "$out/translators-chrf-$name.txt"
fi
spikes/ttft/scripts/format-check.sh "$jsonl" ${LINES:+"$LINES"} > "$out/translators-format-$name.json"
jq -c '{lines, errors, speaker_echo_raw, speaker_echo_left, wrapping_quotes_raw, multi_line, meta_commentary, japanese_left, empty}' \
  "$out/translators-format-$name.json"
