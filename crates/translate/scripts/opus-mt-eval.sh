#!/usr/bin/env bash
# Tier 0 (OPUS-MT ja->en on ONNX Runtime) on the 300-line eval set: chrF and
# latency for int8 and fp32 weights, pinned to CPUs 0-3 with 4 intra-op
# threads (the laptop proxy from AGENTS.md).
# Usage (repo root): crates/translate/scripts/opus-mt-eval.sh
# Env: MODELS (.cache/models), OUT (docs/verification/phase1/translate)
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
models=${MODELS:-$root/.cache/models}
out=${OUT:-docs/verification/phase1/translate}
mkdir -p "$out"
nix develop -c cargo build --quiet --release -p iwr-translate --example opus_mt_eval
nix develop -c cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml
eval_bin=target/release/examples/opus_mt_eval
mteval=tools/mt-eval/target/release/mt-eval

for p in int8 fp32; do
  echo "== $p"
  {
    echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
    nix develop -c taskset -c 0-3 "$eval_bin" --model-dir "$models/Xenova__opus-mt-ja-en" \
      --precision "$p" --threads 4 --out "$out/opus-mt-$p.jsonl" > "$out/opus-mt-$p-summary.json"
    echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
  } 2> "$out/opus-mt-$p.log"
  cat "$out/opus-mt-$p-summary.json"
  "$mteval" score --hyps "$out/opus-mt-$p.jsonl" \
    --out-json "$out/opus-mt-$p-chrf.json" --out-csv "$out/opus-mt-$p-chrf-lines.csv" | tee "$out/opus-mt-$p-chrf.txt"
done
