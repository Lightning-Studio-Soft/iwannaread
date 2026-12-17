#!/usr/bin/env bash
# Summarise a run of `cargo run -p iwr-pipeline --example replay -- … --out OUT`:
# reads, relayouts, translation requests, mirror pictures, and how far each
# drawn text moves between relayouts. Prints one JSON object.
#
#   scripts/replay/summary.sh OUT
set -euo pipefail
out=$1
jq -n --slurpfile p <(jq -c . "$out.pipeline.jsonl") --slurpfile o <(jq -c . "$out.overlay.jsonl") '
  def ev($k): [$p[] | select(.event == $k)];
  def cmds($k): [$o[] | select(.command.cmd? == $k or (.command | type == "object" and has($k)))];
  # Every drawn block, keyed by its text: the distinct rects it was drawn at.
  ([$o[] | .command | select(type == "object") | (.blocks? // empty)] | flatten) as $drawn
  | ($drawn | group_by(.source) | map({
        text: .[0].source,
        layouts: length,
        places: ([.[].rect | map_values(round)] | unique | length),
        max_shift_px: ([.[].rect.x] | (max - min) | round)
      })) as $per_text
  | {
      seconds: ((([$o[].t_ms] | max) // 0) / 1000 | round),
      reads: (ev("ocr") | length),
      reads_changed: (ev("ocr") | map(select(.changed)) | length),
      ocr_ms_median: (ev("ocr") | map(.elapsed_ms) | sort | if length > 0 then .[length / 2 | floor] | round else null end),
      relayouts: (ev("blocks_sent") | length),
      unchanged_reads: (ev("blocks_unchanged") | length),
      # Requests sent to the translator, and those a newer read cancelled
      # (each one billed by an online engine up to where it was cut off).
      requests_started: (ev("blocks_sent") | map(.to_translate // 0) | add // 0),
      requests_cancelled: (ev("superseded") | length),
      translations_finished: (ev("translation") | length),
      distinct_texts_translated: (ev("translation") | map(.text) | unique | length),
      mirror_stills: ([$o[] | select(.frame)] | length),
      mirror_live: ([$o[] | select(.live)] | length),
      texts_drawn: ($per_text | length),
      texts_drawn_in_more_than_one_place: ($per_text | map(select(.places > 1)) | length),
      worst_moves: ($per_text | map(select(.places > 1)) | sort_by(-.places) | .[0:5])
    }'
