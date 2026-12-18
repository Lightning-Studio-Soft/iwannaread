#!/usr/bin/env bash
# Compare the frames iwr-capture read through the fake capture card with the
# simulator's own RGB render (host side, after capture-card.sh and fetch):
#
#   nix develop -c scripts/vm/kde/capture-card-compare.sh .cache/vm/kde/out/capture-card
#
# Writes compare.json: per run and tolerance, how many pixels differ from the
# reference by more than the tolerance in any channel. Runs with the tick
# strip are compared below it (y >= 40). Only PNG files are read; the probe's
# session check is satisfied with a scratch runtime dir and no buses.
set -euo pipefail
dir=${1:?capture-card output dir}
root=$(cd "$(dirname "$0")/../../.." && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
bin=${IWR_BIN:-$root/target/release}
ref=$dir/ref
"$bin/iwr-hdmi-sim" --png-out "$ref/vn" >/dev/null
"$bin/iwr-hdmi-sim" --png-out "$ref/rhythm" --scene rhythm >/dev/null
rt=$(iwr_rt_dir compare) || exit 1
mkdir -p "$rt"
probe() {
  env -u DBUS_SESSION_BUS_ADDRESS -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$rt" "$bin/iwr-capture-probe" "$@"
}
{
  echo "["
  first=1
  for run in "$dir"/*/; do
    run=$(basename "$run")
    [ -f "$dir/$run/first.png" ] || continue
    case $run in
      ref) continue ;;
      *rhythm*) r=$ref/rhythm/row-00.png ;;
      *) r=$ref/vn/row-00.png ;;
    esac
    region=0,0,1920,1080
    case $run in latency-*) region=0,40,1920,1040 ;; esac
    for tol in 2 8 24; do
      res=$(probe compare --a "$r" --b "$dir/$run/first.png" --region "$region" --tolerance "$tol")
      [ $first = 1 ] || echo ","
      first=0
      echo "{\"run\":\"$run\",\"tolerance\":$tol,\"result\":$res}"
    done
  done
  echo "]"
} >"$dir/compare.json"
echo "$dir/compare.json"
