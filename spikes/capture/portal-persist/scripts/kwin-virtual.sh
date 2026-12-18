#!/usr/bin/env bash
# Headless KWin (virtual backend, OpenGL on the GPU render node) with the same
# isolation as scripts/nested/session.sh. Run inside `nix develop`.
#
#   kwin-virtual.sh start <number> <state-dir>     # runtime dir $IWR_RT_BASE/iwr-rt<number> (scripts/rt.sh)
#   kwin-virtual.sh stop <state-dir>
#   source <state-dir>/env                         # same variables as session.sh writes
#
# Why not `scripts/nested/session.sh start kwin`: that KWin runs on Xvfb with the
# x11-windowed backend, which composites with QPainter because Xvfb has no DRI3.
# KWin refuses every screencast unless it composites with OpenGL
# (kwin 6.7.5 src/plugins/screencast/screencastmanager.cpp:43-58, "Unsupported
# compositing type"), so xdg-desktop-portal-kde can never stream a window there.
# The virtual backend opens the first DRM render node (renderD128) for EGL, like
# headless sway, and never a primary node, libinput or a logind session
# (src/main_wayland.cpp:544-553: Session::Type::Noop).
#
# Every executable that needs a restricted KWin interface gets a .desktop file
# in the scratch XDG_DATA_HOME before KWin starts (KWin looks them up through
# KSycoca by the client's executable path):
#   iwr-wl-input            org_kde_kwin_fake_input (injected clicks)
#   xdg-desktop-portal-kde  its own file: fake input, plasma window management,
#                           zkde_screencast_unstable_v1
#   iwr-kwin-shot           D-Bus org.kde.KWin.ScreenShot2 (screenshots)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
cmd=${1:?usage: kwin-virtual.sh start|stop ...}
wait_for() { local deadline=$((SECONDS + $1)); shift; until "$@" >/dev/null 2>&1; do ((SECONDS >= deadline)) && return 1; sleep 0.1; done; }
store_path() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -v -- '-man$' | head -n1; }

case "$cmd" in
start)
  num=${2:?number}; state=${3:?state dir}
  mkdir -p "$state"/{cfg,data/applications,state,cache,log}
  state=$(cd "$state" && pwd)
  # shellcheck source=../../../../scripts/rt.sh
  source "$repo/scripts/rt.sh"
  rt=$(iwr_rt_dir "$num") || exit 1
  if [ -S "$rt/wayland-kwin" ] && WAYLAND_DISPLAY=wayland-kwin XDG_RUNTIME_DIR=$rt timeout 3 wayland-info >/dev/null 2>&1; then
    echo "$rt is in use by a running compositor; stop it or pick another number" >&2; exit 1
  fi
  rm -rf "$rt"; mkdir -p "$(dirname "$rt")"; mkdir -m 700 "$rt"
  export XDG_RUNTIME_DIR=$rt XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data \
    XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache
  unset WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
  # Qt logs to the host user journal when stderr is not a tty; keep it in the log file.
  export QT_FORCE_STDERR_LOGGING=1
  pids=()
  started_ok=0
  trap '[ "$started_ok" = 1 ] || for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done' EXIT
  # The private daemon must not even inherit the live bus addresses.
  export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
  dbus_out=$(env -u DBUS_SESSION_BUS_ADDRESS dbus-daemon --config-file="$repo/scripts/nested/dbus-session.conf" --fork --print-address=1 --print-pid=1)
  DBUS_SESSION_BUS_ADDRESS=$(sed -n 1p <<<"$dbus_out"); export DBUS_SESSION_BUS_ADDRESS
  pids+=("$(sed -n 2p <<<"$dbus_out")")

  apps=$XDG_DATA_HOME/applications
  printf '[Desktop Entry]\nType=Application\nName=iwannaread test input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
    "$repo/target/debug/iwr-wl-input" >"$apps/iwr-wl-input.desktop"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread KWin screenshot\nExec=%s\nNoDisplay=true\nX-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2\n' \
    "$here/../target/release/iwr-kwin-shot" >"$apps/iwr-kwin-shot.desktop"
  xdpk=$(store_path kdePackages.xdg-desktop-portal-kde)
  install -m 644 "$xdpk/share/applications/org.freedesktop.impl.portal.desktop.kde.desktop" "$apps/"
  "$(store_path kdePackages.kservice)/bin/kbuildsycoca6" --noincremental >"$state/log/kbuildsycoca.log" 2>&1 || true
  printf '[Daemon]\nAutolock=false\nLockOnResume=false\nTimeout=0\n' >"$XDG_CONFIG_HOME/kscreenlockerrc"
  bin=$(store_path kdePackages.kwin)/bin/kwin_wayland
  "$bin" --virtual --socket wayland-kwin --no-lockscreen --width 1280 --height 800 \
    >"$state/log/compositor.log" 2>&1 &
  pids+=($!)
  wait_for 30 test -S "$rt/wayland-kwin" || { echo "no socket; see $state/log/compositor.log" >&2; exit 1; }
  wait_for 30 env WAYLAND_DISPLAY=wayland-kwin wayland-info ||
    { echo "compositor not answering; see $state/log/compositor.log" >&2; exit 1; }
  {
    echo "export COMPOSITOR=kwin-virtual"
    echo "export XDG_RUNTIME_DIR=$rt"
    echo "export XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache"
    echo "export WAYLAND_DISPLAY=wayland-kwin"
    echo "export IWR_XVFB_DISPLAY="
    echo "export DBUS_SESSION_BUS_ADDRESS='$DBUS_SESSION_BUS_ADDRESS'"
    echo "export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
    echo "export QT_FORCE_STDERR_LOGGING=1"
    echo "unset XDG_SESSION_ID"
    echo "unset DISPLAY"
  } >"$state/env"
  printf '%s\n' "${pids[@]}" >"$state/pids"
  started_ok=1
  echo "kwin (virtual) ready: WAYLAND_DISPLAY=wayland-kwin XDG_RUNTIME_DIR=$rt"
  ;;
stop)
  state=${2:?state dir}
  if [ -f "$state/pids" ]; then
    tac "$state/pids" | while read -r p; do kill "$p" 2>/dev/null || true; done
    sleep 0.5
    tac "$state/pids" | while read -r p; do kill -9 "$p" 2>/dev/null || true; done
    rm -f "$state/pids"
  fi
  ;;
*) echo "usage: kwin-virtual.sh start|stop ..." >&2; exit 2 ;;
esac
