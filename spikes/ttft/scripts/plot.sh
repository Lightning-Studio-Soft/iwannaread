#!/usr/bin/env bash
# TTFT distribution chart (empirical CDF, log-x) for the local warm and cold runs.
# Usage (repo root): spikes/ttft/scripts/plot.sh [WARM.jsonl] [COLD.jsonl] [OUT.png]
# Colours: categorical slots 1-2 of the dataviz reference palette (blue, orange),
# validated with its validate_palette.js on the light surface #fcfcfb.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
d=docs/verification/phase0/ttft
warm=${1:-$d/local-warm.jsonl}
cold=${2:-$d/local-cold.jsonl}
png=${3:-$d/ttft-local-ecdf.png}
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

ecdf() { # jsonl -> "ttft_ms share" rows, sorted
  nix develop -c jq -r 'select(.kind == "line" and .ok) | .ttft_ms' "$1" | sort -g \
    | awk '{v[NR]=$1} END {for (i = 1; i <= NR; i++) printf "%s %.6f\n", v[i], i / NR}'
}
pct() { # file p -> numpy-linear percentile of column 1
  awk -v p="$2" '{v[NR]=$1} END {r = p / 100 * (NR - 1); lo = int(r); hi = (lo < r) ? lo + 1 : lo;
    printf "%.0f", v[lo + 1] + (v[hi + 1] - v[lo + 1]) * (r - lo)}' "$1"
}
ecdf "$warm" > "$tmp/warm.dat"
ecdf "$cold" > "$tmp/cold.dat"
nw=$(wc -l < "$tmp/warm.dat"); nc=$(wc -l < "$tmp/cold.dat")
w50=$(pct "$tmp/warm.dat" 50); w95=$(pct "$tmp/warm.dat" 95)
c50=0; c95=0
if [ "$nc" -gt 0 ]; then c50=$(pct "$tmp/cold.dat" 50); c95=$(pct "$tmp/cold.dat" 95); fi

nix shell "github:NixOS/nixpkgs/$rev#gnuplot" -c gnuplot <<EOF
set terminal pngcairo noenhanced size 1100,680 font "sans,12" background rgb "#fcfcfb"
set output "$png"
set label 10 "Time to first token per line: llama.cpp Vulkan, Sugoi-14B-Ultra Q4_K_M, Radeon 8060S" at screen 0.5, screen 0.955 center tc rgb "#0b0b0b" font "sans,14"
set border 3 lc rgb "#8a8984"
set tics nomirror tc rgb "#52514e"
set grid xtics ytics lc rgb "#e6e5e0" lw 1 dt 1
set logscale x 10
set xrange [80:8000]
set xtics ("100 ms" 100, "200" 200, "500" 500, "1 s" 1000, "2 s" 2000, "5 s" 5000)
set yrange [0:1.02]
set ytics ("0%%" 0, "25%%" 0.25, "50%% (p50)" 0.5, "75%%" 0.75, "95%% (p95)" 0.95, "100%%" 1)
set xlabel "Time to first token (log scale)" tc rgb "#52514e"
set ylabel "Share of lines at or below" tc rgb "#52514e"
set tmargin 6.5
set key at screen 0.5, screen 0.92 center top horizontal reverse Left samplen 2 width 2 tc rgb "#0b0b0b" nobox maxrows 2
set arrow 1 from 1000, graph 0 to 1000, graph 1 nohead lc rgb "#52514e" lw 1.5 dt 2
set label 1 "pass threshold (warm): 1 s" at 970, 0.04 right tc rgb "#52514e"
set label 2 "warm" at $w50, 0.5 right offset -1,0 tc rgb "#2a78d6" font "sans,13"
if ($nc > 0) set label 3 "cold" at $c50, 0.5 left offset 1,0 tc rgb "#eb6834" font "sans,13"
set style line 1 lc rgb "#2a78d6" lw 2.5
set style line 2 lc rgb "#eb6834" lw 2.5
plot "$tmp/warm.dat" using 1:2 with steps ls 1 title sprintf("warm: prefix cache reused, n = %d, p50 %s ms, p95 %s ms", $nw, "$w50", "$w95"), \
     "$tmp/cold.dat" using 1:2 with steps ls 2 title sprintf("cold: nothing cached, n = %d, p50 %s ms, p95 %s ms", $nc, "$c50", "$c95")
EOF
echo "wrote $png (warm n=$nw p50=$w50 p95=$w95; cold n=$nc p50=$c50 p95=$c95)"
