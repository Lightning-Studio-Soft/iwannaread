#!/usr/bin/env bash
# Start or stop a desktop's real ScreenCast portal stack inside an isolated
# session that is already running (scripts/nested/session.sh for kwin/cosmic,
# scripts/gnome/session.sh for GNOME). Everything uses the session's private
# session bus and no system bus.
#
#   portals.sh start <kde|cosmic|gnome> <state-dir> <persist-dir>
#   portals.sh stop <state-dir>
#
# Started, in order, each logging to <state-dir>/portal-log/<name>.log:
#   pipewire, wireplumber (hardware monitors and logind disabled),
#   xdg-permission-store, the backend (xdg-desktop-portal-kde | -cosmic | -gnome),
#   the xdg-desktop-portal frontend (XDG_DESKTOP_PORTAL_DIR with only that
#   backend's .portal file and a portals.conf naming it).
#
# <persist-dir> plays the user's home: the portal processes get
# XDG_DATA_HOME=<persist-dir>/data, so the permission store database (where
# the frontend keeps restore data under the token) survives a restart of the
# compositor too. scripts/gnome/session.sh wipes its own data dir on start.
#
# Run inside `nix develop` (or `.#gnome`), from anywhere.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cmd=${1:?usage: portals.sh start|stop ...}

wait_for() { local deadline=$((SECONDS + $1)); shift; until "$@" >/dev/null 2>&1; do ((SECONDS >= deadline)) && return 1; sleep 0.1; done; }
# Store paths come from the system nixpkgs, as scripts/nested/session.sh does
# for the compositors, so each backend matches its compositor's build.
store_path() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -vE -- '-(man|dev|doc|lib|debug)$' | head -n1; }
has_name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner "string:$1" 2>/dev/null | grep -q 'boolean true'; }

