#!/usr/bin/env bash
# Print the OpenRouter key's total spend so far (USD), from GET /api/v1/key.
# The key comes from OPENROUTER_API_KEY (the repo's gitignored .env is sourced
# if present). It reaches curl on stdin through the shell builtin printf, so it
# is never in any process's argv, never printed and never written to a file.
# Usage (repo root): spikes/ttft/scripts/or-usage.sh
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f .env ]; then set -a; . ./.env; set +a; fi
[ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }
printf 'Authorization: Bearer %s\n' "$OPENROUTER_API_KEY" |
  curl -sf -m 30 -H @- https://openrouter.ai/api/v1/key | jq -r '.data.usage'
