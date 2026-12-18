#!/usr/bin/env bash
# Start or stop an isolated, headless GNOME Shell (Mutter) session with
# XWayland, for tests and spikes. It never touches the live desktop.
# Run inside `nix develop .#gnome`.
#
#   scripts/gnome/session.sh start <display-number> <state-dir>
#   scripts/gnome/session.sh stop <state-dir>
#   source <state-dir>/env   # WAYLAND_DISPLAY, DISPLAY, XAUTHORITY, DBUS_SESSION_BUS_ADDRESS, ...
#   scripts/gnome/eval.sh <state-dir> 'global.display.focus_window?.title'
#   scripts/gnome/windows.sh <state-dir>          # focus + stacking, as JSON
#   scripts/gnome/input.sh <state-dir> click X Y  # real input via Mutter virtual devices
#   scripts/gnome/scale.sh <state-dir> 1.5        # monitor scale via DisplayConfig
#   scripts/gnome/shot.sh <state-dir> out.png
#   scripts/gnome/audit.sh <state-dir>            # prove no real-bus connections
#
# Environment knobs (read at start):
#   IWR_GNOME_SIZE      virtual monitor size, default 1920x1080
#   IWR_GNOME_FEATURES  Mutter experimental-features, comma separated, e.g.
#                       scale-monitor-framebuffer,xwayland-native-scaling (default: none).
#                       GNOME 48/49 only: Mutter 50 dropped both flags (always on).
#   IWR_GNOME_SHELL     gnome-shell binary to run (default: the one on PATH), so
#                       other GNOME releases can be tested with the same harness
#   IWR_GNOME_XSETTINGS gsd-xsettings binary (default: from the flake's nixpkgs);
#                       "none" to skip it
#   IWR_GNOME_MESA      Mesa store path matching IWR_GNOME_SHELL's nixpkgs. Needed for
#                       older releases: the host's /run/opengl-driver Mesa is built
#                       against a newer glibc. Also drops the dev shell's LD_LIBRARY_PATH
#                       for the compositor, XWayland and gsd-xsettings.
#
# Isolation, and why each piece exists:
#   * Own XDG_RUNTIME_DIR ($IWR_RT_BASE/iwr-rt<N>, default /tmp/iwr-<uid>), scratch XDG_* dirs and HOME,
#     GSETTINGS_BACKEND=keyfile: the user's dconf and config are never read or written.
#   * Own session bus and own (empty) "system" bus, both from bus.conf: GNOME
#     Shell cannot reach logind, the real session bus or any system service.
#     XDG_SESSION_ID/XDG_SEAT/XDG_VTNR are unset so nothing can even name the
#     real login session. Never point DBUS_SYSTEM_BUS_ADDRESS at
#     /run/dbus/system_bus_socket: a nested KWin once locked the real session
#     that way. scripts/gnome/audit.sh proves the isolation of a running session.
#   * Screen lock, lock screen and idle blanking are disabled in the scratch
#     settings, so long tests never blank or lock the virtual monitor.
#   * gnome-shell runs under bwrap with a private /tmp. Mutter insists on creating
#     /tmp/.X11-unix/X<n>, which is read-only in the agent sandbox, and its lock
#     files would otherwise land in the shared /tmp.
#   * Mutter always takes the lowest free X display from :0 (giving up after 50),
#     which would hijack DISPLAY=:0 for everything else in the sandbox: abstract
#     sockets are shared and libxcb tries them first. xwayland-display.c (an
#     LD_PRELOAD shim) calls libmutter's exported
#     meta_xwayland_override_display_number(N), so XWayland takes :N (and :N+1
#     for Mutter's private connection). X clients outside the bwrap reach it
#     through the abstract socket @/tmp/.X11-unix/X<N>.
#     The same shim makes sd_pid_get_user_unit() report "not systemd-managed"
#     inside the compositor, so GNOME 48/49 do not abort X11 setup in the
#     sandbox's transient scope and the shell never calls the real systemd
#     user manager. session.sh starts gsd-xsettings itself instead.
#   * --unsafe-mode (a hidden Mutter option) enables org.gnome.Shell.Eval and lets
#     any caller use org.gnome.Shell.Screenshot on this private bus.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
source "$here/../rt.sh"
cmd=${1:?usage: session.sh start|stop ...}

