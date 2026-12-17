#!/usr/bin/env bash
# Runs real iwannaread models through the source-built libonnxruntime and the
# upstream prebuilt one, with the same ort-compare binary and the Platform
# runtime's own loader and libraries, and compares outputs and latency.
#
#   bash packaging/flatpak/ort-source/compare.sh
#
# Needs: build-test.sh's build dir, ort-compare compiled in the SDK (see
# README.md), the upstream onnxruntime-linux-x64-1.27.1.tgz unpacked, and the
# models in .cache/models. Environment (defaults in brackets):
#   ORT_OUT       [<repo>/.cache/ort-source]
#   ORT_UPSTREAM  unpacked upstream release [$ORT_OUT/upstream/onnxruntime-linux-x64-1.27.1]
#   IWR_MODELS    [<main checkout>/.cache/models]
#   FLATPAK_USER_DIR  installation holding org.freedesktop.Platform//26.08
set -uo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out=${ORT_OUT:-$repo/.cache/ort-source}
up=${ORT_UPSTREAM:-$out/upstream/onnxruntime-linux-x64-1.27.1}
main=$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir 2>/dev/null | sed 's|/.git$||')
models=${IWR_MODELS:-${main:-$repo}/.cache/models}
fpdir=${FLATPAK_USER_DIR:-$repo/.cache/packaging/flatpak-build-user}
plat="$fpdir/runtime/org.freedesktop.Platform/x86_64/26.08/active/files/lib/x86_64-linux-gnu"
tool="$out/tools/ort-compare"
src_lib="$out/build-dir/files/lib"
res="$out/compare"
mkdir -p "$res"

run() { # LIBDIR MODEL ITERS OUT SHAPES...
  local lib=$1 model=$2 iters=$3 dump=$4
  shift 4
  taskset -c 0-3 "$plat/ld-linux-x86-64.so.2" --inhibit-cache --library-path "$lib:$plat" \
    "$tool" run "$model" "$iters" 4 "$dump" "$@"
}

compare() { # NAME MODEL ITERS SHAPES...
  local name=$1 model=$2 iters=$3
  shift 3
  echo "== $name ($(basename "$(dirname "$model")")/$(basename "$model"), $*)"
  echo "loadavg $(cat /proc/loadavg)"
  # Interleave the two builds so a change in machine load hits both.
  for round in 1 2; do
    echo "-- round $round source:   $(run "$src_lib" "$model" "$iters" "$res/$name.source.bin" "$@" | tail -1)"
    echo "-- round $round upstream: $(run "$up/lib" "$model" "$iters" "$res/$name.upstream.bin" "$@" | tail -1)"
  done
  "$plat/ld-linux-x86-64.so.2" --inhibit-cache --library-path "$src_lib:$plat" \
    "$tool" diff "$res/$name.source.bin" "$res/$name.upstream.bin"
  echo
}

{
  echo "date $(date -Is)"
  echo "cpu $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2-)"
  echo "taskset -c 0-3, intra-op threads 4, spinning off"
  compare det-small "$(ls "$models"/PaddlePaddle__PP-OCRv6_small_det_onnx/*/inference.onnx)" 20 x=1,3,640,640
  compare det-medium "$(ls "$models"/PaddlePaddle__PP-OCRv6_medium_det_onnx/*/inference.onnx)" 10 x=1,3,640,640
  compare rec-small "$(ls "$models"/PaddlePaddle__PP-OCRv6_small_rec_onnx/*/inference.onnx)" 50 x=1,3,48,320
  compare opus-enc-int8 "$models/Xenova__opus-mt-ja-en/onnx/encoder_model_quantized.onnx" 50 input_ids=1,32 attention_mask=1,32
  compare opus-enc-fp32 "$models/Xenova__opus-mt-ja-en/onnx/encoder_model.onnx" 50 input_ids=1,32 attention_mask=1,32
} 2>&1 | tee "$res/compare.txt"
