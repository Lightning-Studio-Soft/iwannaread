#!/usr/bin/env bash
# Start or stop an isolated compositor for tests and spikes, never touching the
# live desktop. Run inside `nix develop`.
#
#   scripts/nested/session.sh start <compositor> <display-number> <state-dir>
#   scripts/nested/session.sh stop <state-dir>
#   source <state-dir>/env        # exports WAYLAND_DISPLAY, XDG_RUNTIME_DIR, ...
#   scripts/nested/shot.sh <state-dir> out.png
#
# Compositors:
#   cosmic  upstream cosmic-comp, nested on a private Xvfb display (winit backend)
#   niri    niri, nested on a private Xvfb display (winit backend)
#   kwin    KWin, nested on a private Xvfb display (X11 windowed backend)
#   sway    sway, headless backend on the GPU render node (screenshots via grim).
#           IWR_SWAY_OUTPUTS=2 adds a 1920x1080 HEADLESS-2 to the right of HEADLESS-1.
#   weston  weston, headless backend (no layer-shell; used for negative tests)
#   hyprland  Hyprland, nested in a headless labwc on the GPU render node, under
#           bwrap with /dev/input and every DRM node except renderD128 hidden.
#           Needs a GPU (no software mode). Screenshots via grim on Hyprland.
#           IWR_HYPR_XWAYLAND=1 also starts its XWayland (IWR_XWAYLAND_DISPLAY).
#
# Hyprland notes (details in docs/spikes/overlay-layer-shell.md, "Hyprland"):
# - Hyprland 0.56 has no headless-only mode: aquamarine's headless backend has no
#   DRM fd, so without a DRM session or a Wayland host it has no allocator.
# - Its Wayland backend needs xdg_wm_base v6 and zwp_linux_dmabuf_v1 v4 on a
#   render node. labwc 0.20 (wlroots 0.20) headless offers both; sway 1.12 and
#   weston 16 offer xdg_wm_base v5, and nested niri, KWin and COSMIC lack dmabuf v4.
# - aquamarine 0.15.1 announces its output in the same dispatch that first
#   flushes the output's initial commit, so Hyprland attaches a buffer before
#   the host's first configure arrives. wlroots kills it for that
#   (xdg_surface.unconfigured_buffer) and Hyprland then spins at 100% CPU.
#   So WAYLAND-1 starts disabled and is enabled once the configure is in.
# - A host with no input devices never sends Hyprland an event, and aquamarine
#   flushes only when its host socket is readable. A short-lived virtual
#   keyboard on the host (iwr-wl-input) wakes it.
#
# Every session uses its own XDG_RUNTIME_DIR and scratch XDG config/data/state
# dirs, so the user's real configuration is never read or written.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
source "$here/../rt.sh"
# shellcheck source=/dev/null
source "$here/host-env.sh"
cmd=${1:?usage: session.sh start|stop ...}

wait_for() { # wait_for <seconds> <test command...>
  local deadline=$((SECONDS + $1)); shift
  until "$@" >/dev/null 2>&1; do
    if ((SECONDS >= deadline)); then return 1; fi
    sleep 0.1
  done
}

# On NixOS `nixpkgs#` is the system's own nixpkgs. Anywhere else it is whatever
# nixpkgs-unstable is that day (KWin 6.8 came in that way and refuses Xvfb, which
# has no DRI3), so there the compositors come from this repository's flake.lock.
pin=()
[ -e /etc/NIXOS ] || pin=(--inputs-from "$(cd "$here/../.." && pwd)")

store_path() { # resolve a nixpkgs attribute to a store path
  local paths
  paths=$(nix build --builders "" --no-link --print-out-paths "${pin[@]}" "nixpkgs#$1" 2>"$state/log/nix-$1.log") ||
    { echo "nix could not build or download nixpkgs#$1:" >&2; tail -n 20 "$state/log/nix-$1.log" >&2; return 1; }
  grep -v -- '-man$' <<<"$paths" | head -n1
}