wait_for() { # wait_for <seconds> <test command...>
  local deadline=$((SECONDS + $1)); shift
  until "$@" >/dev/null 2>&1; do
    if ((SECONDS >= deadline)); then return 1; fi
    sleep 0.2
  done
}

case "$cmd" in
start)
  disp=${2:?display number}; state=${3:?state dir}
  size=${IWR_GNOME_SIZE:-1920x1080}
  features=${IWR_GNOME_FEATURES:-}
  shell_bin=${IWR_GNOME_SHELL:-$(command -v gnome-shell)}
  mkdir -p "$state"
  state=$(cd "$state" && pwd)
  rm -rf "${state:?}"/{cfg,data,state,cache,home,log}
  mkdir -p "$state"/{cfg/glib-2.0/settings,data,state,cache,home,log}
  rt=$(iwr_rt_dir "$disp") # short: Unix socket paths are limited to 108 bytes
  rm -rf "$rt"; mkdir -p -m 700 "$rt"
  echo "$rt" >"$state/rt"

  # GSettings for the scratch session (keyfile backend, no dconf).
  feat_list=""
  if [ -n "$features" ]; then
    feat_list=$(printf "'%s'," ${features//,/ }); feat_list=${feat_list%,}
  fi
  cat >"$state/cfg/glib-2.0/settings/keyfile" <<EOF
[org/gnome/mutter]
experimental-features=[$feat_list]

[org/gnome/desktop/interface]
enable-animations=false

[org/gnome/shell]
welcome-dialog-last-shown-version='999'

[org/gnome/desktop/notifications]
show-banners=false

[org/gnome/desktop/screensaver]
lock-enabled=false
idle-activation-enabled=false

[org/gnome/desktop/lockdown]
disable-lock-screen=true

[org/gnome/desktop/session]
idle-delay=uint32 0
EOF

  # Never inherit anything that points at the real login session or its buses.
  unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS \
    DBUS_SYSTEM_BUS_ADDRESS XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
  export XDG_RUNTIME_DIR=$rt XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data \
    XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache HOME=$state/home \
    GSETTINGS_BACKEND=keyfile XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland \
    XDG_SESSION_DESKTOP=gnome TMPDIR=$rt NO_AT_BRIDGE=1 \
    IWR_GNOME_SESSION=$rt # marker for `stop`; deliberately not written to the env file
  # Set before any daemon starts, so everything (including anything a bus might
  # spawn) inherits the private buses and never falls back to the real ones.
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$rt/bus DBUS_SYSTEM_BUS_ADDRESS=unix:path=$rt/system_bus
  pids=()
  # If anything below fails, stop whatever was already started (a failed start
  # used to leak its D-Bus daemons).
  cleanup_on_failure() {
    local rc=$?
    [ "$rc" -eq 0 ] && return
    echo "session start failed (rc=$rc); stopping what was started" >&2
    printf "%s\n" "${pids[@]}" >"$state/pids"
    "$0" stop "$state" >/dev/null 2>&1 || true
  }
  trap cleanup_on_failure EXIT

  dbus-daemon --config-file="$here/bus.conf" --address="unix:path=$rt/bus" --nofork \
    >"$state/log/session-bus.log" 2>&1 &
  pids+=($!)
  dbus-daemon --config-file="$here/bus.conf" --address="unix:path=$rt/system_bus" --nofork \
    >"$state/log/system-bus.log" 2>&1 &
  pids+=($!)
  wait_for 10 test -S "$rt/bus"
  wait_for 10 test -S "$rt/system_bus"

  # Graphics stack for a gnome-shell from another nixpkgs release (see IWR_GNOME_MESA).
  gl_env=()
  if [ -n "${IWR_GNOME_MESA:-}" ]; then
    gl_env=(-u LD_LIBRARY_PATH "GBM_BACKENDS_PATH=$IWR_GNOME_MESA/lib/gbm"
      "__EGL_VENDOR_LIBRARY_FILENAMES=$IWR_GNOME_MESA/share/glvnd/egl_vendor.d/50_mesa.json"
      "LIBGL_DRIVERS_PATH=$IWR_GNOME_MESA/lib/dri")
  fi
  shim=$state/xwayland-display.so
  # No -ldl: dlsym is in libc since glibc 2.34, and linking the dev shell's
  # libdl would stop older GNOME releases (other glibc) from loading the shim.
  cc -shared -fPIC -O2 -o "$shim" "$here/xwayland-display.c"
  # Mutter 48 does not create /tmp/.X11-unix itself (49+ do), so make it here.
  bwrap --dev-bind / / --tmpfs /tmp --perms 1777 --dir /tmp/.X11-unix --bind "$rt" "$rt" -- \
    env "${gl_env[@]}" LD_PRELOAD="$shim" IWR_XWAYLAND_DISPLAY="$disp" IWR_SD_NOT_MANAGED=1 \
    "$shell_bin" --wayland --headless --unsafe-mode --virtual-monitor "$size" \
    --wayland-display wayland-iwr >"$state/log/gnome-shell.log" 2>&1 &
  bw=$!
  pids+=($bw)
  # bwrap stays as the parent; record its child (the gnome-shell process) too.
  wait_for 10 pgrep -P "$bw" && pids+=($(pgrep -P "$bw" | head -n1))
  printf '%s\n' "${pids[@]}" >"$state/pids"

  # Wait for the socket, but give up at once if the compositor already exited.
  wait_for 60 sh -c "test -S '$rt/wayland-iwr' || ! kill -0 $bw" || true
  if ! test -S "$rt/wayland-iwr"; then
    echo "gnome-shell did not create its Wayland socket; see $state/log/gnome-shell.log" >&2
    exit 1
  fi
  evalq() { gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
    --method org.gnome.Shell.Eval "$1"; }
  if ! wait_for 60 sh -c "gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
       --method org.gnome.Shell.Eval 'global.context.unsafe_mode' | grep -q \"(true, 'true')\""; then
    echo "org.gnome.Shell.Eval is not available (unsafe mode off?); see $state/log/gnome-shell.log" >&2
    exit 1
  fi
  # GNOME starts in the overview; leave it so windows map onto the workspace.
  wait_for 30 sh -c "gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
       --method org.gnome.Shell.Eval 'Main.layoutManager._startingUp' | grep -q \"(true, 'false')\"" || true
  evalq 'Main.overview.hide(); true' >/dev/null
  wait_for 10 sh -c "gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
       --method org.gnome.Shell.Eval 'Main.overview.visible' | grep -q \"(true, 'false')\"" || true

  # XWayland display chosen by Mutter, e.g. "Using public X11 display :110, (using :111 ...)".
  xdisp=$(sed -nE 's/.*Using public X11 display (:[0-9]+).*/\1/p' "$state/log/gnome-shell.log" | head -n1)
  if [ -z "$xdisp" ]; then
    echo "no XWayland display in the log; see $state/log/gnome-shell.log" >&2
    exit 1
  fi
  if [ "$xdisp" != ":$disp" ]; then
    echo "warning: Mutter chose X display $xdisp instead of :$disp (stale socket?)" >&2
  fi
  xauth=$(ls "$rt"/.mutter-Xwaylandauth.* 2>/dev/null | head -n1 || true)
  # XWayland may be started on demand: the first X client starts it.
  wait_for 30 env DISPLAY="$xdisp" XAUTHORITY="$xauth" xwininfo -root || {
    echo "XWayland on $xdisp did not answer; see $state/log/gnome-shell.log" >&2
    exit 1
  }
  {
    echo "export COMPOSITOR=gnome-shell"
    echo "export XDG_RUNTIME_DIR=$rt"
    echo "export XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache"
    echo "export GSETTINGS_BACKEND=keyfile"
    echo "export WAYLAND_DISPLAY=wayland-iwr"
    echo "export DISPLAY=$xdisp"
    echo "export XAUTHORITY=$xauth"
    echo "export DBUS_SESSION_BUS_ADDRESS=unix:path=$rt/bus"
    echo "export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$rt/system_bus"
    # Clients that source this file must not inherit the real login session.
    echo "unset XDG_SESSION_ID XDG_SEAT XDG_VTNR"
  } >"$state/env"
  # gsd-xsettings, as in every real GNOME session: it turns Mutter's
  # org.gnome.Mutter.X11.UiScalingFactor into Xft.dpi (RESOURCE_MANAGER) and
  # XSETTINGS, which is how X11 clients learn the scale they should render at.
  if [ "${IWR_GNOME_XSETTINGS:-}" != none ]; then
    gsd=${IWR_GNOME_XSETTINGS:-}
    if [ -z "$gsd" ]; then
      gsd=$(nix build --builders "" --no-link --print-out-paths --inputs-from "$here/../.." \
        nixpkgs#gnome-settings-daemon 2>/dev/null | head -n1)/libexec/gsd-xsettings
    fi
    env "${gl_env[@]}" DISPLAY="$xdisp" XAUTHORITY="$xauth" "$gsd" >"$state/log/gsd-xsettings.log" 2>&1 &
    pids+=($!)
    printf "%s\n" "${pids[@]}" >"$state/pids"
    wait_for 15 sh -c "DISPLAY=$xdisp XAUTHORITY=$xauth xprop -root RESOURCE_MANAGER | grep -q Xft.dpi" ||
      echo "warning: gsd-xsettings did not set Xft.dpi; see $state/log/gsd-xsettings.log" >&2
  fi
  # A headless Mutter has no input devices, so clients would never get a
  # wl_keyboard or wl_pointer. Give the seat a virtual keyboard and pointer, as
  # on real hardware, and park the pointer in the top-left corner.
  "$here/input.sh" "$state" init >/dev/null
  "$here/input.sh" "$state" move 1 1 >/dev/null
  # Refuse to hand out a session that can reach the real login session or buses.
  if ! "$here/audit.sh" "$state" >"$state/log/audit.txt" 2>&1; then
    cat "$state/log/audit.txt" >&2
    echo "isolation audit failed; stopping the session" >&2
    "$0" stop "$state"
    exit 1
  fi
  echo "gnome-shell ready: WAYLAND_DISPLAY=wayland-iwr DISPLAY=$xdisp XDG_RUNTIME_DIR=$rt features=[${features}]"
  ;;
stop)
  state=${2:?state dir}
  if [ -f "$state/pids" ]; then
    # gnome-shell first (last pid), then the buses.
    tac "$state/pids" | while read -r p; do kill "$p" 2>/dev/null || true; done
    sleep 1
    tac "$state/pids" | while read -r p; do kill -9 "$p" 2>/dev/null || true; done
    rm -f "$state/pids"
  fi
  # The document portal (if anything ever starts it) mounts a FUSE fs here.
  if [ -f "$state/rt" ] && grep -q " $(cat "$state/rt")/doc " /proc/mounts; then
    fusermount3 -u "$(cat "$state/rt")/doc" 2>/dev/null || fusermount -u "$(cat "$state/rt")/doc" 2>/dev/null || true
  fi
  # Stragglers (XWayland, D-Bus-activated helpers): anything started by `start`
  # carries IWR_GNOME_SESSION=<runtime dir> in its environment.
  if [ -f "$state/rt" ]; then
    rt=$(cat "$state/rt")
    if [ -n "$rt" ]; then
      for e in /proc/[0-9]*/environ; do
        p=${e#/proc/}; p=${p%/environ}
        [ "$p" = $$ ] && continue
        # Not `tr | grep -q`: under pipefail that fails at random (SIGPIPE).
        env_of=$(tr "\0" "\n" 2>/dev/null <"$e") || continue
        if grep -qx "IWR_GNOME_SESSION=$rt" <<<"$env_of"; then
          kill -9 "$p" 2>/dev/null || true
        fi
      done
    fi
  fi
  ;;
*) echo "usage: session.sh start|stop ..." >&2; exit 2 ;;
esac
