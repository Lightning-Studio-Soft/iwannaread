#!/usr/bin/env bash
# An isolated X11 session for the X11 capture tests: Xvfb on :N with an
# optional window manager (openbox), its own runtime dir and no session bus.
#
#   scripts/x11/session.sh start <display> <state-dir> [openbox|none] [WxH] [dpi]
#   source <state-dir>/env          # DISPLAY=:N, XDG_RUNTIME_DIR, no WAYLAND_DISPLAY
#   scripts/x11/session.sh stop <state-dir>
#
# Refuses display 0 and displays already in use. Xvfb listens only on its
# abstract socket here (/tmp/.X11-unix is read-only): clients use libxcb.
# `dpi` sets Xft.dpi in the root's RESOURCE_MANAGER (192 is scale 2).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
source "$here/../rt.sh"
cmd=${1:?start|stop}
case "$cmd" in
start)
  n=${2:?display}; state=${3:?state dir}; wm=${4:-openbox}; size=${5:-1600x1000}; dpi=${6:-}
  [ "$n" != 0 ] || { echo "refusing display :0 (the live desktop)" >&2; exit 2; }
  if xwininfo -display ":$n" -root >/dev/null 2>&1; then
    echo "display :$n is already in use" >&2; exit 2
  fi
  mkdir -p "$state"
  state=$(cd "$state" && pwd)
  rt=$(iwr_rt_dir "$n")
  mkdir -p "$rt"; chmod 700 "$rt"
  # -noreset: Xvfb otherwise resets when its last client leaves, and a client
  # connecting during the reset fails ("Failed to open the display").
  # -wr: a white root, so masked (black) areas stand out in evidence.
  Xvfb ":$n" -screen 0 "${size}x24" -wr -noreset -nolisten tcp -nolisten unix +extension Composite \
    +extension DAMAGE +extension MIT-SHM +extension RANDR +extension X-Resource \
    >"$state/xvfb.log" 2>&1 &
  echo $! >"$state/xvfb.pid"
  for _ in $(seq 100); do
    xwininfo -display ":$n" -root >/dev/null 2>&1 && break
    sleep 0.1
  done
  xwininfo -display ":$n" -root >/dev/null 2>&1 || { echo "Xvfb :$n did not start" >&2; cat "$state/xvfb.log" >&2; kill "$(cat "$state/xvfb.pid")"; exit 1; }
  if [ -n "$dpi" ]; then
    DISPLAY=":$n" xprop -root -f RESOURCE_MANAGER 8s -set RESOURCE_MANAGER "$(printf 'Xft.dpi:\t%s\n' "$dpi")"
  fi
  {
    echo "export DISPLAY=:$n"
    echo "export XDG_RUNTIME_DIR=$rt"
    echo "unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE NIRI_SOCKET"
    echo "export IWR_X11_STATE=$state"
  } >"$state/env"
  if [ "$wm" = openbox ]; then
    mkdir -p "$state/home"
    env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS DISPLAY=":$n" XDG_RUNTIME_DIR="$rt" \
      HOME="$state/home" XDG_CONFIG_HOME="$state/home/.config" \
      "${IWR_OPENBOX:-openbox}" --sm-disable >"$state/wm.log" 2>&1 &
    echo $! >"$state/wm.pid"
    # Up once it names itself on the root (EWMH).
    for _ in $(seq 100); do
      DISPLAY=":$n" xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id' && break
      sleep 0.1
    done
    DISPLAY=":$n" xprop -root _NET_SUPPORTING_WM_CHECK | grep -q 'window id' || { echo "openbox did not start" >&2; cat "$state/wm.log" >&2; }
  fi
  echo "X11 session :$n up (wm $wm, $size${dpi:+, Xft.dpi $dpi}); source $state/env"
  ;;
stop)
  state=${2:?state dir}
  for p in wm xvfb; do
    if [ -f "$state/$p.pid" ]; then
      kill "$(cat "$state/$p.pid")" 2>/dev/null || true
      rm -f "$state/$p.pid"
    fi
  done
  ;;
*) echo "usage: $0 start|stop ..." >&2; exit 2 ;;
esac
