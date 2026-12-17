#!/usr/bin/env bash
# Score a hypotheses JSONL with MetricX-24 hybrid large on CPU.
# Usage (repo root): tools/mt-eval/metricx/run-metricx.sh HYPS.jsonl OUT.json [extra args]
# Needs the model and tokenizer in .cache/models (see tools/mt-eval/README.md).
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
models=.cache/models
nix shell --impure --expr "(builtins.getFlake \"github:NixOS/nixpkgs/$rev\").legacyPackages.x86_64-linux.python3.withPackages (p: [ p.torch p.transformers p.sentencepiece p.protobuf ])" \
  -c python3 -I tools/mt-eval/metricx/metricx24.py \
  --model "$models/google__metricx-24-hybrid-large-v2p6" \
  --tokenizer "$models/google__mt5-large" \
  --refs eval/mt/vn-lines-v1.jsonl --hyps "$1" --out "$2" "${@:3}"