case "$cmd" in
start)
  desk=${2:?desktop kde|cosmic|gnome}; state=${3:?state dir}; persist=${4:?persist dir}
  state=$(cd "$state" && pwd); mkdir -p "$persist/data/applications"; persist=$(cd "$persist" && pwd)
  # shellcheck disable=SC1091
  source "$state/env"
  # Refuse anything that looks like the live session.
  case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
  case "$DBUS_SESSION_BUS_ADDRESS" in *"$XDG_RUNTIME_DIR"* | *unix:path=/tmp/* | *unix:abstract=/tmp/*) ;; *) echo "refusing: DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS" >&2; exit 2 ;; esac
  case "$DBUS_SESSION_BUS_ADDRESS" in *"/run/user/"*) echo "refusing: live session bus" >&2; exit 2 ;; esac
  case "$DBUS_SYSTEM_BUS_ADDRESS" in */nonexistent/* | *"$XDG_RUNTIME_DIR"/system_bus) ;; *) echo "refusing: DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS" >&2; exit 2 ;; esac
  unset XDG_SESSION_ID XDG_SEAT XDG_VTNR

  XDP=$(store_path xdg-desktop-portal); PW=$(store_path pipewire); WP=$(store_path wireplumber)
  case "$desk" in
  kde) BACKEND=$(store_path kdePackages.xdg-desktop-portal-kde); bname=kde; bexe=$BACKEND/libexec/xdg-desktop-portal-kde; current=KDE ;;
  cosmic) BACKEND=$(store_path xdg-desktop-portal-cosmic); bname=cosmic; bexe=$BACKEND/libexec/xdg-desktop-portal-cosmic; current=COSMIC ;;
  gnome) BACKEND=$(store_path xdg-desktop-portal-gnome); bname=gnome; bexe=$BACKEND/libexec/xdg-desktop-portal-gnome; current=GNOME ;;
  *) echo "unknown desktop $desk" >&2; exit 2 ;;
  esac
  export XDG_CURRENT_DESKTOP=$current
  export XDG_DATA_HOME=$persist/data
  export PIPEWIRE_RUNTIME_DIR=$XDG_RUNTIME_DIR
  # Keep every log in the state dir: Qt programs (xdg-desktop-portal-kde) and
  # PipeWire otherwise write to the host user journal when stderr is not a tty.
  export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false
  log=$state/portal-log; mkdir -p "$log"
  : >"$state/portal-pids"
  bg() { local name=$1; shift; "$@" >>"$log/$name.log" 2>&1 & echo "$! $name" >>"$state/portal-pids"; }

  # WirePlumber must never open the host's ALSA cards, cameras or Bluetooth,
  # nor follow the real login session's seat state.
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
    support.logind = disabled
  }
}
WPCONF
  bg pipewire "$PW/bin/pipewire"
  wait_for 10 test -S "$XDG_RUNTIME_DIR/pipewire-0" || { echo "pipewire did not start; see $log/pipewire.log" >&2; exit 1; }
  bg wireplumber "$WP/bin/wireplumber"
  bg permission-store "$XDP/libexec/xdg-permission-store" --replace
  wait_for 10 has_name org.freedesktop.impl.portal.PermissionStore || { echo "permission store did not start" >&2; exit 1; }

  # The app id the client registers through org.freedesktop.host.portal.Registry:
  # GIO must find a desktop file whose Exec binary exists.
  printf '[Desktop Entry]\nType=Application\nName=iwannaread portal window spike\nExec=%s\nNoDisplay=true\n' \
    "$here/../target/release/iwr-portal-window" >"$persist/data/applications/io.github.iwannaread.PortalWindow.desktop"

  case "$desk" in
  kde)
    # Debug output of the screencast code; Qt talks Wayland to the nested KWin.
    QT_QPA_PLATFORM=wayland QT_LOGGING_RULES='org.freedesktop.impl.portal.desktop.kde*.debug=true;xdp-kde*.debug=true' \
      bg backend "$bexe" ;;
  cosmic)
    # xdg-desktop-portal-cosmic always adds a tracing-journald layer when the
    # journal socket answers (src/main.rs:343), so it would log into the host
    # user journal. Hide the socket; its log still goes to stderr.
    RUST_LOG=${RUST_LOG:-xdg_desktop_portal_cosmic=debug,info} \
      bg backend bwrap --dev-bind / / --tmpfs /run/systemd/journal -- "$bexe"
      # Record the program inside bwrap too, so `stop` kills it first (bwrap then
      # exits; --die-with-parent would kill it as soon as this script exits).
      bw=$(tail -n1 "$state/portal-pids" | cut -d' ' -f1)
      wait_for 5 pgrep -P "$bw"
      echo "$(pgrep -P "$bw" | head -n1) backend-in-bwrap" >>"$state/portal-pids" ;;
  gnome)
    # libgxdp only opens its dialogs when XDG_SESSION_TYPE=wayland and GDK_BACKEND
    # is unset or exactly "wayland" (the host shell exports "wayland,x11").
    XDG_SESSION_TYPE=wayland GDK_BACKEND=wayland G_MESSAGES_DEBUG=all bg backend "$bexe" --verbose ;;
  esac
  wait_for 20 has_name "org.freedesktop.impl.portal.desktop.$bname" ||
    { echo "backend did not take org.freedesktop.impl.portal.desktop.$bname; see $log/backend.log" >&2; exit 1; }

  pdir=$state/portal-dir; rm -rf "$pdir"; mkdir -p "$pdir"
  install -m 644 "$BACKEND/share/xdg-desktop-portal/portals/$bname.portal" "$pdir/$bname.portal"
  lc=$(tr '[:upper:]' '[:lower:]' <<<"$current")
  printf '[preferred]\ndefault=%s\norg.freedesktop.impl.portal.ScreenCast=%s\n' "$bname" "$bname" >"$pdir/$lc-portals.conf"
  cp "$pdir/$lc-portals.conf" "$pdir/portals.conf"
  XDG_DESKTOP_PORTAL_DIR=$pdir bg frontend "$XDP/libexec/xdg-desktop-portal" --verbose --replace
  wait_for 20 has_name org.freedesktop.portal.Desktop || { echo "frontend did not start; see $log/frontend.log" >&2; exit 1; }
  {
    echo "export XDG_CURRENT_DESKTOP=$current"
    echo "export PIPEWIRE_RUNTIME_DIR=$XDG_RUNTIME_DIR"
    echo "export IWR_PORTAL_DATA=$persist/data"
  } >"$state/portal-env"
  {
    echo "xdg-desktop-portal: $XDP"
    echo "backend: $BACKEND"
    echo "pipewire: $PW"
    echo "wireplumber: $WP"
    echo "XDG_CURRENT_DESKTOP=$current"
    echo "DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS"
    echo "DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
    echo "XDG_DATA_HOME (portal processes)=$XDG_DATA_HOME"
    echo "portals.conf:"; sed 's/^/  /' "$pdir/portals.conf"
  } >"$state/portal-versions.txt"
  echo "portal stack ($desk) ready: $(awk '{print $2"="$1}' "$state/portal-pids" | tr '\n' ' ')"
  ;;
stop)
  state=${2:?state dir}
  if [ -f "$state/portal-pids" ]; then
    tac "$state/portal-pids" | while read -r p _; do kill "$p" 2>/dev/null || true; done
    for _ in $(seq 30); do
      alive=0
      while read -r p _; do kill -0 "$p" 2>/dev/null && alive=1; done <"$state/portal-pids"
      [ "$alive" = 0 ] && break
      sleep 0.1
    done
    tac "$state/portal-pids" | while read -r p _; do kill -9 "$p" 2>/dev/null || true; done
    rm -f "$state/portal-pids"
  fi
  ;;
*) echo "usage: portals.sh start|stop ..." >&2; exit 2 ;;
esac
