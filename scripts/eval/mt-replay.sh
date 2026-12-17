#!/usr/bin/env bash
# MT eval from replayed cassettes, offline: every eval line through the
# product's translation path against recorded model answers
# (crates/translate/tests/mt_replay.rs), then chrF/chrF++ per cassette with
# tools/mt-eval, failing when a score drops below its floor in eval/mt/gates.json.
#   nix develop -c scripts/eval/mt-replay.sh [OUT]   # default target/mt-replay
# No network, no keys. Re-recording the cassettes: eval/mt/cassettes/README.md.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
out=$(mkdir -p "${1:-target/mt-replay}" && cd "${1:-target/mt-replay}" && pwd)
rm -f "$out"/*.jsonl
IWR_MT_REPLAY_OUT=$out cargo test --release -p iwr-translate --test mt_replay -- --nocapture
cargo build --quiet --release --manifest-path tools/mt-eval/Cargo.toml
status=0
for c in eval/mt/cassettes/*.jsonl; do
  name=$(basename "$c" .jsonl)
  echo "== $name"
  args=(score --hyps "$out/$name.jsonl" --out-json "$out/$name-chrf.json")
  if [ "${IWR_MT_NO_GATE:-0}" != 1 ]; then args+=(--gates eval/mt/gates.json --gate "$name"); fi
  tools/mt-eval/target/release/mt-eval "${args[@]}" || status=1
done
exit $status
