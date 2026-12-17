#!/usr/bin/env bash
# OCR speed on the GPU: frame_bench linked against ONNX Runtime's WebGPU build,
# the same library the Flatpak ships (packaging/flatpak/onnxruntime-webgpu.yml,
# whose URL and sha256 are used here). Report: docs/phase2/ocr-gpu.md.
# Usage (repo root, inside `nix develop`):
#   crates/vision/scripts/webgpu-bench.sh FRAMES_DIR OUT.jsonl [frame_bench args, e.g. --gpu --passes 1 --warmup 3 --limit 40]
# The wheel is fetched once into .cache/webgpu-ort; only its C library is used.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
dir=${1:?FRAMES_DIR}; out=${2:?OUT.jsonl}; shift 2
manifest=packaging/flatpak/onnxruntime-webgpu.yml
url=$(sed -n 's/^ *url: //p' "$manifest"); sha=$(sed -n 's/^ *sha256: //p' "$manifest")
lib=$root/.cache/webgpu-ort/lib; whl=$root/.cache/webgpu-ort/wheel/ort-webgpu.whl
if [ ! -f "$lib/libonnxruntime.so.1.27.0" ]; then
  mkdir -p "$(dirname "$whl")" "$lib"
  [ -f "$whl" ] || curl -sSfL -o "$whl" "$url"
  echo "$sha  $whl" | sha256sum -c --quiet
  unzip -q -o -j "$whl" onnxruntime/capi/libonnxruntime.so.1.27.0 onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt -d "$lib"
  ln -sf libonnxruntime.so.1.27.0 "$lib/libonnxruntime.so.1"
  ln -sf libonnxruntime.so.1 "$lib/libonnxruntime.so"
fi
# Link against 1.27.0 itself: nixpkgs' 1.27.1 versions its symbols VERS_1.27.1,
# which a 1.27.0 library cannot satisfy at run time.
ORT_LIB_LOCATION=$lib ORT_PREFER_DYNAMIC_LINK=1 \
  cargo build -q --release -p iwr-vision --example frame_bench --target-dir target/webgpu
# The wheel's library needs libstdc++, which the dev shell does not put on the path.
cxx=$(nix build --inputs-from . nixpkgs#stdenv.cc.cc.lib --no-link --print-out-paths)/lib
LD_LIBRARY_PATH=$lib:$cxx:${LD_LIBRARY_PATH:-} \
  target/webgpu/release/examples/frame_bench "$dir" --out "$out" "$@"
