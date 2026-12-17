#!/usr/bin/env bash
# Translator comparison (docs/phase2/translators.md), local part: one GGUF on
# llama.cpp's server (Vulkan, flake-pinned nixpkgs), with the S3 server and
# sampling settings, 300 lines warm, then llama-bench on the same file.
#
# Usage (repo root, inside `nix develop` for jq):
#   spikes/ttft/scripts/compare-local.sh NAME GGUF ['EXTRA_JSON']
# EXTRA_JSON is merged into the S3 sampling fields, e.g.
#   '{"chat_template_kwargs":{"enable_thinking":false}}' for hybrid-thinking models.
# Env: OUT (docs/verification/phase2/translators), PORT (18474), LIMIT (300),
#      PROMPT_FILE (replace block A), STRICT=1 (ttft --strict-clean),
#      NO_BENCH=1 (skip llama-bench), SUFFIX (run-name suffix),
#      LINES + SCENES_FILE (another eval set; without references chrF is skipped),
#      SERVER_ARGS (extra llama-server flags, e.g. --swa-full), PREFIX (file prefix; default translators),
#      LLAMA_DIR (a release build dir: llama-server and llama-bench from it, not from the flake-pinned nixpkgs)
# Headless: llama-server binds 127.0.0.1 only. Never run two of these at once.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root" || exit 1
name=$1 gguf=$2 extra=${3:-'{}'}
out=${OUT:-docs/verification/phase2/translators}
pfx=${PREFIX:-translators}
# LLAMA_DIR: a directory with llama-server and llama-bench (an official release
# build) instead of the flake-pinned nixpkgs build.
lcpp() { if [ -n "${LLAMA_DIR:-}" ]; then exec "$LLAMA_DIR/$1" "${@:2}"; else nix shell "$np#llama-cpp-vulkan" -c "$@"; fi; }
port=${PORT:-18474}
limit=${LIMIT:-300}
run=local-$name${SUFFIX:-}
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' flake.lock | head -1)
np="github:NixOS/nixpkgs/$rev"
ttft=spikes/ttft/target/release/ttft
mteval=tools/mt-eval/target/release/mt-eval
[ -x "$ttft" ] && [ -x "$mteval" ] || { echo "build spikes/ttft and tools/mt-eval (release) first" >&2; exit 1; }
[ -f "$gguf" ] || { echo "missing $gguf" >&2; exit 1; }
if curl -sf "http://127.0.0.1:$port/health" >/dev/null 2>&1; then echo "port $port is in use" >&2; exit 1; fi
card=""
for d in /sys/class/drm/card[0-9]/device /sys/class/drm/card[0-9][0-9]/device; do
  if [ -f "$d/gpu_busy_percent" ]; then card=$d; break; fi
done
mkdir -p "$out" .cache/mt-compare
# S3's sampling (Sugoi's model card), the same for every model so the runs compare.
sampling=$(jq -c --argjson x "$extra" '. + $x' <<<'{"top_k":40,"top_p":0.95,"min_p":0.05,"repeat_penalty":1.1,"seed":42}')
prompt_args=()
[ -n "${PROMPT_FILE:-}" ] && prompt_args=(--system-prompt-file "$PROMPT_FILE")
[ -n "${STRICT:-}" ] && prompt_args+=(--strict-clean)
[ -n "${LINES:-}" ] && prompt_args+=(--lines "$LINES" --scenes-file "${SCENES_FILE:?SCENES_FILE with LINES}")

gtt() { [ -n "$card" ] && cat "$card/mem_info_gtt_used" || echo 0; }
samples=$out/$pfx-$run-sampling.csv
echo "unix_s,gpu_busy_percent,gtt_used_bytes,loadavg_1m" > "$samples"
( while true; do
    echo "$(date +%s.%N),$( [ -n "$card" ] && cat "$card/gpu_busy_percent" || echo),$(gtt),$(cut -d' ' -f1 /proc/loadavg)"
    sleep 1
  done ) >> "$samples" &
sampler=$!
gtt_before=$(gtt)
slog=.cache/mt-compare/llama-server-$run.log
rm -f "$slog"
lcpp llama-server -m "$gguf" --alias "$name" \
  --host 127.0.0.1 --port "$port" -ngl 999 -c 8192 -np 1 -fa auto --jinja --metrics ${SERVER_ARGS:-} \
  --log-file "$slog" > ".cache/mt-compare/llama-server-$run.stdout" 2>&1 &
server=$!
trap 'kill $sampler 2>/dev/null; kill $server 2>/dev/null; wait $server 2>/dev/null || true' EXIT
for _ in $(seq 1 300); do
  curl -sf "http://127.0.0.1:$port/health" >/dev/null 2>&1 && break
  kill -0 $server 2>/dev/null || break
  sleep 1
done
if ! curl -sf "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
  echo "llama-server did not come up for $name; see $slog" | tee "$out/$pfx-run-$run.log"
  tail -40 ".cache/mt-compare/llama-server-$run.stdout" >> "$out/$pfx-run-$run.log"
  exit 2
fi
gtt_after=$(gtt)
curl -s "http://127.0.0.1:$port/props" > "$out/$pfx-$run-props.json"
{
  echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg) model: $name gguf: $gguf server args: ${SERVER_ARGS:-none}"
  echo "# gtt_used before load: $gtt_before, after load: $gtt_after (delta $(( (gtt_after - gtt_before) / 1048576 )) MiB)"
  echo "# sampling: temperature 0.1 + $sampling; prompt: ${PROMPT_FILE:-S3 built-in}; clean: $([ -n "${STRICT:-}" ] && echo strict || echo S3)"
  grep -E "model buffer size|KV buffer size|compute buffer size|llama_kv_cache: *size|n_ctx *=|flash_attn|offloaded" "$slog" | sed 's/^/# /'
  $ttft run --backend openai --model "$name" --base-url "http://127.0.0.1:$port/v1" \
    --temperature 0.1 --extra-body "$sampling" --mode warm --limit "$limit" "${prompt_args[@]}" \
    --out "$out/$pfx-$run.jsonl" --run-id "$pfx-$run" 2>&1
  echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
} | tee "$out/$pfx-run-$run.log"
kill $sampler 2>/dev/null || true
kill $server 2>/dev/null || true
wait $server 2>/dev/null || true
trap - EXIT

if [ -z "${LINES:-}" ]; then
  # A failed line counts as empty; lines a shorter run (LIMIT) never sent are not scored.
  policy=(--missing-as-empty); [ "$limit" -lt 300 ] && policy=(--only-present)
  $mteval score --hyps "$out/$pfx-$run.jsonl" "${policy[@]}" --out-json "$out/$pfx-chrf-$run.json" \
    --out-csv "$out/$pfx-chrf-$run-lines.csv" | tee "$out/$pfx-chrf-$run.txt"
fi
spikes/ttft/scripts/format-check.sh "$out/$pfx-$run.jsonl" ${LINES:+"$LINES"} > "$out/$pfx-format-$run.json"
jq -c 'del(.examples, .error_examples)' "$out/$pfx-format-$run.json"

if [ -z "${NO_BENCH:-}" ]; then
  { echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
    lcpp llama-bench -m "$gguf" -ngl 999 -fa 1 -p 512,64,32 -n 32 -r 3 2>&1 | grep -v "^load_backend\|^ggml_vulkan: \|^$"
    echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
  } | tee "$out/$pfx-llama-bench-$name.txt"
fi
