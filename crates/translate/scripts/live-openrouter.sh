#!/usr/bin/env bash
# Live smoke test of OpenAiCompatTranslator + the full context engine against
# OpenRouter (Claude Haiku 5.5, provider pinned to Anthropic). About 20 lines,
# well under $0.05.
# The key comes from OPENROUTER_API_KEY (the repo's gitignored .env is sourced
# if present). It is passed to the test through the environment only and is
# never printed or written; the test asserts that neither output file holds it.
# Usage (repo root): crates/translate/scripts/live-openrouter.sh
# Env: OUT (docs/verification/phase1/translate), LINES (20), ENV_FILE (.env)
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${OUT:-docs/verification/phase1/translate}
env_file=${ENV_FILE:-$root/.env}
if [ -z "${OPENROUTER_API_KEY:-}" ] && [ -f "$env_file" ]; then set -a; . "$env_file"; set +a; fi
[ -n "${OPENROUTER_API_KEY:-}" ] || { echo "OPENROUTER_API_KEY not set" >&2; exit 3; }
mkdir -p "$out"
export IWR_LIVE_OUT="$root/$out/live-openrouter" IWR_LIVE_LINES=${LINES:-20} OPENROUTER_API_KEY
{
  echo "# $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
  nix develop -c cargo test --release -p iwr-translate --test live_openrouter -- --ignored --nocapture 2>&1 \
    | grep -v "is dirty"
  echo "# end $(date -Iseconds) load: $(cut -d' ' -f1-3 /proc/loadavg)"
} | tee "$out/live-openrouter.log"
nix develop -c cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml
tools/mt-eval/target/release/mt-eval score --hyps "$out/live-openrouter.jsonl" --only-present \
  --out-json "$out/live-openrouter-chrf.json" | tee "$out/live-openrouter-chrf.txt"
