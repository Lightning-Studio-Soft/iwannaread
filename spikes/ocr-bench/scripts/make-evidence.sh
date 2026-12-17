#!/usr/bin/env bash
# Copy the benchmark summaries into docs/ and render per-engine evidence images
# (detected boxes on the crop; recognised text against ground truth) from the
# 4-nospin result files. From the repo root:
#   nix develop -c spikes/ocr-bench/scripts/make-evidence.sh .cache/bench/s2-c .cache/bench/sweep
set -euo pipefail
RUN=${1:-.cache/bench/s2-c}
SWEEP=${2:-.cache/bench/sweep}
BIN=spikes/ocr-bench/target/release/ocr-bench
DOCS=docs/verification/phase0/ocr
mkdir -p "$DOCS/engines"
"$BIN" report --results "$RUN"/*.jsonl --json "$DOCS/results.json" --md "$DOCS/results.md"
"$BIN" report --results "$SWEEP"/*.jsonl --json "$DOCS/thread-sweep.json" --md "$DOCS/thread-sweep.md"
COMMON=(ja-clean-0007 ja-ruby-0001 ja-vertical-0010)
for e in ppocr-v6-tiny ppocr-v6-small ppocr-v6-medium ppocr-v6-tinydet-smallrec ppocr-v6smalldet-korean-v5rec meiki-960x544 meiki-320x192 manga-ocr; do
  lang=en-outline-0007
  [[ $e == ppocr-v6smalldet-korean-v5rec ]] && lang=ko-clean-0001
  "$BIN" vis --data .cache/eval/ocr-synth-v1 --results "$RUN/$e-4-nospin.jsonl" --ids "${COMMON[@]}" "$lang" --out-dir "$DOCS/engines" --width 760
done
# Error cases: PP-OCR drops vertical-form punctuation; meikiocr misreads long columns.
"$BIN" vis --data .cache/eval/ocr-synth-v1 --results "$RUN/ppocr-v6-small-4-nospin.jsonl" --ids ja-vertical-0002 --out-dir "$DOCS/engines" --width 760
"$BIN" vis --data .cache/eval/ocr-synth-v1 --results "$RUN/meiki-960x544-4-nospin.jsonl" --ids ja-vertical-0017 --out-dir "$DOCS/engines" --width 760
# 256-colour PNGs keep the committed evidence small; the text stays legible.
for f in "$DOCS"/engines/*.png; do
  magick "$f" -dither None -colors 256 "PNG8:$f.tmp" && mv "$f.tmp" "$f"
done
ls -l "$DOCS"/engines | awk '{s+=$5} END {print NR-1, "images,", s, "bytes"}'
