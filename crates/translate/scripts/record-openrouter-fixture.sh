#!/usr/bin/env bash
# Record one real OpenRouter streaming response (Claude Haiku 5.5, provider
# pinned to Anthropic) as a test fixture: crates/translate/tests/fixtures/openrouter-recorded.sse.
# The key comes from OPENROUTER_API_KEY (the repo's gitignored .env is sourced
# if present) and is passed to curl through a file descriptor, never argv; it
# is never printed. The response body holds no secrets.
# Usage (repo root): crates/translate/scripts/record-openrouter-fixture.sh
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
env_file=${ENV_FILE:-$root/.env}
if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f "$env_file" ]; then set -a; . "$env_file"; set +a; fi
[ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }
out=$root/crates/translate/tests/fixtures
body='{"model":"anthropic/claude-haiku-5.5","stream":true,"stream_options":{"include_usage":true},"max_tokens":64,
"provider":{"order":["Anthropic"],"allow_fallbacks":false},"reasoning":{"effort":"low"},"cache_control":{"type":"ephemeral"},
"messages":[{"role":"system","content":"Translate the Japanese visual novel line into natural English. Reply with the translation only, without the speaker name or quotation marks."},
{"role":"user","content":"美緒「ねえハル、またパンだけ？」"}]}'
printf '%s' "$body" > "$out/openrouter-recorded.request.json"
curl -sS -N --max-time 60 https://openrouter.ai/api/v1/chat/completions \
  -H @<(printf 'Authorization: Bearer %s\nContent-Type: application/json\n' "$OPENROUTER_API_KEY") \
  -D "$out/openrouter-recorded.headers.txt" --data-binary @"$out/openrouter-recorded.request.json" \
  -o "$out/openrouter-recorded.sse"
# Keep only headers that describe the response; drop cookies and request ids.
grep -iE '^(HTTP/|content-type|x-generation-id)' "$out/openrouter-recorded.headers.txt" > "$out/openrouter-recorded.headers.tmp" || true
mv "$out/openrouter-recorded.headers.tmp" "$out/openrouter-recorded.headers.txt"
echo "recorded $(wc -c < "$out/openrouter-recorded.sse") bytes on $(date -Iseconds)"
