#!/usr/bin/env bash
# Start llama.cpp's server (Vulkan build from the flake-pinned nixpkgs) with the
# Sugoi-14B-Ultra Q4_K_M GGUF, headless, on 127.0.0.1:${PORT:-18473}.
# Usage (repo root): spikes/ttft/scripts/llama-server.sh [LOGFILE]
# One slot (-np 1): a single-user translator, and a deterministic prefix cache.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' "$root/flake.lock" | head -1)
model="$root/.cache/models/sugoitoolkit__Sugoi-14B-Ultra-GGUF/Sugoi-14B-Ultra-Q4_K_M.gguf"
log=${1:-$root/.cache/ttft/llama-server.log}
mkdir -p "$(dirname "$log")"
[ -f "$model" ] || { echo "missing $model (see docs/spikes/S3-time-to-first-token.md)"; exit 1; }
exec nix shell "github:NixOS/nixpkgs/$rev#llama-cpp-vulkan" -c llama-server \
  -m "$model" --alias sugoi-14b-ultra-q4km \
  --host 127.0.0.1 --port "${PORT:-18473}" \
  -ngl 999 -c 8192 -np 1 -fa auto --jinja --metrics \
  --log-file "$log"
