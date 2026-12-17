#!/usr/bin/env bash
# Which X11 window manager does each compositor's XWayland run? The overlay uses
# the EWMH WM name to decide whether X root coordinates can be trusted
# (xwayland-satellite, used by niri, puts every window at 0,0). Run from the
# repo root inside `nix develop`. Writes docs/verification/phase0/geometry/x11-wm-names.jsonl.
set -uo pipefail
B=spikes/geometry/target/release
out=docs/verification/phase0/geometry/x11-wm-names.jsonl
: >"$out"
for pair in cosmic:120 kwin:121 sway:122 niri:123; do
  comp=${pair%%:*}; disp=${pair##*:}; state=.cache/s5-wm/$comp
  rm -rf "$state"
  spikes/geometry/scripts/session-xw.sh "$comp" "$disp" "$state" >/dev/null || continue
  (
    source "$state/env"
    DISPLAY=$IWR_XWAYLAND_DISPLAY xdotool sleep 60 & keep=$!
    sleep 2
    DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-game" --pos 300,200 >/dev/null 2>&1 & game=$!
    sleep 3
    g=$(DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-geom")
    jq -c --arg comp "$comp" '{compositor:$comp, wm_name, x, y, w, h}' <<<"$g" | tee -a "$out"
    kill $game $keep
  )
  scripts/nested/session.sh stop "$state"
done
