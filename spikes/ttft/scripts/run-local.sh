#!/usr/bin/env bash
# Spike S3, local part: llama.cpp (Vulkan) + Sugoi-14B-Ultra Q4_K_M on this
# machine's GPU. Translates the eval set warm (prefix cache reused) and cold
# (unique nonce first, no reuse), then summarises and scores.
#
# Usage, from the repo root:  spikes/ttft/scripts/run-local.sh
# Env: PORT (18473), COLD_LIMIT (300 lines), OUT (docs/verification/phase0/ttft)
# Headless: llama-server binds 127.0.0.1 only and opens no windows.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase0/ttft}
port=${PORT:-18473}
cold_limit=${COLD_LIMIT:-300}
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
np="github:NixOS/nixpkgs/$rev"
card=""
for d in /sys/class/drm/card[0-9]/device /sys/class/drm/card[0-9][0-9]/device; do
  if [ -f "$d/gpu_busy_percent" ]; then card=$d; break; fi
done
[ -n "$card" ] || { echo "no amdgpu sysfs node with gpu_busy_percent"; exit 1; }
# Sugoi-14B-Ultra model card's recommended sampling (temperature 0.1, top-k 40,
# top-p 0.95, min-p 0.05, repeat penalty 1.1), plus a fixed seed.
sampling='{"top_k":40,"top_p":0.95,"min_p":0.05,"repeat_penalty":1.1,"seed":42}'
mkdir -p "$out" .cache/ttft

echo "== build"
nix develop -c cargo build --quiet --release --manifest-path spikes/ttft/Cargo.toml
nix develop -c cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval

echo "== hardware and driver -> $out/hardware.txt"
{
  echo "# captured $(date -Is)"
  echo "## kernel"; uname -srvm
  echo "## cpu"; lscpu | grep -E "^(Model name|CPU\(s\)|Thread|Core)"
  echo "## memory"; free -h
  echo "## nixpkgs"; echo "$np"
  echo "## llama.cpp"; nix shell "$np#llama-cpp-vulkan" -c llama-server --version 2>&1
  echo "## llama.cpp devices"; nix shell "$np#llama-cpp-vulkan" -c llama-cli --list-devices 2>&1 | grep -v "^$"
  echo "## vulkaninfo --summary"; nix shell "$np#vulkan-tools" -c vulkaninfo --summary 2>&1
  echo "## amdgpu sysfs before server start ($card)"
  echo "gpu_busy_percent=$(cat "$card/gpu_busy_percent")"
  echo "mem_info_vram_total=$(cat "$card/mem_info_vram_total")"
  echo "mem_info_gtt_total=$(cat "$card/mem_info_gtt_total")"
  echo "mem_info_gtt_used=$(cat "$card/mem_info_gtt_used")"
} > "$out/hardware.txt" 2>&1

echo "== GPU/CPU sampler -> $out/gpu-sampling.csv"
echo "unix_s,gpu_busy_percent,gtt_used_bytes,loadavg_1m" > "$out/gpu-sampling.csv"
( while true; do
    echo "$(date +%s.%N),$(cat "$card/gpu_busy_percent"),$(cat "$card/mem_info_gtt_used"),$(cut -d' ' -f1 /proc/loadavg)"
    sleep 1
  done ) >> "$out/gpu-sampling.csv" &
sampler=$!

echo "== llama-server on 127.0.0.1:$port"
rm -f "$out/llama-server.log"
PORT=$port spikes/ttft/scripts/llama-server.sh "$out/llama-server.log" > .cache/ttft/llama-server.stdout 2>&1 &
server=$!
trap 'kill $sampler 2>/dev/null; kill $server 2>/dev/null; wait $server 2>/dev/null || true' EXIT
for _ in $(seq 1 300); do
  curl -sf "http://127.0.0.1:$port/health" >/dev/null 2>&1 && break
  sleep 1
done
curl -sf "http://127.0.0.1:$port/health" >/dev/null
curl -s "http://127.0.0.1:$port/props" > "$out/llama-server-props.json"
echo "mem_info_gtt_used_after_load=$(cat "$card/mem_info_gtt_used")" >> "$out/hardware.txt"

common=(--backend openai --model sugoi-14b-ultra-q4km --base-url "http://127.0.0.1:$port/v1"
        --temperature 0.1 --extra-body "$sampling")

echo "== warm run (all lines, per-scene pre-warm, append-only turns)"
$ttft run "${common[@]}" --mode warm --out "$out/local-warm.jsonl" --run-id local-warm 2>&1 | tee "$out/run-local-warm.log"
echo "== cold run ($cold_limit lines, unique nonce first in every prompt)"
$ttft run "${common[@]}" --mode cold --limit "$cold_limit" --out "$out/local-cold.jsonl" --run-id local-cold 2>&1 | tee "$out/run-local-cold.log"

kill $sampler 2>/dev/null || true
kill $server 2>/dev/null || true
wait $server 2>/dev/null || true
trap - EXIT

echo "== summary -> $out/summary-local.json"
$ttft summarize --input "$out/local-warm.jsonl" --input "$out/local-cold.jsonl" --out-json "$out/summary-local.json" > /dev/null
nix develop -c jq -r '.[] | "\(.mode): n=\(.ok)/\(.requests) TTFT p50=\(.ttft_ms.p50|floor) ms p95=\(.ttft_ms.p95|floor) ms; total p50=\(.total_ms.p50|floor) ms"' "$out/summary-local.json"

echo "== per-line TTFT table -> $out/ttft-local.csv"
nix develop -c jq -r -s '
  ["mode","id","ok","ttft_ms","total_ms","ttfb_ms","turns_in_window","window_dropped","prompt_tokens_evaluated","prompt_tokens_cached","completion_tokens","retries"],
  (.[] | select(.kind == "line") | [.mode, .id, .ok, .ttft_ms, .total_ms, .ttfb_ms, .turns_in_window, .window_dropped,
     .server_timings.prompt_n, .server_timings.cache_n, .usage.completion_tokens, .retries]) | @csv' \
  "$out/local-warm.jsonl" "$out/local-cold.jsonl" > "$out/ttft-local.csv"

echo "== chrF / chrF++"
$mteval score --hyps "$out/local-warm.jsonl" --missing-as-empty --out-json "$out/chrf-local-warm.json" --out-csv "$out/chrf-local-warm-lines.csv" | tee "$out/chrf-local-warm.txt"
policy=(--missing-as-empty); [ "$cold_limit" -lt 300 ] && policy=(--only-present)
$mteval score --hyps "$out/local-cold.jsonl" "${policy[@]}" --out-json "$out/chrf-local-cold.json" --out-csv "$out/chrf-local-cold-lines.csv" | tee "$out/chrf-local-cold.txt"
echo "done"
