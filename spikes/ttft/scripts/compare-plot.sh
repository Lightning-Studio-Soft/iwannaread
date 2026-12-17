#!/usr/bin/env bash
# Translator comparison chart (docs/phase2/translators.md): one row per
# candidate, best chrF2 at the top; on each row the warm time to first token
# (log x): a filled marker at the measured p50 with a whisker to p95, and for
# local models an open circle at the RTX 3080 Ti estimate (compare-estimate.sh,
# not measured).
# Usage (repo root, inside `nix develop`):
#   spikes/ttft/scripts/compare-plot.sh SUMMARY.json ESTIMATE.csv OUT.png RUN...
# SUMMARY.json comes from compare-summary.sh --json and must hold every RUN
# (300-line runs); ESTIMATE.csv from compare-estimate.sh (local runs only).
# Colours: categorical slots 1-2 of the dataviz reference palette (blue local,
# orange cloud), validated with its validate_palette.js on the light surface
# #fcfcfb; marker shapes repeat the encoding.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
summary=$1 estimate=$2 png=$3
shift 3
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
label() { # run name -> display name
  sed -E -e 's/^(local|or)-//; s/-product.*$//' \
      -e 's/^sugoi-14b-ultra$/Sugoi-14B-Ultra/; s/^hy-mt2-7b$/Hy-MT2-7B/; s/^qwen35-9b$/Qwen3.5-9B/' \
      -e 's/^gemma4-12b$/Gemma 4 12B/; s/^shisa21-14b$/Shisa v2.1 14B/; s/^haiku55$/Claude Haiku 5.5/' \
      -e 's/^gptoss120b-groq$/gpt-oss-120b (Groq)/; s/^gemini31-flash-lite$/Gemini 3.1 Flash-Lite/'
}
for run in "$@"; do
  jq -r --arg r "$run" '.[] | select(.run == $r) | [.run, .chrf2_300, .ttft_p50, .ttft_p95] | @tsv' "$summary"
done | sort -t$'\t' -k2,2gr > "$tmp/rows.tsv"
n=$(wc -l < "$tmp/rows.tsv")
i=0
while IFS=$'\t' read -r run chrf p50 p95; do
  y=$((n - i)); i=$((i + 1))
  name="$(echo "$run" | label)   chrF2 $(printf '%.1f' "$chrf")"
  kind=cloud; [[ $run == local-* ]] && kind=local
  printf '%s\t%s\t%s\t"%s"\n' "$y" "$p50" "$p95" "$name" >> "$tmp/$kind.dat"
  est=$(tr -d '"' < "$estimate" | awk -F, -v r="$run" '$1 == r { print $10 }')
  if [ -n "$est" ]; then
    printf '%s\t%s\n' "$y" "$est" >> "$tmp/est.dat"
  fi
done < "$tmp/rows.tsv"
ytics=$(awk -F'\t' '{ printf "%s%s %s", (NR > 1 ? ", " : ""), $4, $1 }' "$tmp"/local.dat "$tmp"/cloud.dat)

nix shell "github:NixOS/nixpkgs/$rev#gnuplot" -c gnuplot <<EOF
set terminal pngcairo noenhanced size 1100,620 font "sans,12" background rgb "#fcfcfb"
set output "$png"
set label 10 "Warm time to first token per line, JA->EN visual-novel lines (product prompt, 300 lines)" at screen 0.5, screen 0.955 center tc rgb "#0b0b0b" font "sans,14"
set border 1 lc rgb "#8a8984"
set xtics nomirror tc rgb "#52514e"
set ytics nomirror tc rgb "#0b0b0b" ($ytics)
set grid xtics lc rgb "#e6e5e0" lw 1 dt 1
set logscale x 10
set xrange [15:3000]
set yrange [0.4:$n.6]
set xtics ("20 ms" 20, "50" 50, "100" 100, "200" 200, "500" 500, "1 s" 1000, "2 s" 2000)
set xlabel "Time to first token, log scale\nFilled: measured p50 (whisker: p95). Open: RTX 3080 Ti estimate, not measured" tc rgb "#52514e"
set lmargin 36
set tmargin 5.5
set key at screen 0.62, screen 0.905 center top horizontal Left reverse samplen 1 width 2 tc rgb "#0b0b0b" nobox
set style line 1 lc rgb "#2a78d6" pt 7 ps 1.5
set style line 2 lc rgb "#eb6834" pt 13 ps 1.8
set style line 3 lc rgb "#2a78d6" pt 6 ps 1.5 lw 2
set style line 4 lc rgb "#2a78d6" lw 1.5
set style line 5 lc rgb "#eb6834" lw 1.5
plot "$tmp/local.dat" using 2:1:2:3:1:1 with xyerrorbars ls 4 pt -1 notitle, \
     "$tmp/cloud.dat" using 2:1:2:3:1:1 with xyerrorbars ls 5 pt -1 notitle, \
     "$tmp/local.dat" using 2:1 with points ls 1 title "local, Radeon 8060S iGPU (llama.cpp Vulkan)", \
     "$tmp/cloud.dat" using 2:1 with points ls 2 title "cloud, OpenRouter from this workstation", \
     "$tmp/est.dat" using 2:1 with points ls 3 title "local, RTX 3080 Ti estimate"
EOF
echo "wrote $png"