case "$cmd" in
start)
  comp=${2:?compositor}; disp=${3:?display number}; state=${4:?state dir}
  mkdir -p "$state"/{cfg,data,state,cache,log}
  state=$(cd "$state" && pwd)
  rt=$(iwr_rt_dir "$disp")   # short: Unix socket paths are limited to 108 bytes
  rm -rf "$rt"; mkdir -m 700 "$rt"
  export XDG_RUNTIME_DIR=$rt XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data \
    XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache
  unset WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
  # Keep logs out of the host's user journal: Qt (KWin, kbuildsycoca6) and
  # PipeWire log to journald when stderr is not a tty.
  export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false
  pids=()
  # If startup fails part-way, stop whatever was already started, or the next
  # run on this display collides with a leaked Xvfb.
  started_ok=0
  # (A Hyprland stuck on a dead host socket ignores SIGTERM, hence the -9 pass.)
  # Several steps below just exit (set -e), so this is also where the
  # compositor's own words reach the caller's log.
  trap '[ "$started_ok" = 1 ] || {
        if [ -s "$state/log/compositor.log" ]; then
          echo "$comp did not start; the end of $state/log/compositor.log:"; tail -n 25 "$state/log/compositor.log"
        else echo "$comp did not start, and its log is empty; see $state/log"; fi >&2
        for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; sleep 0.5
        for p in "${pids[@]}"; do kill -9 "$p" 2>/dev/null; done; }' EXIT
  # Isolation from the real login session: a private session bus, and no
  # system bus. Without this, nested compositors register services on the
  # user's session bus and follow the real logind session (KWin's screen
  # locker locked itself when the real session reported locked, and can set the
  # real session's LockedHint).
  export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
  # The private daemon must not even inherit the live session bus address.
  dbus_out=$(env -u DBUS_SESSION_BUS_ADDRESS dbus-daemon --config-file="$here/dbus-session.conf" --fork --print-address=1 --print-pid=1)
  DBUS_SESSION_BUS_ADDRESS=$(sed -n 1p <<<"$dbus_out"); export DBUS_SESSION_BUS_ADDRESS
  pids+=("$(sed -n 2p <<<"$dbus_out")")
  xdisp=""
  rm -f "$state/host-env"
  iwr_host_env "$state"   # GL drivers and fonts where the host has none

  start_xvfb() {
    xdisp=":$disp"
    if xwininfo -display "$xdisp" -root >/dev/null 2>&1; then
      echo "display $xdisp is already in use; stop that session or pick another number" >&2; exit 1
    fi
    rm -f "/tmp/.X11-unix/X$disp" "/tmp/.X$disp-lock"
    # -noreset: otherwise Xvfb restarts whenever its last client leaves, and a
    # compositor that connects at that moment is refused (cosmic-comp opens the
    # display twice: XOpenDisplayFailed).
    Xvfb "$xdisp" -screen 0 1920x1080x24 +extension GLX -nolisten tcp -noreset >"$state/log/xvfb.log" 2>&1 &
    pids+=($!)
    wait_for 10 xwininfo -display "$xdisp" -root || { echo "Xvfb failed" >&2; exit 1; }
  }

  sock=""
  case "$comp" in
  cosmic)
    start_xvfb
    bin=$(store_path cosmic-comp)/bin/cosmic-comp
    # cosmic-comp always adds a journald logging layer; hide the journal socket.
    # Where bwrap may not make a namespace (Ubuntu 24.04's AppArmor rule) it runs
    # bare: the test then writes to that machine's journal, and nothing else changes.
    hide=(bwrap --dev-bind / / --tmpfs /run/systemd/journal --)
    if ! "${hide[@]}" true 2>"$state/log/bwrap.log"; then
      echo "bwrap cannot run here ($(head -n1 "$state/log/bwrap.log")): cosmic-comp logs to the journal" >&2
      hide=()
    fi
    DISPLAY=$xdisp "${hide[@]}" "$bin" >"$state/log/compositor.log" 2>&1 &
    pids+=($!)
    # bwrap stays the parent: record the compositor too, so stop kills it first.
    if [ ${#hide[@]} -gt 0 ] && wait_for 5 pgrep -P "${pids[-1]}"; then
      pids+=("$(pgrep -P "${pids[-1]}" | head -n1)")
    fi
    wait_for 20 test -S "$rt/wayland-1"; sock=wayland-1
    ;;
  niri)
    start_xvfb
    bin=$(store_path niri)/bin/niri
    cp "$here/niri.kdl" "$state/niri.kdl"
    # IWR_NIRI_DBUS=1: serve niri's Mutter-compatible D-Bus interfaces
    # (ScreenCast, Shell.Introspect, DisplayConfig; what xdg-desktop-portal-gnome
    # uses) on the session's private bus. niri offers them only to `--session`
    # instances unless this debug flag is set, and --session would touch the
    # real systemd user session.
    [ "${IWR_NIRI_DBUS:-0}" = 1 ] && printf 'debug {\n    dbus-interfaces-in-non-session-instances\n}\n' >>"$state/niri.kdl"
    DISPLAY=$xdisp "$bin" -c "$state/niri.kdl" >"$state/log/compositor.log" 2>&1 &
    pids+=($!)
    wait_for 20 sh -c "ls '$rt' | grep -qE '^wayland-[0-9]+$'"
    sock=$(ls "$rt" | grep -E '^wayland-[0-9]+$' | head -n1)
    ;;
  kwin)
    start_xvfb
    # KWin hands org_kde_kwin_fake_input (synthetic test input) only to
    # executables whose .desktop file requests it, looked up through KSycoca.
    mkdir -p "$XDG_DATA_HOME/applications"
    printf '[Desktop Entry]\nType=Application\nName=iwannaread test input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
      "$(cd "$here/../.." && pwd)/target/debug/iwr-wl-input" >"$XDG_DATA_HOME/applications/iwr-wl-input.desktop"
    "$(store_path kdePackages.kservice)/bin/kbuildsycoca6" --noincremental >"$state/log/kbuildsycoca.log" 2>&1 || true
    bin=$(store_path kdePackages.kwin)/bin/kwin_wayland
    # Never lock: the screen locker can't run here, and before the bus isolation
    # it followed the real logind session.
    printf '[Daemon]\nAutolock=false\nLockOnResume=false\nTimeout=0\n' >"$XDG_CONFIG_HOME/kscreenlockerrc"
    DISPLAY=$xdisp "$bin" --x11-display "$xdisp" --socket wayland-kwin --no-lockscreen \
      --width "${IWR_NESTED_WIDTH:-1280}" --height "${IWR_NESTED_HEIGHT:-800}" >"$state/log/compositor.log" 2>&1 &
    pids+=($!)
    wait_for 30 test -S "$rt/wayland-kwin"; sock=wayland-kwin
    ;;
  sway)
    cp "$here/sway.conf" "$state/sway.conf"
    # IWR_SWAY_OUTPUTS=2: a second, larger monitor to the right (multi-monitor tests).
    outputs=${IWR_SWAY_OUTPUTS:-1}
    if [ "$outputs" = 2 ]; then
      echo "output HEADLESS-2 resolution 1920x1080 position 1280 0 bg #23262c solid_color" >>"$state/sway.conf"
    fi
    # GPU renderer when a render node exists; pixman otherwise (CI runners),
    # or when the caller sets WLR_RENDERER=pixman.
    renderer=${WLR_RENDERER:-}
    if [ -z "$renderer" ]; then
      if [ -e /dev/dri/renderD128 ]; then renderer=gles2; else renderer=pixman; fi
    fi
    drm=()
    [ "$renderer" != pixman ] && drm=(WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128)
    env WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS="$outputs" WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER="$renderer" "${drm[@]}" \
      sway -c "$state/sway.conf" >"$state/log/compositor.log" 2>&1 &
    pids+=($!)
    wait_for 20 sh -c "ls '$rt' | grep -qE '^wayland-[0-9]+$'"
    sock=$(ls "$rt" | grep -E '^wayland-[0-9]+$' | head -n1)
    ;;
  weston)
    weston --backend=headless --width=1280 --height=800 --socket=wayland-weston \
      >"$state/log/compositor.log" 2>&1 &
    pids+=($!)
    wait_for 20 test -S "$rt/wayland-weston"; sock=wayland-weston
    ;;
  hyprland)
    [ -e /dev/dri/renderD128 ] || { echo "hyprland needs the GPU render node /dev/dri/renderD128" >&2; exit 1; }
    input=$here/../../target/debug/iwr-wl-input
    [ -x "$input" ] || { echo "build iwr-wl-input first (cargo build --workspace)" >&2; exit 1; }
    hypr=$(store_path hyprland)
    hyprctl() { HYPRLAND_INSTANCE_SIGNATURE=$sig "$hypr/bin/hyprctl" "$@"; }
    # The host: headless labwc on the render node. Its one output is resized to
    # 1280x800 and it fullscreens Hyprland's window ("aquamarine"), so every
    # configure it sends carries 1280x800. (aquamarine turns a 0x0 configure
    # into 1280x720, and Hyprland resizes its output to whatever the host says.)
    mkdir -p "$state/labwc"
    cat >"$state/labwc/rc.xml" <<'EOF'
