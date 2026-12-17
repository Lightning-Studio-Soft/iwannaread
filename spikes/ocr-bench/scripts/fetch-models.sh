#!/usr/bin/env bash
# Download every model the S2 OCR bench uses into .cache/models/, pinned to an
# exact Hugging Face revision and verified against the SHA-256 that the Hub
# reports for each LFS file. Run from the repo root:
#   nix develop -c spikes/ocr-bench/scripts/fetch-models.sh
set -euo pipefail

ROOT=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
DEST="$ROOT/.cache/models"
mkdir -p "$DEST"

# repo  revision  file  sha256 (empty = small non-LFS text file, not hash-pinned by the Hub)
MODELS=(
  # PP-OCRv6 (Apache-2.0), official PaddlePaddle ONNX exports
  "PaddlePaddle/PP-OCRv6_tiny_det_onnx 2ba1506c0380b8f0b03dd142459aac66d4421f6c inference.onnx 193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8"
  "PaddlePaddle/PP-OCRv6_tiny_det_onnx 2ba1506c0380b8f0b03dd142459aac66d4421f6c inference.yml -"
  "PaddlePaddle/PP-OCRv6_tiny_det_onnx 2ba1506c0380b8f0b03dd142459aac66d4421f6c README.md -"
  "PaddlePaddle/PP-OCRv6_tiny_rec_onnx 2612ab37152ae0a677521bae4e1e3d4fb4cf7c30 inference.onnx 9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6"
  "PaddlePaddle/PP-OCRv6_tiny_rec_onnx 2612ab37152ae0a677521bae4e1e3d4fb4cf7c30 inference.yml -"
  "PaddlePaddle/PP-OCRv6_small_det_onnx 28fe5895c24fd108c19eb3e8479f4ab385fbfc62 inference.onnx d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e"
  "PaddlePaddle/PP-OCRv6_small_det_onnx 28fe5895c24fd108c19eb3e8479f4ab385fbfc62 inference.yml -"
  "PaddlePaddle/PP-OCRv6_small_rec_onnx b8f84f0b80c529de40b4fbb3544b84fa7233a513 inference.onnx 5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"
  "PaddlePaddle/PP-OCRv6_small_rec_onnx b8f84f0b80c529de40b4fbb3544b84fa7233a513 inference.yml -"
  "PaddlePaddle/PP-OCRv6_medium_det_onnx 61323801669c338b7891481ec7bac61ce31b576a inference.onnx eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1"
  "PaddlePaddle/PP-OCRv6_medium_det_onnx 61323801669c338b7891481ec7bac61ce31b576a inference.yml -"
  "PaddlePaddle/PP-OCRv6_medium_rec_onnx 50c7eacafc52fa7bcf4194e8cd08e46f8558504b inference.onnx 9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba"
  "PaddlePaddle/PP-OCRv6_medium_rec_onnx 50c7eacafc52fa7bcf4194e8cd08e46f8558504b inference.yml -"
  # Korean recogniser (Apache-2.0); PP-OCRv6 does not cover Hangul
  "PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx 5c6f574b8e2230adf4287b33e736d71b9fabd28e inference.onnx 92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08"
  "PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx 5c6f574b8e2230adf4287b33e736d71b9fabd28e inference.yml -"
  # meikiocr models (LGPL-3.0 per the model cards; the meikiocr code is Apache-2.0)
  "rtr46/meiki.text.detect.v0 a9cffa4f60cbf72ddb87edf19c6f98a01cd042e6 meiki.text.detect.v0.1.960x544.onnx 40b6a016667745cae7d3055929ae3b8b1e7716aac795f5904cd3c2c7c3b8404b"
  "rtr46/meiki.text.detect.v0 a9cffa4f60cbf72ddb87edf19c6f98a01cd042e6 meiki.text.detect.v0.1.320x192.onnx 8cdc5daa5c13a5f93adb40ee2e53ad1a3d2f7e372584c5c665b038adeb74ae6d"
  "rtr46/meiki.text.detect.v0 a9cffa4f60cbf72ddb87edf19c6f98a01cd042e6 README.md -"
  "rtr46/meiki.txt.recognition.v0 a28cf5874dc2438ebb1c86336be26bcec51e3375 meiki.text.rec.v0.960x32.onnx 3e96bc772fbee9717e536a6353032bb944c3382dd2f6960ef4890decda43b000"
  "rtr46/meiki.txt.recognition.v0 a28cf5874dc2438ebb1c86336be26bcec51e3375 meiki.text.rec.v0.vertical.32x480.onnx 2c2a83a23bc3b7e6c63962175f507ecc6c5e85cc174f17bdec37d9bbd0bf895a"
  "rtr46/meiki.txt.recognition.v0 a28cf5874dc2438ebb1c86336be26bcec51e3375 README.md -"
  # manga-ocr (Apache-2.0): ONNX export by onnx-community of kha-white/manga-ocr-base
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 onnx/encoder_model.onnx df35f64c2400ea860c70a2d06f2a1f99892374a78c89fcf35308076557a3863f"
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 onnx/decoder_model.onnx 31ca14d6dee6b3966144e128d0481d5a91f5083cbced81fe7a9571713fa50cd4"
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 config.json -"
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 generation_config.json -"
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 preprocessor_config.json -"
  "onnx-community/manga-ocr-base-ONNX f9023406bb2f6b17df67bc4a327c56ecd20611f0 README.md -"
  # The ONNX repo ships no tokenizer files; the vocab comes from the upstream model.
  "kha-white/manga-ocr-base aa6573bd10b0d446cbf622e29c3e084914df9741 vocab.txt -"
  "kha-white/manga-ocr-base aa6573bd10b0d446cbf622e29c3e084914df9741 special_tokens_map.json -"
  "kha-white/manga-ocr-base aa6573bd10b0d446cbf622e29c3e084914df9741 tokenizer_config.json -"
  "kha-white/manga-ocr-base aa6573bd10b0d446cbf622e29c3e084914df9741 README.md -"
)

manifest="$DEST/MANIFEST.tsv"
: > "$manifest.partial"
for entry in "${MODELS[@]}"; do
  read -r repo rev file sha <<<"$entry"
  dir="$DEST/${repo//\//__}/$rev"
  out="$dir/$file"
  mkdir -p "$(dirname "$out")"
  if [[ ! -s "$out" ]]; then
    echo "fetch $repo@${rev:0:8} $file"
    curl -fsSL --retry 3 -C - -o "$out.partial" "https://huggingface.co/$repo/resolve/$rev/$file"
    mv "$out.partial" "$out"
  fi
  got=$(sha256sum "$out" | cut -d' ' -f1)
  if [[ "$sha" != "-" && "$got" != "$sha" ]]; then
    echo "SHA-256 mismatch for $repo/$file: got $got want $sha" >&2
    exit 1
  fi
  size=$(stat -c %s "$out")
  printf '%s\t%s\t%s\t%s\t%s\n' "$repo" "$rev" "$file" "$size" "$got" >> "$manifest.partial"
done
mv "$manifest.partial" "$manifest"
echo "ok: $(wc -l < "$manifest") files, manifest at $manifest"
