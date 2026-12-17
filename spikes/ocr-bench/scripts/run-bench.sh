#!/usr/bin/env bash
# Run every engine over ocr-synth-v1 in three thread configurations, then aggregate:
#   default   ONNX Runtime defaults (one intra-op thread per physical core,
#             spin-waiting on), default rayon pool, no pinning;
#   4         4 intra-op threads, spin-waiting on, RAYON_NUM_THREADS=4, process
#             pinned to CPUs 0-3 (4 physical cores) as a 4-core laptop proxy;
#   4-nospin  as 4, with session.intra_op.allow_spinning=0 (the configuration
#             thread-sweep.sh found best when pinned).
# Each run makes several timed passes; the report shows the first pass and the
# per-crop minimum over passes.
# From the repo root:
#   nix develop -c bash -c 'cd spikes/ocr-bench && cargo build --release'
#   nix develop -c spikes/ocr-bench/scripts/run-bench.sh .cache/bench/s2-c
set -euo pipefail
OUT=${1:-.cache/bench/s2}
BIN=spikes/ocr-bench/target/release/ocr-bench
mkdir -p "$OUT"
ENGINES=(
  ppocr-v6-tiny
  ppocr-v6-small
  ppocr-v6-medium
  ppocr-v6-tinydet-smallrec
  ppocr-v6smalldet-korean-v5rec
  meiki-960x544
  meiki-320x192
  manga-ocr
)
# manga-ocr is slow (no KV cache), so it gets one pass fewer.
passes() { local n=$1; if [[ $2 == manga-ocr ]]; then echo $((n > 1 ? n - 1 : 1)); else echo "$n"; fi; }
pinned() { RAYON_NUM_THREADS=4 taskset -c 0-3 "$BIN" run "$@"; }
for e in "${ENGINES[@]}"; do
  pinned --engine "$e" --threads 4 --spin off --passes "$(passes 3 "$e")" --out "$OUT/$e-4-nospin.jsonl"
done
for e in "${ENGINES[@]}"; do
  pinned --engine "$e" --threads 4 --passes "$(passes 2 "$e")" --out "$OUT/$e-4.jsonl"
done
for e in "${ENGINES[@]}"; do
  "$BIN" run --engine "$e" --threads default --passes "$(passes 2 "$e")" --out "$OUT/$e-default.jsonl"
done
"$BIN" report --results "$OUT"/*.jsonl --json "$OUT/results.json" --md "$OUT/results.md"
