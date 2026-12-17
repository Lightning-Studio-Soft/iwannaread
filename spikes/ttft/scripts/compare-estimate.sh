#!/usr/bin/env bash
# ESTIMATE (not a measurement) of warm per-line latency on an RTX 3080 Ti for
# local runs measured here on the Radeon 8060S (docs/phase2/translators.md).
#
# Per run it takes, over the steady warm lines (block D neither empty nor just
# cut), the medians of llama.cpp's own timings: prompt_ms (the new tokens of
# the line), the time per generated token (predicted_ms / predicted_n) and the
# answer length, plus the overhead (ttft_ms - prompt_ms: HTTP, sampling, streaming;
# llama.cpp samples the first answer token from the prompt batch itself).
# It divides the GPU parts by a speed-up R, keeps the overhead as it is, and
# prints CSV for R_PP/R_TG (central) and R_LO (pessimistic, both parts):
#   est TTFT  = overhead + prompt_ms / R_PP
#   est total = est TTFT + (answer tokens - 1) * token_ms / R_TG
# Defaults come from public llama-bench numbers for llama 7B Q4_0 (llama.cpp
# discussions 15013 and 10879): RTX 3080/3090 with CUDA pp512 about 5,000-5,600
# and tg128 140-162 tok/s; "Ryzen AI Max+ 300" with Vulkan pp512 1,487-1,704 and
# tg128 51.8-54.4 tok/s. So R_PP = 3.3 and R_TG = 2.9; R_LO = 2.5 covers a
# 3080 Ti that does worse than its neighbours on these models.
# Usage (repo root, inside `nix develop`): spikes/ttft/scripts/compare-estimate.sh RUN...
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase2/translators}
rpp=${R_PP:-3.3} rtg=${R_TG:-2.9} rlo=${R_LO:-2.5}
echo "run,steady_lines,here_ttft_p50_ms,here_total_p50_ms,prompt_tokens_p50,prompt_ms_p50,token_ms_p50,answer_tokens_p50,overhead_ms_p50,est_ttft_ms,est_total_ms,est_ttft_ms_pessimistic,est_total_ms_pessimistic"
for run in "$@"; do
  jq -s -r --arg run "$run" --argjson rpp "$rpp" --argjson rtg "$rtg" --argjson rlo "$rlo" '
    def med: sort | if length == 0 then null elif length % 2 == 1 then .[length / 2 | floor]
             else (.[length / 2 - 1] + .[length / 2]) / 2 end;
    def r: . * 10 | round / 10;
    [.[] | select(.kind == "line" and .ok and .window_dropped != true and .turns_in_window > 0
                  and .server_timings.predicted_n > 0)] as $s
    | ($s | map(.ttft_ms) | med) as $ttft
    | ($s | map(.total_ms) | med) as $total
    | ($s | map(.server_timings.prompt_n) | med) as $pn
    | ($s | map(.server_timings.prompt_ms) | med) as $pms
    | ($s | map(.server_timings.predicted_ms / .server_timings.predicted_n) | med) as $tok
    | ($s | map(.server_timings.predicted_n) | med) as $n
    | ($s | map(.ttft_ms - .server_timings.prompt_ms) | med) as $ovh
    | ($ovh + $pms / $rpp) as $et
    | ($et + ($n - 1) * $tok / $rtg) as $etot
    | ($ovh + $pms / $rlo) as $etl
    | ($etl + ($n - 1) * $tok / $rlo) as $etotl
    | [$run, ($s | length), ($ttft | r), ($total | r), $pn, ($pms | r), ($tok | r), $n, ($ovh | r),
       ($et | r), ($etot | r), ($etl | r), ($etotl | r)] | @csv' "$out/translators-$run.jsonl"
done
