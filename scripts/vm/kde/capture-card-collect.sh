#!/usr/bin/env bash
# Copy the capture-card measurements (capture-card.sh in the VM, fetched to
# the host, then capture-card-compare.sh) into the evidence folder, with
# every file prefixed `capture-card-`, and build the results table.
#
#   nix develop -c scripts/vm/kde/capture-card-collect.sh .cache/vm/kde/out/capture-card
set -euo pipefail
src=${1:?fetched capture-card dir}
root=$(cd "$(dirname "$0")/../../.." && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
dst=$root/docs/verification/phase2/capture-card
mkdir -p "$dst"
# capture-card-abi.{c,txt} are made by hand (see docs/phase2/capture-card.md).
find "$dst" -name 'capture-card-*' ! -name 'capture-card-abi.*' -delete
p=$dst/capture-card
bin=${IWR_BIN:-$root/target/release}

# Host side: list the host's video nodes from sysfs (nothing is opened;
# serials redacted), and show the probe refusing the host's webcam nodes
# by path, node and name, and the live session environment.
rt=$(iwr_rt_dir collect) || exit 1
mkdir -p "$rt"
iso() { env -u DBUS_SESSION_BUS_ADDRESS -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$rt" "$@"; }
{
  echo '$ iwr-capture-probe v4l2 list   # host: sysfs only, nothing opened'
  iso "$bin/iwr-capture-probe" v4l2 list
  for d in /dev/video0 /dev/video1 video1 C922; do
    echo "\$ iwr-capture-probe v4l2 info --device '$d'"
    iso "$bin/iwr-capture-probe" v4l2 info --device "$d" 2>&1 && echo "exit 0" || echo "exit $?"
  done
  echo '$ iwr-capture-probe v4l2 list   # in the live session environment'
  "$bin/iwr-capture-probe" v4l2 list 2>&1 && echo "exit 0" || echo "exit $?"
} >"$p-host-safety.txt"

cp "$src/list.json" "$p-vm-list.json"
cp "$src/info-idle.json" "$p-vm-info-before-writer.json"
cp "$src/latency-yuyv/info.json" "$p-vm-info-yuyv-writer.json"
cp "$src/latency-mjpeg/info.json" "$p-vm-info-mjpeg-writer.json"
cp "$src/compare.json" "$p-reference-compare.json"
cp "$src/loadavg.txt" "$p-vm-loadavg-end.txt"
for run in "$src"/*/; do
  run=$(basename "$run")
  [ -f "$src/$run/summary.json" ] || continue
  cp "$src/$run/summary.json" "$p-$run-summary.json"
  # The simulator's start/stop events, and its line_shown events.
  grep -v '"event":"tick"' "$src/$run/sim.jsonl" >"$p-$run-sim.jsonl" || true
done
# Per-frame logs of two runs, as samples of what the probe records.
cp "$src/latency-yuyv/frames.jsonl" "$p-latency-yuyv-frames.jsonl"
cp "$src/change-mjpeg/frames.jsonl" "$p-change-mjpeg-frames.jsonl"

# One row per run.
tmp=$(mktemp)
for f in "$p"-*-summary.json; do
  run=$(basename "$f" -summary.json)
  run=${run#capture-card-}
  sim=$(tail -1 "$src/$run/sim.jsonl")
  jq -c --arg run "$run" --argjson sim "$sim" \
    '{run: $run, s: ., sim: ($sim | {fps, frames, late_frames, max_late_ms, make_frame_ms, mean_frame_bytes})}' "$f" >>"$tmp"
done
jq -s '[.[] | {
  run: .run,
  format: .s.stats.negotiated.fourcc, size: [.s.stats.negotiated.width, .s.stats.negotiated.height],
  device_fps: .s.stats.negotiated.fps, range: .s.stats.negotiated.range, matrix: .s.stats.negotiated.matrix,
  frames: .s.frames, changed: .s.frames_with_damage, idle: .s.idle_frames,
  examined: .s.stats.examined, rate_skipped: .s.stats.rate_skipped, overwritten: .s.stats.overwritten,
  sequence_gaps: .s.stats.sequence_gaps, decode_errors: .s.stats.decode_errors,
  timestamp_flags: .s.stats.timestamp_flags,
  clocks: {monotonic: .s.stats.clock_monotonic, realtime: .s.stats.clock_realtime, arrival: .s.stats.clock_arrival},
  convert_ms: .s.stats.convert_ms, decode_ms: .s.stats.decode_ms, signature_ms: .s.stats.signature_ms,
  dequeue_lag_ms: .s.stats.dequeue_lag_ms, wait_ms: .s.stats.wait_ms,
  tick_to_delivered_ms: .s.tick_to_delivered_ms, distinct_ticks_seen: .s.distinct_ticks_seen,
  lines: .s.lines, max_cell_delta_histogram: .s.stats.max_cell_delta_histogram,
  max_unchanged_delta: .s.stats.max_unchanged_delta, min_changed_delta: .s.stats.min_changed_delta,
  pixel_noise: .s.noise_between_returned_frames,
  sim: .sim, error: .s.error, loadavg: .s.loadavg
}]' "$tmp" >"$p-results.json"
rm -f "$tmp"

# Frames to look at (named for what they show).
cp "$src/ref/vn/row-00.png" "$p-01-reference-vn-row0.png"
cp "$src/latency-yuyv/first.png" "$p-02-yuyv-vn-row0-with-ticks.png"
cp "$src/latency-nv12/first.png" "$p-03-nv12-vn-row0-with-ticks.png"
cp "$src/change-mjpeg/changed-0001.png" "$p-04-mjpeg-vn-row1.png"
cp "$src/change-mjpeg-nodht/changed-0001.png" "$p-05-mjpeg-no-huffman-vn-row1.png"
cp "$src/change-rhythm-mjpeg/changed-0001.png" "$p-06-mjpeg-rhythm-row1.png"
cp "$src/noise-mjpeg-harsh/first.png" "$p-07-mjpeg-harsh-vn-row0.png"
cp "$src/range-full-told/first.png" "$p-08-full-range-read-as-full.png"
cp "$src/range-full-default/first.png" "$p-09-full-range-read-as-limited.png"
oxipng -q -o 2 --strip safe "$p"-*.png
du -sh "$dst"
