#!/usr/bin/env bash
# Latency per pipeline span (iwr_core::spans: capture.frame … overlay.present)
# on the mini games through the nested harness: `iwannaread run` (release,
# pinned to CPUs 0-3 as a laptop proxy) reads iwr-novel on nested sway via
# scripts/e2e/minigames.sh with IWR_SPAN_LOG set, then iwr-pipeline-report
# turns the span log into p50/p95. /proc/loadavg is recorded before and after.
#
#   scripts/e2e/latency.sh <display> <out-dir> [part] [budget.json]
#     part: novel-subtitle (default), novel-area, rhythm-area, novel-default
#     IWR_E2E_TRANSLATOR: opus-mt (default here) or echo
#
# Build first (release app and games, debug input tool and scorer):
#   cargo build --release -p iwannaread -p iwr-minigames -p iwr-wl-input --bins -p iwr-pipeline-report
#   cargo build -p iwr-wl-input --bins && cargo build -p iwr-minigames --examples
# Never run two pipeline runs at once (AGENTS.md): this refuses when another
# `iwannaread run` is up.
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
disp=${1:?display}; out=${2:?out dir}; part=${3:-novel-subtitle}; budget=${4:-}
mkdir -p "$out"
if pgrep -x iwannaread -a | grep -q ' run '; then
  echo "another iwannaread run is up; not measuring now" >&2; exit 3
fi
export IWR_E2E_PROFILE=release IWR_E2E_TASKSET=0-3
export IWR_E2E_TRANSLATOR=${IWR_E2E_TRANSLATOR:-opus-mt}
# Named latency-* so minigames.sh, which clears "$out/$part-*" first, keeps them.
export IWR_SPAN_LOG=$out/latency-$part-spans.jsonl
rm -f "$IWR_SPAN_LOG"
meta=$out/latency-$part-meta.txt
{
  echo "date: $(date -Iseconds)"
  echo "commit: $(git -C "$root" rev-parse --short HEAD)"
  echo "part: $part, translator: $IWR_E2E_TRANSLATOR, app pinned to CPUs $IWR_E2E_TASKSET, profile release"
  echo "cpu: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //'), $(nproc) CPUs"
  echo "loadavg before: $(cat /proc/loadavg)"
} > "$meta"
bash "$root/scripts/e2e/minigames.sh" "$part" "$disp" "$out"; rc=$?
echo "loadavg after: $(cat /proc/loadavg)" >> "$meta"
echo "minigames.sh exit: $rc" >> "$meta"
args=(spans "$IWR_SPAN_LOG" --out "$out/latency-$part")
[ -n "$budget" ] && args+=(--budget "$budget")
"$root/target/release/iwr-pipeline-report" "${args[@]}" | tee -a "$meta"; prc=${PIPESTATUS[0]}
cat "$meta"
[ "$rc" -eq 0 ] && [ "$prc" -eq 0 ]
