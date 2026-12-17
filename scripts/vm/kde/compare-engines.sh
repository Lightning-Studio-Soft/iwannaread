#!/usr/bin/env bash
# Two console.sh runs on the same screenshots, side by side: for each screen,
# every block OCR read, then each run's translation of it, and which engine
# gave it (a fallback to OPUS-MT, or no request: a glossary name, a block
# reused from the screen before, or text shown as read).
#
#   scripts/vm/kde/compare-engines.sh RUN_A RUN_B > out.tsv
#
# RUN_A and RUN_B are fetched console.sh out dirs (lines.jsonl and
# pipeline.jsonl in each). Output: tab-separated, a header row first.
set -euo pipefail
a=${1:?run A}; b=${2:?run B}

# One row per block: screen, index, source, translation, engine.
rows() {
  local run=$1
  jq -r '[(.line | split("/") | last), (.generation // "none")] | @tsv' "$run/lines.jsonl" |
    while IFS=$'\t' read -r screen gen; do
      [ "$gen" = none ] && continue
      jq -r --arg s "$screen" --argjson g "$gen" -s '
        (map(select(.event == "blocks_found" and .generation == $g)) | first | .blocks // []) as $blocks
        | (map(select(.event == "translation" and .generation == $g))) as $tr
        | range(0; $blocks | length) as $i
        | ($tr | map(select(.block == $i)) | first) as $t
        | [$s, $i, $blocks[$i].source,
           ($t.text // ""),
           (if $t == null then "no request (glossary, reused, or shown as read)"
            elif $t.fallback != null then "\($t.translator) (fallback: \($t.fallback))"
            else $t.translator end)]
        | @tsv' "$run/pipeline.jsonl"
    done
}

printf 'screen\tblock\tsource\tA\tA engine\tB\tB engine\n'
join -t $'\t' -j 1 \
  <(rows "$a" | awk -F'\t' -v OFS='\t' '{print $1 "#" $2, $3, $4, $5}' | sort -t $'\t' -k1,1) \
  <(rows "$b" | awk -F'\t' -v OFS='\t' '{print $1 "#" $2, $3, $4, $5}' | sort -t $'\t' -k1,1) |
  awk -F'\t' -v OFS='\t' '{split($1, k, "#"); print k[1], k[2], $2, $3, $4, ($5 == $2 ? "" : "[B read: " $5 "] ") $6, $7}' |
  sort -t $'\t' -k1,1 -k2,2n
