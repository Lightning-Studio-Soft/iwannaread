#!/usr/bin/env bash
# Check the Rust + ONNX Runtime OPUS-MT (crates/translate/src/opus_mt) against
# Hugging Face transformers on PyTorch with the original Helsinki-NLP weights:
#   1. tokenizer parity: pieces and input ids on all 300 eval lines;
#   2. greedy-decode parity: output ids, fp32 ONNX vs fp32 PyTorch.
# Usage (repo root): crates/translate/scripts/opus-mt-parity.sh
# Env: MODELS (.cache/models), OUT (docs/verification/phase1/translate)
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
models=${MODELS:-$root/.cache/models}
out=${OUT:-docs/verification/phase1/translate}
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
mkdir -p "$out"
py() {
  nix shell --impure --expr "(builtins.getFlake \"github:NixOS/nixpkgs/$rev\").legacyPackages.x86_64-linux.python3.withPackages (p: [ p.torch p.transformers p.sentencepiece p.protobuf ])" \
    -c python3 -I crates/translate/scripts/opus_mt_reference.py "$@"
}

echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
nix develop -c cargo run --quiet --release -p iwr-translate --example opus_mt_eval -- \
  --model-dir "$models/Xenova__opus-mt-ja-en" --precision fp32 --no-loop-guard \
  --tokens-out "$out/opus-mt-parity-rust-tokens.jsonl" --out "$out/opus-mt-parity-onnx-fp32.jsonl" \
  > "$out/opus-mt-parity-onnx-fp32-summary.json" 2> "$out/opus-mt-parity-onnx-fp32.log"
py reference --tokenizer "$models/Helsinki-NLP__opus-mt-ja-en" --model "$models/Helsinki-NLP__opus-mt-ja-en" \
  --lines eval/mt/vn-lines-v1.jsonl --out "$out/opus-mt-parity-pytorch.jsonl" \
  2> >(grep -v "max_new_tokens.*max_length" >&2)
py compare --reference "$out/opus-mt-parity-pytorch.jsonl" --rust-tokens "$out/opus-mt-parity-rust-tokens.jsonl" \
  --rust-out "$out/opus-mt-parity-onnx-fp32.jsonl" | tee "$out/opus-mt-parity.txt"
echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
