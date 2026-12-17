#!/usr/bin/env bash
# Headless sway + a complete private portal stack, never touching the live
# session: private D-Bus, PipeWire, WirePlumber, xdg-permission-store,
# xdg-desktop-portal-wlr and the xdg-desktop-portal frontend. Run inside
# `nix develop`, from the repo root.
#
#   spikes/capture/portal/scripts/stack.sh start <state-dir> <display-number> <chooser: none|simple> [persist: permanent|transient|unset]
#   source <state-dir>/env            # WAYLAND_DISPLAY, XDG_RUNTIME_DIR, DBUS_SESSION_BUS_ADDRESS, ...
#   spikes/capture/portal/scripts/stack.sh stop <state-dir>
#
# The state dir keeps $XDG_DATA_HOME (the permission store DB with restore
# data lives in $XDG_DATA_HOME/flatpak/db/screencast) across stop/start, so a
# restore token survives a full restart of sway and every portal daemon.
# The persist argument becomes xdpw's XDPW_PERSIST_MODE ("unset" removes it).
# Env knob: IWR_CHOOSER_PICK (see chooser.sh).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
cmd=${1:?start|stop}; state=${2:?state dir}

store_path() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -vE -- '-(man|dev|doc|lib|debug)$' | head -n1; }
wait_for() { local deadline=$((SECONDS + $1)); shift; until "$@" >/dev/null 2>&1; do ((SECONDS >= deadline)) && return 1; sleep 0.1; done; }

case "$cmd" in
start)
  disp=${3:?display number}; chooser=${4:?chooser type none|simple}; persist=${5:-permanent}
  mkdir -p "$state"/log; state=$(cd "$state" && pwd)
  "$repo/scripts/nested/session.sh" start sway "$disp" "$state" >/dev/null
  # shellcheck disable=SC1091
  source "$state/env"
  export XDG_CURRENT_DESKTOP=sway
  # Own private session bus (self-contained config; never the live bus) and no
  # system bus at all, so nothing here can reach the real logind, rtkit, etc.
  export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/portal-bus"
  export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
  unset XDG_SESSION_ID
  pw=$(store_path pipewire); wp=$(store_path wireplumber)
  xdp=$(store_path xdg-desktop-portal); xdpw=$(store_path xdg-desktop-portal-wlr)
  export IWR_LSWT="$(store_path lswt)/bin/lswt" IWR_JQ="$(command -v jq)"
  export IWR_CHOOSER_LOG="$state/log/chooser.log"
  : >"$state/portal-pids"
  bg() { local name=$1; shift; "$@" >"$state/log/$name.log" 2>&1 & echo $! >>"$state/portal-pids"; }

  bg dbus dbus-daemon --config-file="$here/session-bus.conf" --address="$DBUS_SESSION_BUS_ADDRESS" --nofork
  wait_for 10 test -S "$XDG_RUNTIME_DIR/portal-bus"
  # WirePlumber must not enumerate the host's real ALSA, V4L2, libcamera or
  # BlueZ devices (with the default profile it does, even in a private session).
  mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
  cat >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/90-iwr-no-hardware.conf" <<'WPCONF'
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
  }
}
WPCONF
  # A .desktop file so the client can register its app id with the frontend
  # (org.freedesktop.host.portal.Registry refuses ids GIO cannot load, and GIO
  # skips desktop files whose Exec binary is not found, hence the absolute path).
  mkdir -p "$XDG_DATA_HOME/applications"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread portal spike\nExec=%s\nNoDisplay=true\n' "$repo/spikes/capture/portal/target/release/portal-persist" \
    >"$XDG_DATA_HOME/applications/io.github.iwannaread.Spike.desktop"
  bg pipewire "$pw/bin/pipewire"
  wait_for 10 test -S "$XDG_RUNTIME_DIR/pipewire-0"
  bg wireplumber "$wp/bin/wireplumber"
  bg permission-store "$xdp/libexec/xdg-permission-store" --replace

  # xdg-desktop-portal-wlr: config from $XDG_CONFIG_HOME, persistence from the env.
  mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal-wlr"
  {
    echo "[screencast]"
    echo "chooser_type=$chooser"
    [ "$chooser" = simple ] && echo "chooser_cmd=$here/chooser.sh"
    echo "output_name=HEADLESS-1"
  } >"$XDG_CONFIG_HOME/xdg-desktop-portal-wlr/config"
  if [ "$persist" = unset ]; then
    bg xdpw env -u XDPW_PERSIST_MODE "$xdpw/libexec/xdg-desktop-portal-wlr" -l DEBUG -r
  else
    bg xdpw env XDPW_PERSIST_MODE="$persist" "$xdpw/libexec/xdg-desktop-portal-wlr" -l DEBUG -r
  fi
  wait_for 10 sh -c "dbus-send --bus=$DBUS_SESSION_BUS_ADDRESS --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner string:org.freedesktop.impl.portal.desktop.wlr | grep -q 'boolean true'"
  # Evidence: the XDPW_* variables xdpw really runs with.
  tr '\0' '\n' <"/proc/$(tail -n1 "$state/portal-pids")/environ" 2>/dev/null | grep '^XDPW' >"$state/xdpw-environ.txt" || true

  # Frontend: XDG_DESKTOP_PORTAL_DIR holds both the backend .portal files and
  # the portals.conf (all other config dirs are then ignored).
  pdir="$state/portals"; mkdir -p "$pdir"
  install -m 644 "$xdpw/share/xdg-desktop-portal/portals/wlr.portal" "$pdir/wlr.portal"
  printf '[preferred]\ndefault=wlr\norg.freedesktop.impl.portal.ScreenCast=wlr\norg.freedesktop.impl.portal.Screenshot=wlr\n' >"$pdir/sway-portals.conf"
  XDG_DESKTOP_PORTAL_DIR="$pdir" bg frontend "$xdp/libexec/xdg-desktop-portal" --verbose --replace
  wait_for 15 sh -c "dbus-send --bus=$DBUS_SESSION_BUS_ADDRESS --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner string:org.freedesktop.portal.Desktop | grep -q 'boolean true'" \
    || { echo "frontend did not come up; see $state/log/frontend.log" >&2; exit 1; }
  {
    echo "export DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS"
    echo "export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
    echo "unset XDG_SESSION_ID"
    echo "export XDG_CURRENT_DESKTOP=sway"
    echo "export PIPEWIRE_RUNTIME_DIR=$XDG_RUNTIME_DIR"
  } >>"$state/env"
  echo "portal stack ready: sway + dbus + pipewire + wireplumber + permission-store + xdpw($chooser) + frontend"
  ;;
stop)
  state=$(cd "$state" && pwd)
  if [ -f "$state/portal-pids" ]; then
    tac "$state/portal-pids" | while read -r p; do kill "$p" 2>/dev/null || true; done
    sleep 0.5
    tac "$state/portal-pids" | while read -r p; do kill -9 "$p" 2>/dev/null || true; done
    rm -f "$state/portal-pids"
  fi
  "$repo/scripts/nested/session.sh" stop "$state"
  ;;
*) echo "usage: stack.sh start|stop ..." >&2; exit 2 ;;
esac
