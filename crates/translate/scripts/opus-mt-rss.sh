#!/usr/bin/env bash
# Peak resident memory and latency of the OPUS-MT tier 0 (model load plus 50
# lines), int8 vs fp32, ONNX Runtime prepacking on and off, with GNU time,
# pinned to CPUs 0-3. Usage (repo root): crates/translate/scripts/opus-mt-rss.sh
# Env: MODELS (.cache/models), OUT (docs/verification/phase1/translate)
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
models=${MODELS:-$root/.cache/models}
out=${OUT:-docs/verification/phase1/translate}
gnutime=$(nix build --no-link --print-out-paths --inputs-from . nixpkgs#time)/bin/time
nix develop -c cargo build --quiet --release -p iwr-translate --example opus_mt_eval
{
  for p in int8 fp32; do
    for prepack in on off; do
      flag=()
      [ "$prepack" = off ] && flag=(--no-prepack)
      echo "== $p, prepacking $prepack ($(date -Iseconds), load $(cut -d' ' -f1-3 /proc/loadavg))"
      nix develop -c "$gnutime" -f "max_rss_kb=%M wall_s=%e" taskset -c 0-3 target/release/examples/opus_mt_eval \
        --model-dir "$models/Xenova__opus-mt-ja-en" --precision "$p" --limit 50 "${flag[@]}" 2>&1 \
        | grep -E '^(loaded|max_rss_kb)|"p50"|"p95"' | tr -s ' '
    done
  done
} | tee "$out/opus-mt-rss.txt"
