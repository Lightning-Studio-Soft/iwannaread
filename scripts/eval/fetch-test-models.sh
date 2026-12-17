#!/usr/bin/env bash
# Download the models the OCR tests read into the test layout
# (`<dir>/<owner>__<repo>/<revision>/<file>`, as .cache/models), pinned to a
# commit and checked against the size and SHA-256 in scripts/canary/dev-models.tsv.
#   scripts/eval/fetch-test-models.sh [DIR] [REPO...]
# Default DIR .cache/models; default repos: the shipped OCR (PP-OCRv6 tiny
# detector, small recogniser, Korean recogniser), about 36 MB. Files already
# present with the right hash are kept. Public Hugging Face files, no token.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
dir=${1:-$root/.cache/models}; shift || true
repos=("$@")
[ ${#repos[@]} -gt 0 ] || repos=(PaddlePaddle/PP-OCRv6_tiny_det_onnx PaddlePaddle/PP-OCRv6_small_rec_onnx PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx)
n=0
for repo in "${repos[@]}"; do
  while IFS=$'\t' read -r r rev file size sha; do
    [ "$r" = "$repo" ] || continue
    dest="$dir/${repo//\//__}/$rev/$file"
    if [ -f "$dest" ] && [ "$(sha256sum "$dest" | cut -d' ' -f1)" = "$sha" ]; then n=$((n + 1)); continue; fi
    mkdir -p "$(dirname "$dest")"
    curl -fsSL --retry 3 --retry-delay 2 -o "$dest.partial" "https://huggingface.co/$repo/resolve/$rev/$file"
    got=$(sha256sum "$dest.partial" | cut -d' ' -f1)
    [ "$got" = "$sha" ] && [ "$(stat -c %s "$dest.partial")" = "$size" ] \
      || { echo "$repo/$file: sha256 $got, want $sha" >&2; rm -f "$dest.partial"; exit 1; }
    mv "$dest.partial" "$dest"
    n=$((n + 1))
  done < <(grep -v '^#' "$root/scripts/canary/dev-models.tsv")
done
[ "$n" -gt 0 ] || { echo "no files for ${repos[*]} in scripts/canary/dev-models.tsv" >&2; exit 1; }
echo "$n model files verified in $dir"