<?xml version="1.0"?>
<labwc_config>
  <windowRules>
    <windowRule identifier="aquamarine" serverDecoration="no">
      <action name="ToggleFullscreen"/>
    </windowRule>
  </windowRules>
</labwc_config>
EOF
    # LABWC_UPDATE_ACTIVATION_ENV=0: never run dbus-update-activation-environment
    # or systemctl --user (labwc skips them without DRM anyway).
    env WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2 \
      WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128 LABWC_UPDATE_ACTIVATION_ENV=0 \
      "$(store_path labwc)/bin/labwc" -C "$state/labwc" >"$state/log/host.log" 2>&1 &
    pids+=($!)
    wait_for 20 sh -c "ls '$rt' | grep -qE '^wayland-[0-9]+$'" || { echo "labwc did not start; see $state/log/host.log" >&2; exit 1; }
    host=$(ls "$rt" | grep -E '^wayland-[0-9]+$' | head -n1)
    wait_for 30 env WAYLAND_DISPLAY="$host" wayland-info || { echo "labwc not answering; see $state/log/host.log" >&2; exit 1; }
    WAYLAND_DISPLAY=$host "$(store_path wlr-randr)/bin/wlr-randr" --output HEADLESS-1 --custom-mode 1280x800
    # Minimal config: no animations, decorations, wallpaper, XWayland, update
    # news or nags. Lua, because the .conf format shows a deprecation
    # notification over the screen in 0.56.
    cat >"$state/hyprland.lua" <<'EOF'
