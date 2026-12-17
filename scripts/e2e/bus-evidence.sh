#!/usr/bin/env bash
# Regenerate the iwr-bus evidence that needs no desktop session. From the repo root:
#
#   nix develop -c scripts/e2e/bus-evidence.sh [out=docs/verification/phase1/bus]
#
# Writes (prefix bus-): the crate's test log, with the tests' own JSON evidence
# and dbus-monitor traces (IWR_EVIDENCE_DIR); fmt/clippy/workspace-test and
# cargo-deny logs; the Windows and macOS cross-checks; the debug-event cost
# benchmark. The desktop runs are separate scripts:
#   scripts/e2e/bus-portal-hotkeys-kde.sh, bus-portal-hotkeys-fallback.sh,
#   bus-tray-waybar.sh, bus-hooked-interop.sh
set -uo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${1:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
rm -f "$out"/bus-tests.txt "$out"/bus-lint-and-workspace-tests.txt "$out"/bus-cross-check-*.txt \
  "$out"/bus-debug-events-bench.json "$out"/bus-tray-private-bus.* "$out"/bus-portal-mock.* \
  "$out"/bus-hooked-textractor.json "$out"/bus-hooked-luna.json "$out"/bus-hooked-reconnect.json \
  "$out"/bus-debug-events-ipc.*
hdr() { echo "\$ $*"; echo "# $(date -Is) commit $(git rev-parse --short HEAD)$(git diff --quiet || echo '+dirty')"; }
fails=0

{
  hdr "IWR_EVIDENCE_DIR=$out cargo test -p iwr-bus -- --nocapture"
  IWR_EVIDENCE_DIR=$out cargo test -p iwr-bus -- --nocapture 2>&1 | grep -v '^warning: Git tree'
} >"$out/bus-tests.txt"
grep -q 'test result: FAILED' "$out/bus-tests.txt" && fails=$((fails + 1))

{
  hdr "cargo fmt --all -- --check"; cargo fmt --all -- --check 2>&1 && echo "fmt: ok"
  hdr "cargo clippy --workspace --all-targets -- -D warnings"
  cargo clippy --workspace --all-targets -- -D warnings 2>&1 | grep -v '^warning: Git tree' | tail -n 3
  hdr "cargo test --workspace"
  cargo test --workspace 2>&1 | grep -E '^(     Running|test result)'
  hdr "cargo deny check"; cargo deny check 2>&1 | tail -n 1
} >"$out/bus-lint-and-workspace-tests.txt"
grep -qE 'test result: FAILED|^error' "$out/bus-lint-and-workspace-tests.txt" && fails=$((fails + 1))

for t in x86_64-pc-windows-msvc aarch64-apple-darwin; do
  {
    hdr "cargo check --target $t -p iwr-bus --lib --examples"
    cargo check --target "$t" -p iwr-bus --lib --examples 2>&1 | grep -v '^warning: Git tree' | tail -n 3
  } >"$out/bus-cross-check-$t.txt"
  grep -q '^error' "$out/bus-cross-check-$t.txt" && fails=$((fails + 1))
done

cargo build --release -q -p iwr-bus --example debug_events_bench
{
  echo "{\"command\": \"taskset -c 0-3 target/release/examples/debug_events_bench (x3)\", \"loadavg\": \"$(cat /proc/loadavg)\", \"runs\": ["
  for i in 1 2 3; do
    taskset -c 0-3 target/release/examples/debug_events_bench
    [ "$i" -lt 3 ] && echo ","
  done
  echo "]}"
} >"$out/bus-debug-events-bench.json"
jq . "$out/bus-debug-events-bench.json" >/dev/null || fails=$((fails + 1))

echo "bus evidence: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
