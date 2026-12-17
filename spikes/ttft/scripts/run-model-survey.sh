#!/usr/bin/env bash
# One candidate of docs/phase2/local-models-2026-12.md: wait while another lane's llama-server or
# ollama runs, then the product-prompt run on the 300 lines (+ llama-bench), then the 20 screen
# texts. Usage (repo root, inside `nix develop`):
#   spikes/ttft/scripts/run-model-survey.sh NAME GGUF [EXTRA_JSON] [SERVER_ARGS]
# Env: SUFFIX (default -product), LLAMA_DIR (default .cache/llama/b13007/llama-b13007), NO_SCREEN=1
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root" || exit 1
name=$1 gguf=$2 extra=${3:-'{}'} sargs=${4:-}
export OUT=docs/verification/phase2/local-models-2026-12 PREFIX=lm
export LLAMA_DIR=${LLAMA_DIR:-$root/.cache/llama/b13007/llama-b13007}
P=docs/verification/phase2/translators/translators-product-system-prompt.txt
T=docs/verification/phase2/translators
mkdir -p "$OUT"
busy() { # processes that are not ours: another lane's llama-server or ollama
  { pgrep -a llama-server | grep -v -- "--port 18474"; pgrep -x ollama; } 2>/dev/null
}
for _ in $(seq 1 360); do [ -z "$(busy)" ] && break; sleep 10; done
echo "$(date -Iseconds) other processes when starting $name: $(busy | tr '\n' ';' | cut -c1-300)" >> "$OUT/lm-foreign-processes.log"
sfx=${SUFFIX:--product}
PROMPT_FILE=$P STRICT=1 SUFFIX=$sfx SERVER_ARGS="$sargs" spikes/ttft/scripts/compare-local.sh "$name" "$gguf" "$extra"
if [ -z "${NO_SCREEN:-}" ]; then
  LIMIT=20 LINES=$T/translators-screen-text-lines.jsonl SCENES_FILE=$T/translators-screen-text-scenes.jsonl \
    PROMPT_FILE=$P STRICT=1 SUFFIX=$sfx-screentext NO_BENCH=1 SERVER_ARGS="$sargs" spikes/ttft/scripts/compare-local.sh "$name" "$gguf" "$extra"
fi
