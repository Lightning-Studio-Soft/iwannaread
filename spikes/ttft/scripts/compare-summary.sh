#!/usr/bin/env bash
# Translator comparison (docs/phase2/translators.md): one table over all runs.
# For each RUN it reads OUT/translators-RUN.jsonl and the files the compare-*
# scripts wrote next to it, and prints CSV (and JSON with --json FILE):
#   timings (ttft summarize: TTFT p50/p95, steady-line TTFT p50/p95, total p50/p95),
#   chrF2/chrF2++ over all 300 lines (a failed line counts as empty) and over the
#   first 100 lines of the eval set (s01-s07, the cloud subset), MetricX-24 (all and first 100) when
#   translators-metricx-RUN.json exists, the format check, and the recorded cost.
# Env: OUT, PREFIX (file prefix, default translators).
# Usage (repo root, inside `nix develop`): spikes/ttft/scripts/compare-summary.sh [--json F] RUN...
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase2/translators}
pfx=${PREFIX:-translators}
json=""
if [ "${1:-}" = --json ]; then json=$2; shift 2; fi
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
jq -r '.id' eval/mt/vn-lines-v1.jsonl | head -100 > "$tmp/first100.txt"

rows=()
for run in "$@"; do
  f=$out/$pfx-$run.jsonl
  [ -s "$f" ] || { echo "missing $f" >&2; continue; }
  s=$($ttft summarize --input "$f" | jq -c '[.[] | select(.requests > 0)][0]')
  n=$(jq -s '[.[] | select(.kind == "line")] | length' "$f")
  full='null'; fullpp='null'
  if [ "$n" -ge 300 ]; then
    $mteval score --hyps "$f" --missing-as-empty --out-json "$tmp/full.json" > /dev/null
    full=$(jq '.chrf' "$tmp/full.json"); fullpp=$(jq '.chrf_pp' "$tmp/full.json")
  fi
  jq -c --rawfile ids "$tmp/first100.txt" '($ids | split("\n") | map(select(. != ""))) as $keep
    | select(.kind == "line" and (.id as $i | $keep | index($i)))' "$f" > "$tmp/sub.jsonl"
  # Lines of the subset that failed count as empty: give them an empty hypothesis.
  jq -c 'if .hyp == null then .hyp = "" else . end' "$tmp/sub.jsonl" > "$tmp/sub2.jsonl"
  $mteval score --hyps "$tmp/sub2.jsonl" --only-present --out-json "$tmp/sub.json" > /dev/null
  sub=$(jq '.chrf' "$tmp/sub.json"); subn=$(jq '.scored' "$tmp/sub.json")
  mx=null; mx100=null
  if [ -s "$out/$pfx-metricx-$run.json" ]; then
    mx=$(jq '.mean // null' "$out/$pfx-metricx-$run.json")
    mx100=$(jq --rawfile ids "$tmp/first100.txt" '($ids | split("\n") | map(select(. != ""))) as $keep
      | [.lines[] | select(.id as $i | $keep | index($i)) | .metricx] | if length > 0 then add / length else null end' \
      "$out/$pfx-metricx-$run.json")
  fi
  fmt=$out/$pfx-format-$run.json
  [ -s "$fmt" ] || spikes/ttft/scripts/format-check.sh "$f" > "$fmt"
  cost=$(jq -s '[.[] | .usage.cost? // 0] | add // 0' "$f")
  comp=$(jq -s '[.[] | select(.kind == "line" and .ok) | .usage.completion_tokens // empty] | if length > 0 then add / length else null end' "$f")
  reas=$(jq -s '[.[] | select(.kind == "line" and .ok) | .usage.completion_tokens_details.reasoning_tokens // empty] | if length > 0 then add / length else null end' "$f")
  load=$(grep -h -o -E 'load: [0-9]+\.[0-9]+' "$out/$pfx-run-$run.log" 2>/dev/null | awk '{print $2}' | paste -sd/ -)
  rows+=("$(jq -n -c --arg run "$run" --argjson s "$s" --argjson n "$n" --argjson full "$full" --argjson fullpp "$fullpp" \
    --argjson sub "$sub" --argjson subn "$subn" --argjson mx "$mx" --argjson mx100 "$mx100" --slurpfile fmt "$fmt" --argjson cost "$cost" \
    --argjson comp "$comp" --argjson reas "$reas" --arg load "$load" '
    def r: if . == null then null else (. * 10 | round / 10) end;
    {run: $run, model: $s.model, lines: $n, errors: $s.errors,
     ttft_p50: ($s.ttft_ms.p50 | r), ttft_p95: ($s.ttft_ms.p95 | r),
     ttft_steady_p50: ($s.ttft_ms_steady.p50 | r), ttft_steady_p95: ($s.ttft_ms_steady.p95 | r),
     total_p50: ($s.total_ms.p50 | r), total_p95: ($s.total_ms.p95 | r),
     chrf2_300: (if $full == null then null else ($full * 100 | round / 100) end),
     chrf2pp_300: (if $fullpp == null then null else ($fullpp * 100 | round / 100) end),
     chrf2_first100: ($sub * 100 | round / 100), first100_scored: $subn,
     metricx: (if $mx == null then null else ($mx * 100 | round / 100) end),
     metricx_first100: (if $mx100 == null then null else ($mx100 * 100 | round / 100) end),
     speaker_echo_raw: $fmt[0].speaker_echo_raw, speaker_echo_left: $fmt[0].speaker_echo_left,
     wrapping_quotes_raw: $fmt[0].wrapping_quotes_raw, multi_line: $fmt[0].multi_line,
     meta_commentary: $fmt[0].meta_commentary, japanese_left: $fmt[0].japanese_left,
     empty: $fmt[0].empty, too_long: $fmt[0].too_long,
     completion_tokens_mean: ($comp | r), reasoning_tokens_mean: ($reas | r),
     cost_usd: ($cost * 1e6 | round / 1e6),
     cost_per_1000_lines_usd: (if $n > 0 then ($cost / $n * 1000 * 1e4 | round / 1e4) else null end),
     load_1m: $load}')")
done
printf '%s\n' "${rows[@]}" | jq -s -r '(.[0] | keys_unsorted) as $k | ($k | @csv), (.[] | [.[$k[]]] | @csv)'
[ -n "$json" ] && printf '%s\n' "${rows[@]}" | jq -s . > "$json"
exit 0
