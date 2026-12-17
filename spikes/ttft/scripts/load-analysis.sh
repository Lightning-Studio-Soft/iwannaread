#!/usr/bin/env bash
# Relate local TTFT to machine load: joins each line's start second with the
# 1 Hz sampler (gpu-sampling.csv) and prints TTFT percentiles per 1-minute
# load-average bucket. The workstation is shared, so other sessions' CPU load
# is a confounder for local latency.
# Usage (repo root): spikes/ttft/scripts/load-analysis.sh [RUN.jsonl ...] > OUT.txt
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
d=docs/verification/phase0/ttft
runs=("$@")
[ ${#runs[@]} -gt 0 ] || runs=("$d/local-warm.jsonl" "$d/local-cold.jsonl")
samples=$d/gpu-sampling.csv

echo "# TTFT by 1-minute load average (machine has 32 hardware threads)"
echo "# sampler: $samples ($(($(wc -l < "$samples") - 1)) samples)"
for run in "${runs[@]}"; do
  for subset in all steady; do
    [ "$subset" = steady ] && [[ "$run" != *warm* ]] && continue
    # steady = warm lines with turns already cached and no batch drop
    filter='select(.kind == "line" and .ok)'
    [ "$subset" = steady ] && filter="$filter | select(.window_dropped == false and .turns_in_window > 0)"
    nix develop -c jq -r "$filter | [(.started_unix_ms / 1000 | floor), .ttft_ms] | @tsv" "$run" 2>/dev/null \
      | awk -F'\t' -v samples="$samples" -v run="$(basename "$run")" -v subset="$subset" '
        BEGIN {
          FS = "\t"
          while ((getline line < samples) > 0) {
            split(line, f, ","); split(f[1], s, "."); if (s[1] ~ /^[0-9]+$/) { load[s[1]] = f[4]; busy[s[1]] = f[2] }
          }
        }
        ($1 in load) {
          l = load[$1] + 0
          b = (l < 24) ? "0-24" : (l < 32) ? "24-32" : (l < 40) ? "32-40" : "40+"
          n[b]++; v[b, n[b]] = $2 + 0
        }
        function pct(b, p,   i, j, t, r, a) {
          for (i = 2; i <= n[b]; i++) { t = v[b, i]; j = i - 1
            while (j >= 1 && v[b, j] > t) { v[b, j + 1] = v[b, j]; j-- } v[b, j + 1] = t }
          r = p / 100 * (n[b] - 1); a = int(r)
          return (a + 1 < n[b]) ? v[b, a + 1] + (v[b, a + 2] - v[b, a + 1]) * (r - a) : v[b, a + 1]
        }
        END {
          split("0-24 24-32 32-40 40+", order, " ")
          for (k = 1; k <= 4; k++) { b = order[k]
            if (n[b] > 0) printf "%-18s %-6s load %-6s n=%3d  p50=%5.0f ms  p95=%5.0f ms\n", run, subset, b, n[b], pct(b, 50), pct(b, 95)
          }
        }'
  done
done
