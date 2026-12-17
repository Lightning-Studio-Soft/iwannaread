#!/usr/bin/env bash
# Spike S5, full matrix: start cosmic, kwin, sway and niri (with XWayland) on
# displays 120-123, run every geometry source on each, stop the sessions, and
# collect docs/verification/phase0/geometry/results.json. Run from the repo root:
#
#   nix develop -c bash -c 'cargo build --release --manifest-path spikes/geometry/Cargo.toml &&
#     cargo build --release --manifest-path spikes/capture/Cargo.toml &&
#     spikes/geometry/scripts/run-all.sh'
#
# Takes about 10 minutes. Hyprland runs separately (hyprland-nested.sh, display
# 154): it needs a different host (a headless labwc) and writes hyprland-* files.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
ev=docs/verification/phase0/geometry
mkdir -p "$ev"
rm -f "$ev"/0*.json "$ev"/0*.png
sources="negative fullscreen-wl fullscreen-x11 xwayland ipc-wl ipc-x11 follow-wl follow-x11 locate"
for pair in cosmic:120 kwin:121 sway:122 niri:123; do
  comp=${pair%%:*}; disp=${pair##*:}
  state=.cache/s5-all/$comp
  rm -rf "$state"
  spikes/geometry/scripts/session-xw.sh "$comp" "$disp" "$state" || { echo "$comp: session failed"; continue; }
  # The capture globals decide whether "locate" can use a real toplevel capture.
  ( source "$state/env"; wayland-info 2>/dev/null ) | grep -oE "interface: '[a-z0-9_]+', +version: +[0-9]+" \
    | sed -E "s/interface: '([^']+)', +version: +([0-9]+)/\1 v\2/" \
    | grep -E 'image_copy_capture|image_capture_source|foreign_toplevel|screencopy|export_dmabuf|linux_dmabuf' \
    >docs/verification/phase0/capture/globals-$comp.txt
  for s in $sources; do
    # xwayland-satellite puts every X11 window at root 0,0, so there is no X11
    # follow test on niri (the X11 source is already shown to fail there).
    [ "$comp" = niri ] && [ "$s" = follow-x11 ] && continue
    spikes/geometry/scripts/run.sh "$state" "$s" >"$state/run-$s.log" 2>&1
    echo "$comp $s: exit $? $(jq -c '{pass}' "$ev"/0*-"${s}"-"$comp".json 2>/dev/null | tail -n1)"
  done
  scripts/nested/session.sh stop "$state"
done
jq -s 'map({tag, compositor, source, pass, probe_rect, ring_magenta: .check.ring_magenta, ring_pixels: .check.ring_pixels,
           yellow_pixels: .check.yellow_pixels, game_is_fullscreen: .geometry.game_is_fullscreen,
           window_moved: .geometry.window_moved, geometry: .geometry})' "$ev"/0*.json >"$ev/results.json"
jq -r '.[] | "\(.tag)\t\(.pass)"' "$ev/results.json"
