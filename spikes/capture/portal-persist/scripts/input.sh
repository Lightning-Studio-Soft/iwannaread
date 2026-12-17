#!/usr/bin/env bash
# Injected input for the picker, per desktop, inside an isolated session.
#   input.sh <kde|cosmic|gnome> <state-dir> start|stop
#   input.sh <kde|cosmic|gnome> <state-dir> move X Y
#   input.sh <kde|cosmic|gnome> <state-dir> click X Y
# kde:    one persistent org_kde_kwin_fake_input device (target/debug/iwr-wl-input,
#         registered for KWin by scripts/nested/session.sh) fed through a FIFO.
# cosmic: xdotool on the session's private Xvfb (the nested cosmic-comp window
#         is 1280x800 at 0,0, so output and X coordinates are the same).
# gnome:  Mutter's own virtual pointer (scripts/gnome/input.sh).
# Coordinates are output (logical) pixels.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
desk=${1:?desktop}; state=$(cd "${2:?state dir}" && pwd); cmd=${3:?command}
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
fifo=$state/input.fifo
kde_send() { [ -p "$fifo" ] || { echo "input not started" >&2; exit 1; }; echo "$*" >"$fifo"; }
case "$desk:$cmd" in
kde:start)
  rm -f "$fifo"; mkfifo "$fifo"
  # A holder keeps the FIFO open between commands, so the driver never sees EOF.
  sleep infinity >"$fifo" 2>/dev/null </dev/null &
  echo $! >"$state/input-holder.pid"
  "$repo/target/debug/iwr-wl-input" 1280 800 <"$fifo" >>"$state/input.log" 2>&1 &
  echo $! >"$state/input.pid"
  sleep 0.5
  kill -0 "$(cat "$state/input.pid")" || { echo "iwr-wl-input died; see $state/input.log" >&2; exit 1; } ;;
kde:stop)
  for f in input.pid input-holder.pid; do [ -f "$state/$f" ] && kill "$(cat "$state/$f")" 2>/dev/null; rm -f "$state/$f"; done
  rm -f "$fifo" ;;
kde:move) kde_send move "$4" "$5"; sleep 0.15 ;;
kde:click)
  # Nudge first: a compositor re-picks the surface under the pointer only on motion.
  kde_send move $(($4 + 3)) $(($5 + 3)); sleep 0.15
  kde_send move "$4" "$5"; sleep 0.15
  kde_send down; sleep 0.1; kde_send up; sleep 0.2 ;;
cosmic:start | cosmic:stop | gnome:start | gnome:stop) ;;
cosmic:move) DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove "$4" "$5"; sleep 0.15 ;;
cosmic:click)
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove $(($4 + 3)) $(($5 + 3)); sleep 0.15
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove "$4" "$5"; sleep 0.15
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mousedown 1; sleep 0.1
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mouseup 1; sleep 0.2 ;;
gnome:move) "$repo/scripts/gnome/input.sh" "$state" move "$4" "$5" >/dev/null ;;
gnome:click) "$repo/scripts/gnome/input.sh" "$state" click "$4" "$5" >/dev/null; sleep 0.2 ;;
*) echo "unknown: $desk $cmd" >&2; exit 2 ;;
esac