-- Isolated test session (scripts/nested/session.sh). WAYLAND-1 starts disabled;
-- session.sh enables it once the host's first configure has arrived.
hl.monitor({ output = "WAYLAND-1", mode = "1280x800@60", position = "0x0", scale = "1", disabled = true })
hl.config({
    general = { border_size = 2, gaps_in = 0, gaps_out = 0 },
    decoration = { rounding = 0, shadow = { enabled = false }, blur = { enabled = false } },
    animations = { enabled = false },
    input = { kb_layout = "us", follow_mouse = 1 },
    misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        force_default_wallpaper = 0,
        disable_autoreload = true,
        disable_watchdog_warning = true,
        disable_hyprland_guiutils_check = true,
        disable_xdg_env_checks = true,
    },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    xwayland = { enabled = false },
    debug = { disable_logs = false },
})
EOF
    # IWR_HYPR_XWAYLAND=1: also run Hyprland's XWayland (off by default). Its
    # sockets go in a private /tmp/.X11-unix (read-only in this sandbox) plus an
    # abstract socket, the only one clients outside the namespace can reach.
    hpath=$PATH; xwargs=()
    if [ "${IWR_HYPR_XWAYLAND:-0}" = 1 ]; then
      # Never let it take :0, the live display: reserve it as session-xw.sh does.
      if ! { [ -e /tmp/.X0-lock ] && kill -0 "$(tr -cd '0-9' </tmp/.X0-lock)" 2>/dev/null; }; then
        rm -f /tmp/.X0-lock; printf '%10d\n' 1 >/tmp/.X0-lock
      fi
      sed -i 's/xwayland = { enabled = false },/xwayland = { enabled = true, create_abstract_socket = true },/' "$state/hyprland.lua"
      xwargs=(--tmpfs /tmp/.X11-unix)
      hpath=$(store_path xwayland)/bin:$PATH
    fi
    before=$(ls "$rt" | grep -E '^wayland-[0-9]+$' | sort)
    # Hyprland opens the real /dev/dri/card* and /dev/input/* if it can see them
    # (aquamarine's DRM backend and libinput), so it only ever runs in a mount
    # namespace where both are hidden and only the render node remains. The
    # seat is unreachable too: libseat may only try a seatd socket that does not
    # exist (never logind, never its builtin seat). No systemd notify or
    # activation-environment updates, no realtime scheduling.
    env -u NOTIFY_SOCKET -u XDG_CURRENT_DESKTOP -u XDG_SESSION_DESKTOP -u XDG_SESSION_TYPE \
      WAYLAND_DISPLAY="$host" LIBSEAT_BACKEND=seatd SEATD_SOCK=/nonexistent/iwr-no-seatd \
      HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_SD_NOTIFY=1 HYPRLAND_NO_RT=1 PATH="$hpath" \
      bwrap --dev-bind / / --tmpfs /dev/input --tmpfs /dev/dri \
        --dev-bind /dev/dri/renderD128 /dev/dri/renderD128 "${xwargs[@]}" -- \
        "$hypr/bin/Hyprland" -c "$state/hyprland.lua" >"$state/log/compositor.log" 2>&1 &
    bw=$!; pids+=("$bw")
    sig=""; sock=""
    for _ in $(seq 300); do
      sig=$(ls "$rt/hypr" 2>/dev/null | head -n1 || true)
      sock=$(comm -13 <(echo "$before") <(ls "$rt" | grep -E '^wayland-[0-9]+$' | sort) | head -n1 || true)
      [ -n "$sig" ] && [ -n "$sock" ] && [ -S "$rt/hypr/$sig/.socket.sock" ] && break
      kill -0 "$bw" 2>/dev/null || break
      sleep 0.1
    done
    # bwrap's child is Hyprland; stop it directly (bwrap forwards no signals).
    hp=$(pgrep -P "$bw" -x .Hyprland-wrapp || pgrep -P "$bw" -x Hyprland || true)
    [ -n "$hp" ] && pids+=("$hp")
    if [ -z "$sig" ] || [ -z "$sock" ] || [ -z "$hp" ]; then
      echo "Hyprland did not start; see $state/log/compositor.log" >&2; exit 1
    fi
    # Wake Hyprland until its WAYLAND-1 exists and has a size, i.e. the host's
    # first configure was handled and its ack is queued ahead of any buffer.
    sized() { hyprctl monitors all -j 2>/dev/null | jq -e '.[] | select(.name == "WAYLAND-1" and .width > 0)' >/dev/null; }
    for _ in $(seq 80); do
      sized && break
      echo sync | WAYLAND_DISPLAY=$host "$input" 1280 800 >>"$state/log/host-wake.log" 2>&1 || true
      sleep 0.25
    done
    sized || { echo "Hyprland's output never got a configure; see $state/log/compositor.log" >&2; exit 1; }
    sed -i 's/disabled = true })$/disabled = false })/' "$state/hyprland.lua"
    hyprctl reload >/dev/null
    on() { hyprctl monitors -j 2>/dev/null | jq -e '.[] | select(.name == "WAYLAND-1" and .width == 1280 and .height == 800 and .x == 0 and .y == 0)' >/dev/null; }
    wait_for 10 on || { echo "Hyprland's output did not come up at 1280x800; see $state/log/compositor.log" >&2; exit 1; }
    # The host fullscreens the window on map and configures it again; the
    # output must still be exactly 1280x800 after that.
    sleep 1
    on || { echo "Hyprland's output changed size after the host's configure" >&2; exit 1; }
    # Its XWayland display: the /tmp/.X<N>-lock that Hyprland itself wrote.
    hxdisp=""
    if [ "${IWR_HYPR_XWAYLAND:-0}" = 1 ]; then
      for _ in $(seq 100); do
        for lock in /tmp/.X[0-9]*-lock; do
          [ -e "$lock" ] || continue
          lp=$(tr -cd '0-9' <"$lock")   # Hyprland writes it zero-padded
          if [ -n "$lp" ] && [ "$((10#$lp))" = "$hp" ]; then hxdisp=${lock#/tmp/.X}; hxdisp=:${hxdisp%-lock}; break 2; fi
        done
        sleep 0.1
      done
      [ -n "$hxdisp" ] && [ "$hxdisp" != :0 ] || { echo "Hyprland's XWayland did not start; see $state/log/compositor.log" >&2; exit 1; }
    fi
    ;;
  *) echo "unknown compositor: $comp" >&2; exit 2 ;;
  esac

  [ -n "$sock" ] || { echo "compositor socket did not appear; see $state/log/compositor.log" >&2; exit 1; }
  # The socket can exist before the compositor serves clients (KWin resets early
  # connections), so wait for a real registry round-trip. wayland-info exits 0
  # on a connection that just closes, so look for a global in its output.
  answering() { WAYLAND_DISPLAY=$sock wayland-info | grep wl_compositor; }
  wait_for 30 answering ||
    { echo "compositor not answering; see $state/log/compositor.log" >&2; exit 1; }
  if [ -n "$xdisp" ]; then
    # Give the nested compositor's window X keyboard focus, or injected keys go
    # nowhere (Xvfb has no window manager to do it).
    sleep 0.5
    wid=$(DISPLAY=$xdisp xwininfo -root -children | awk '/^ +0x/ {
            for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+x[0-9]+\+/) { split($i, g, /[x+]/); a = g[1] * g[2];
            if (a > best) { best = a; id = $1 } } } END { print id }')
    [ -n "$wid" ] && DISPLAY=$xdisp xdotool windowfocus "$wid" 2>/dev/null || true
  fi
  {
    echo "export COMPOSITOR=$comp"
    echo "export XDG_RUNTIME_DIR=$rt"
    echo "export XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data XDG_STATE_HOME=$state/state XDG_CACHE_HOME=$state/cache"
    echo "export WAYLAND_DISPLAY=$sock"
    echo "export IWR_XVFB_DISPLAY=$xdisp"
    echo "export DBUS_SESSION_BUS_ADDRESS='$DBUS_SESSION_BUS_ADDRESS'"
    echo "export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
    echo "unset XDG_SESSION_ID XDG_SEAT XDG_VTNR"
    echo "export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false"
    [ "$comp" = sway ] && echo "export SWAYSOCK=\$(ls $rt/sway-ipc.*.sock 2>/dev/null | head -n1)"
    [ "$comp" = niri ] && echo "export NIRI_SOCKET=\$(ls $rt/niri.*.sock 2>/dev/null | head -n1)"
    if [ "$comp" = hyprland ]; then
      # hyprctl works; Hyprland's event socket (.socket2.sock) does not: its
      # path under this runtime dir is 108 bytes, one over the limit.
      echo "export HYPRLAND_INSTANCE_SIGNATURE=$sig"
      echo "export IWR_HOST_WAYLAND_DISPLAY=$host"
      echo "export IWR_XWAYLAND_DISPLAY=$hxdisp"   # empty unless IWR_HYPR_XWAYLAND=1
      echo "export PATH=$hypr/bin:\$PATH"
    fi
    # The scratch XDG_DATA_HOME hides the user Flatpak installation.
    echo "export FLATPAK_USER_DIR=$HOME/.local/share/flatpak"
    echo "unset DISPLAY"
    cat "$state/host-env" 2>/dev/null || true
  } >"$state/env"
  printf '%s\n' "${pids[@]}" >"$state/pids"
  started_ok=1
  echo "$comp ready: WAYLAND_DISPLAY=$sock XDG_RUNTIME_DIR=$rt ${xdisp:+Xvfb=$xdisp}"
  ;;
stop)
  state=${2:?state dir}
  # Hyprland writes its log into the runtime dir, which the next start wipes.
  if grep -q '^export COMPOSITOR=hyprland$' "$state/env" 2>/dev/null; then
    hrt=$(sed -n 's/^export XDG_RUNTIME_DIR=//p' "$state/env")
    cp "$hrt"/hypr/*/hyprland.log "$state/log/hyprland.log" 2>/dev/null || true
  fi
  if [ -f "$state/pids" ]; then
    # Children first (compositor), then Xvfb.
    tac "$state/pids" | while read -r p; do kill "$p" 2>/dev/null || true; done
    sleep 0.5
    tac "$state/pids" | while read -r p; do kill -9 "$p" 2>/dev/null || true; done
    rm -f "$state/pids"
  fi
  ;;
*) echo "usage: session.sh start|stop ..." >&2; exit 2 ;;
esac
