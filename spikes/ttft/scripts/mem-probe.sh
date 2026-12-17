#!/usr/bin/env bash
# GPU memory (GTT rise) of a model loaded with the flags of scripts/remote/local-model.sh
# (-c 4096*SLOTS -np SLOTS --swa-full --ctx-checkpoints 0), plus one request, and the
# server's warnings. Usage (repo root): mem-probe.sh NAME GGUF SLOTS [EXTRA_SERVER_ARGS...]
# Env: LLAMA_DIR (release build dir), OUT. Appends a line to $OUT/lm-mem-probe.tsv.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd); cd "$root" || exit 1
name=$1 gguf=$2 slots=$3; shift 3
out=${OUT:-docs/verification/phase2/local-models-2026-12}; port=18475
card=$(ls -d /sys/class/drm/card[0-9]*/device | while read -r d; do [ -f "$d/mem_info_gtt_used" ] && echo "$d" && break; done)
while pgrep -x ollama >/dev/null || pgrep -x llama-server >/dev/null; do sleep 10; done
before=$(cat "$card/mem_info_gtt_used")
log=.cache/mt-compare/mem-probe-$name-np$slots.log
"$LLAMA_DIR/llama-server" -m "$gguf" --alias "$name" --host 127.0.0.1 --port $port -ngl 999 -c $((4096 * slots)) -np "$slots" -fa auto --jinja --swa-full --ctx-checkpoints 0 "$@" > "$log" 2>&1 &
pid=$!
for _ in $(seq 1 300); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && break; kill -0 $pid 2>/dev/null || break; sleep 1; done
resp=$(curl -s "http://127.0.0.1:$port/v1/chat/completions" -d '{"model":"x","messages":[{"role":"user","content":"Translate to English: ありがとう"}],"max_tokens":24,"temperature":0,"chat_template_kwargs":{"enable_thinking":false}}' | head -c 300 | tr '\n\t' '  ')
after=$(cat "$card/mem_info_gtt_used")
warn=$(grep -c -i -E 'warn|deprecat|error' "$log")
kill $pid 2>/dev/null; wait $pid 2>/dev/null
printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$slots" "$*" "$(( (after - before) / 1048576 ))" "$warn" "$resp" >> "$out/lm-mem-probe.tsv"
