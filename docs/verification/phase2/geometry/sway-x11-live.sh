#!/usr/bin/env bash
# An X11 game (spikes/geometry x11-game, standing in for a Wine game) under
# nested headless sway's XWayland (docs/phase2/geometry.md "Live: XWayland
# on nested sway"): windowed and fullscreen at scale 1, then at scale 2.
# Per phase, sway-lib.sh's sample (sway's rectangle, a screenshot, a fresh
# capture session's Frame::geometry, Frame::to_logical of a box) plus the
# XWayland provider's own answer.
#
# Run from the repo root inside `nix develop`, after
#   cargo build -p iwr-capture-probe
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml --bin x11-game
#
#   bash docs/verification/phase2/geometry/sway-x11-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
x11game=$root/spikes/geometry/target/release/x11-game
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-x11-sway-$disp
rm -rf "$state"
"$root/spikes/geometry/scripts/session-xw.sh" sway "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "${IWR_XWAYLAND_DISPLAY:-}" in ""|:0) echo "no XWayland for this session (see $out/session-start.log)" | tee "$out/x11-skipped.txt"; exit 1 ;; esac
export DISPLAY=$IWR_XWAYLAND_DISPLAY
echo "XWayland on $DISPLAY" | tee "$out/xwayland.txt"
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
# shellcheck disable=SC1091
source "$root/docs/verification/phase2/geometry/sway-lib.sh"
cat /proc/loadavg >"$out/loadavg-start.txt"
swaymsg -t get_version >"$out/sway-version.json"
swaymsg -q "floating_maximum_size -1 x -1"

xwayland_ready || { echo "XWayland's window manager never came up" | tee "$out/x11-skipped.txt"; exit 1; }
X=iwr-game-x11
sel="[title=\"^$X\$\"]"
swaymsg -q "for_window $sel floating enable"
"$x11game" --name "$X" --size 800x500 --pos 100,80 >"$out/x11-game.jsonl" 2>"$out/x11-game.stderr" &
pids+=($!)
wait_window "$X" || { echo "the X11 game never mapped" | tee "$out/x11-skipped.txt"; exit 1; }
sleep 1
"$bin/iwr-capture-probe" geometry --title "$X" >"$out/x11-chain.json" 2>&1
xwininfo -root -tree | grep -F "$X" >"$out/xwininfo.txt" 2>&1

# ---- scale 1 ----
size_content "$X" 800 500; swaymsg -q "$sel move absolute position 100 80"; sample x11-s1-windowed "$X" x11
swaymsg -q "$sel fullscreen enable"; sample x11-s1-fullscreen "$X" x11
swaymsg -q "$sel fullscreen disable"; sleep 0.5
# ---- scale 2 (sway scales X11 apps: the X window keeps its X size) ----
swaymsg -q "output HEADLESS-1 scale 2"; sleep 1
size_content "$X" 400 250; swaymsg -q "$sel move absolute position 50 40"; sample x11-s2-windowed "$X" x11
swaymsg -q "$sel fullscreen enable"; sample x11-s2-fullscreen "$X" x11
swaymsg -q "$sel fullscreen disable"; sleep 0.5

cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
echo done
