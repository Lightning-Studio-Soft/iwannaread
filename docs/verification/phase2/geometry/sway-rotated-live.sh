#!/usr/bin/env bash
# Rotated outputs on nested headless sway (docs/phase2/geometry.md "Live:
# rotated outputs on nested sway"). HEADLESS-1 (1280x800) turned 90 and then
# 270 degrees, a Wayland game (iwr-stimulus) windowed and fullscreen on it,
# then an X11 game the same way at 270; then a second output, HEADLESS-2
# (1920x1080 at 1280,0) turned 90 degrees next to an unrotated HEADLESS-1,
# the game windowed and fullscreen on it. Per phase, sway-lib.sh's sample,
# including Frame::to_logical of a box in the frame (map-check.sh).
#
# Run from the repo root inside `nix develop`, after
#   cargo build -p iwr-capture-probe -p iwr-stimulus
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml --bin x11-game
#
#   bash docs/verification/phase2/geometry/sway-rotated-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
x11game=$root/spikes/geometry/target/release/x11-game
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-rotated-sway-$disp
rm -rf "$state"
IWR_SWAY_OUTPUTS=2 "$root/spikes/geometry/scripts/session-xw.sh" sway "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "${IWR_XWAYLAND_DISPLAY:-}" in ""|:0) export DISPLAY= ;; *) export DISPLAY=$IWR_XWAYLAND_DISPLAY ;; esac
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
# shellcheck disable=SC1091
source "$root/docs/verification/phase2/geometry/sway-lib.sh"
cat /proc/loadavg >"$out/loadavg-start.txt"
swaymsg -t get_version >"$out/sway-version.json"
swaymsg -q "floating_maximum_size -1 x -1"
# One output first: HEADLESS-2 off until the two-output part.
swaymsg -q "output HEADLESS-2 disable"; swaymsg -q "focus output HEADLESS-1"; sleep 0.5

T="iwr rotated game"
sel="[title=\"^$T\$\"]"
swaymsg -q "for_window $sel floating enable"
"$bin/iwr-stimulus" --title "$T" --size 600x400 --animate-fps 5 >"$out/game.jsonl" 2>"$out/game.stderr" &
pids+=($!)
wait_window "$T" || { echo "the game never mapped"; exit 1; }
sleep 1

for tr in 90 270; do
  swaymsg -q "output HEADLESS-1 transform $tr"; sleep 1
  size_content "$T" 600 400; swaymsg -q "$sel move absolute position 100 300"; sample "rot$tr-windowed" "$T"
  swaymsg -q "$sel fullscreen enable"; sample "rot$tr-fullscreen" "$T"
  swaymsg -q "$sel fullscreen disable"; sleep 0.5
done

# An X11 game on the 270-degree output.
X=iwr-game-x11
if [ -n "$DISPLAY" ] && [ -x "$x11game" ] && xwayland_ready; then
  swaymsg -q "for_window [title=\"^$X\$\"] floating enable"
  "$x11game" --name "$X" --size 500x300 --pos 60,500 >"$out/x11-game.jsonl" 2>&1 &
  xp=$!; pids+=($xp)
  if wait_window "$X"; then
    sleep 1
    size_content "$X" 500 300; swaymsg -q "[title=\"^$X\$\"] move absolute position 150 600"; sample rot270-x11-windowed "$X" x11
    swaymsg -q "[title=\"^$X\$\"] fullscreen enable"; sample rot270-x11-fullscreen "$X" x11
    swaymsg -q "[title=\"^$X\$\"] fullscreen disable"; sleep 0.5
  else
    echo "the X11 game never mapped" | tee "$out/x11-skipped.txt"
  fi
  kill "$xp" 2>/dev/null; sleep 0.5
else
  echo "no XWayland ($DISPLAY) or x11-game: X11 phases skipped" | tee "$out/x11-skipped.txt"
fi

# Two outputs: HEADLESS-1 unrotated, HEADLESS-2 1920x1080 turned 90 (1080x1920 logical) at 1280,0.
swaymsg -q "output HEADLESS-1 transform normal"
swaymsg -q "output HEADLESS-2 enable resolution 1920x1080 position 1280 0 transform 90"; sleep 1
swaymsg -q "$sel move container to output HEADLESS-2"; sleep 0.5
size_content "$T" 600 400; swaymsg -q "$sel move absolute position 1500 700"; sample two-rot90-windowed "$T"
swaymsg -q "$sel fullscreen enable"; sample two-rot90-fullscreen "$T"
swaymsg -q "$sel fullscreen disable"; sleep 0.5

cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
echo done
