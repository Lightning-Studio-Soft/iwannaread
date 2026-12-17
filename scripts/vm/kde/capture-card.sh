#!/usr/bin/env bash
# Capture-card (V4L2) measurements inside the KDE VM, on its v4l2loopback
# node /dev/video20 (configuration.nix). Run from the host:
#
#   scripts/vm/kde/run.sh ssh 'bash /repo/scripts/vm/kde/capture-card.sh /tmp/cc'
#   scripts/vm/kde/run.sh fetch /tmp/cc .cache/vm/kde/out/capture-card
#
# Needs release builds of iwr-hdmi-sim and iwr-capture-probe in
# /repo/.cache/vm/kde/bin (copied from the host's target dir; the guest runs
# them against the host's /nix/store). Every run: the simulator writes 1080p60
# into /dev/video20 and iwr-capture-probe reads it back through V4l2Source.
#
# Per format (yuyv, nv12, mjpeg, mjpeg without Huffman tables):
#   latency-<f>  the tick strip on every frame, max-fps 60: tick → frame
#                latency, conversion/decode cost, and the first frame.
#   change-<f>   no ticks, a new line every 2 s, default threshold: every line
#                change must give exactly one changed frame.
#   noise-<f>    a still picture, threshold 0 and --noise-stats: how much
#                consecutive frames differ (pixels and cell means).
# Plus range-full-*: a full-range source read with and without --range full.
set -uo pipefail
out=${1:?output dir}
B=/repo/.cache/vm/kde/bin
DEV=/dev/video20
mkdir -p "$out"
# The probe refuses to run outside an iwr-rt runtime dir or on a session bus.
export XDG_RUNTIME_DIR=/tmp/iwr-rt-cc
mkdir -p "$XDG_RUNTIME_DIR"
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY
# shellcheck disable=SC1091
source /repo/.cache/vm/kde/devenv.sh
cd /repo || exit 1

"$B/iwr-capture-probe" v4l2 list >"$out/list.json"
"$B/iwr-capture-probe" v4l2 info --device "$DEV" >"$out/info-idle.json" 2>&1

# run NAME "SIM ARGS" "PROBE ARGS" SECONDS
run() {
  local name=$1 sim_args=$2 probe_args=$3 secs=$4
  local d=$out/$name
  mkdir -p "$d"
  # shellcheck disable=SC2086
  "$B/iwr-hdmi-sim" --device "$DEV" $sim_args --duration $((secs + 4)) --log "$d/sim.jsonl" 2>"$d/sim.err" &
  local sim=$!
  sleep 1.5
  "$B/iwr-capture-probe" v4l2 info --device "$DEV" >"$d/info.json" 2>&1
  # shellcheck disable=SC2086
  "$B/iwr-capture-probe" v4l2 capture --device "$DEV" --duration "$secs" $probe_args \
    --log "$d/frames.jsonl" --png-first "$d/first.png" >"$d/summary.json" 2>"$d/probe.err"
  echo "$name: probe exit $?"
  wait "$sim"
  echo "$name: sim exit $?"
}

for f in yuyv nv12 mjpeg mjpeg-nodht; do
  case $f in
    mjpeg) sim="--format mjpeg --quality 85 --quality-jitter 6 --noise 2" ;;
    mjpeg-nodht) sim="--format mjpeg --quality 85 --quality-jitter 6 --noise 2 --strip-dht" ;;
    *) sim="--format $f" ;;
  esac
  run "latency-$f" "$sim --ticks --interval-ms 2000" "--max-fps 60 --idle-ms 0 --ticks $out/latency-$f/sim.jsonl" 10
  run "change-$f" "$sim --interval-ms 2000" "--max-fps 30 --lines $out/change-$f/sim.jsonl --png-changed $out/change-$f --png-changed-max 3" 21
  run "noise-$f" "$sim --static" "--max-fps 30 --change-threshold 0 --noise-stats" 8
done
# A worse encoder than the default (quality 45–75, ±4 dither), for the
# change threshold's margin.
run "noise-mjpeg-harsh" "--format mjpeg --quality 60 --quality-jitter 15 --noise 4 --static" "--max-fps 30 --change-threshold 0 --noise-stats" 8
run "change-mjpeg-harsh" "--format mjpeg --quality 60 --quality-jitter 15 --noise 4 --interval-ms 2000" \
  "--max-fps 30 --lines $out/change-mjpeg-harsh/sim.jsonl" 21
# The rate the pipeline would ask for (10 fps): every 6th frame examined.
run "latency-yuyv-10fps" "--format yuyv --ticks --interval-ms 2000" "--max-fps 10 --idle-ms 0 --ticks $out/latency-yuyv-10fps/sim.jsonl" 10
run "change-rhythm-mjpeg" "--scene rhythm --format mjpeg --quality 85 --quality-jitter 6 --noise 2 --interval-ms 2000" \
  "--max-fps 30 --lines $out/change-rhythm-mjpeg/sim.jsonl --png-changed $out/change-rhythm-mjpeg --png-changed-max 2" 13
# A full-range source: v4l2loopback does not pass quantization through, so
# the reader must be told (--range full); without it blacks are crushed.
run "range-full-told" "--format yuyv --range full --static" "--max-fps 30 --range full" 3
run "range-full-default" "--format yuyv --range full --static" "--max-fps 30" 3
cat /proc/loadavg >"$out/loadavg.txt"
echo done
