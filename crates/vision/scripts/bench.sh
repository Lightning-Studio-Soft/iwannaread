#!/usr/bin/env bash
# Phase 1 iwr-vision benchmark and evidence (docs/phase1/vision.md).
#
#   nix develop -c crates/vision/scripts/bench.sh [OUT_DIR]
#
# Needs the S2 models (.cache/models, or IWR_MODELS_DIR) and the synthetic
# set .cache/eval/ocr-synth-v1 (or IWR_SYNTH_DIR); see docs/spikes/S2-local-ocr.md.
# With IWR_SPIKE_DIR pointing at S2's per-crop results (.cache/bench/s2-c),
# every crop's lines are compared with the spike's.
#
# Latency: one TextReader::read per crop, pinned to CPUs 0-3 (four distinct
# physical cores on the workstation), 4 ORT intra-op threads, spinning off,
# 10 warm-up calls, 3 passes. Nothing else of ours runs meanwhile.
set -euo pipefail

root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${1:-$root/.cache/bench/vision}
evidence=$root/docs/verification/phase1/vision
mkdir -p "$out" "$evidence"

find_up() { # first ancestor of $root that has $1
	local d=$root
	while [ "$d" != / ]; do
		[ -e "$d/$1" ] && { echo "$d/$1"; return; }
		d=$(dirname "$d")
	done
	return 1
}
synth=${IWR_SYNTH_DIR:-$(find_up .cache/eval/ocr-synth-v1)}
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$(find_up .cache/models)}
spike=${IWR_SPIKE_DIR:-$(find_up .cache/bench/s2-c || true)}
samples=$root/docs/verification/phase0/ocr/samples
font=${IWR_FONT_REGULAR:?run inside nix develop}
pin="taskset -c 0-3"

cargo build --release -p iwr-vision --features meiki --example ocr_bench
bench=$root/target/release/examples/ocr_bench

# 1. The fake game, rendered headlessly: its dialogue crops, the scene and
#    the change-gate trace of the typewriter test.
rm -rf "$out/stimulus"
IWR_SNAPSHOT_DIR=$out/stimulus IWR_REQUIRE_MODELS=1 \
	cargo test -p iwr-stimulus --test ocr_dialogue -- --test-threads 1

compare() { [ -n "$spike" ] && [ -f "$spike/$1" ] && echo "--compare $spike/$1" || true; }

# 2. Latency and CER. Full synthetic set: PP-OCRv6 on every bucket; the
#    Korean variant on the scripts it reads (Korean, English); meikiocr on
#    Japanese.
# shellcheck disable=SC2046
$pin "$bench" run --data "$synth" --engine ppocr-v6 --out "$out/full-ppocr-v6.jsonl" \
	$(compare ppocr-v6-tinydet-smallrec-4-nospin.jsonl)
$pin "$bench" run --data "$synth" --engine ppocr-v6-korean --out "$out/full-ppocr-v6-korean.jsonl" \
	--bucket ko-clean --bucket en-clean --bucket en-outline
# shellcheck disable=SC2046
$pin "$bench" run --data "$synth" --engine meikiocr --out "$out/full-meikiocr.jsonl" \
	--bucket ja-clean --bucket ja-outline --bucket ja-ruby --bucket ja-pixel \
	--bucket ja-vertical --bucket ja-typewriter $(compare meiki-960x544-4-nospin.jsonl)
# The committed S2 samples and the fake game's dialogue, per crop.
$pin "$bench" run --data "$samples" --engine ppocr-v6 --out "$evidence/samples-ppocr-v6.jsonl"
$pin "$bench" run --data "$samples" --engine ppocr-v6-korean --out "$evidence/samples-ppocr-v6-korean.jsonl" \
	--bucket ko-clean
$pin "$bench" run --data "$out/stimulus/stimulus-set" --engine ppocr-v6 --out "$evidence/stimulus-ppocr-v6.jsonl"

"$bench" report --json "$evidence/results.json" --md "$evidence/results.md" \
	"$out/full-ppocr-v6.jsonl" "$out/full-ppocr-v6-korean.jsonl" "$out/full-meikiocr.jsonl"
"$bench" filters "$out/full-ppocr-v6.jsonl" "$out/full-meikiocr.jsonl" >"$evidence/furigana-filters.md"

# 3. Evidence images: detected boxes (green; furigana orange) and the
#    recognised lines against the ground truth.
rm -f "$evidence"/[0-9][0-9]-vision-*.png
vis() { "$bench" vis --font "$font" --out-dir "$evidence" --prefix vision "$@"; }
vis --data "$out/stimulus/stimulus-set" --results "$evidence/stimulus-ppocr-v6.jsonl" --start 1 \
	stimulus-dialogue-scale1 stimulus-dialogue-scale2
vis --data "$synth" --results "$out/full-ppocr-v6.jsonl" --start 3 \
	ja-clean-0007 ja-ruby-0001 ja-ruby-0005 ja-outline-0030 ja-typewriter-0000 ja-vertical-0010 en-outline-0007
vis --data "$synth" --results "$out/full-ppocr-v6-korean.jsonl" --start 10 ko-clean-0001
vis --data "$synth" --results "$out/full-meikiocr.jsonl" --start 11 ja-ruby-0001 ja-pixel-0000
for f in "$evidence"/[0-9][0-9]-vision-*.png; do
	magick "$f" -colors 256 "PNG8:$f"
done
cp "$out/stimulus/stimulus-scale1-"*.png "$evidence/00-vision-stimulus-scene.png"
magick "$evidence/00-vision-stimulus-scene.png" -colors 256 "PNG8:$evidence/00-vision-stimulus-scene.png"
cp "$out/stimulus/typewriter/gate-trace.jsonl" "$evidence/stimulus-gate-trace.jsonl"
cat /proc/loadavg
