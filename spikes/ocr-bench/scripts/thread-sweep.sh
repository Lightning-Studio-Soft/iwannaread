#!/usr/bin/env bash
# Sweep ONNX Runtime intra-op threads and spin-waiting for the 4-CPU laptop
# proxy (process pinned to CPUs 0-3, rayon capped at 4) on a 120-crop subset.
# From the repo root:
#   nix develop -c spikes/ocr-bench/scripts/thread-sweep.sh .cache/bench/sweep
set -euo pipefail
OUT=${1:-.cache/bench/sweep}
BIN=spikes/ocr-bench/target/release/ocr-bench
SUBSET=(--bucket ja-clean --bucket ja-ruby --bucket ja-vertical --passes 2 --warmup 5)
mkdir -p "$OUT"
pinned() { RAYON_NUM_THREADS=4 taskset -c 0-3 "$BIN" run "${SUBSET[@]}" "$@"; }
for e in ppocr-v6-tiny ppocr-v6-small meiki-960x544; do
  pinned --engine "$e" --threads 1 --out "$OUT/$e-pin-t1.jsonl"
  pinned --engine "$e" --threads 2 --spin off --out "$OUT/$e-pin-t2-nospin.jsonl"
  pinned --engine "$e" --threads 4 --out "$OUT/$e-pin-t4.jsonl"
  pinned --engine "$e" --threads 4 --spin off --out "$OUT/$e-pin-t4-nospin.jsonl"
done
# Unpinned references (the whole 32-thread machine).
"$BIN" run "${SUBSET[@]}" --engine ppocr-v6-tiny --threads 4 --out "$OUT/ppocr-v6-tiny-free-t4.jsonl"
"$BIN" run "${SUBSET[@]}" --engine ppocr-v6-tiny --threads default --out "$OUT/ppocr-v6-tiny-free-default.jsonl"
