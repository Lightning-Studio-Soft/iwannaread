#!/usr/bin/env bash
# Generate the synthetic OCR set the CER gates are measured on (ocr-synth-v1:
# 9 buckets x 40 crops, seed 20261008) and check it renders reproducibly.
# Fonts are OFL-1.1/Apache-2.0 (tools/synth-ocr/scripts/fetch-fonts.sh, which
# runs only when .cache/fonts has no MANIFEST.tsv). Run from the repo root in
# the dev shell:
#   nix develop -c scripts/eval/ocr-set.sh [OUT]   # default .cache/eval/ocr-synth-v1
# Then: IWR_REQUIRE_MODELS=1 IWR_REQUIRE_OCR_SET=1 cargo test --release -p iwr-vision --test cer_gates
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
out=${1:-.cache/eval/ocr-synth-v1}
[ -s .cache/fonts/MANIFEST.tsv ] || tools/synth-ocr/scripts/fetch-fonts.sh
cargo build --quiet --release --manifest-path tools/synth-ocr/Cargo.toml
bin=tools/synth-ocr/target/release/synth-ocr
if [ ! -s "$out/labels.jsonl" ]; then
  "$bin" --fonts .cache/fonts generate --out "$out" --per-bucket 40 --seed 20261008
fi
"$bin" --fonts .cache/fonts verify --dir "$out"
echo "ocr set: $out ($(wc -l < "$out/labels.jsonl") crops, labels sha256 $(sha256sum "$out/labels.jsonl" | cut -c1-16))"
