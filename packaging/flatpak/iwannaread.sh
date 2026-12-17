#!/bin/sh
# /app/bin/iwannaread: the Flatpak's launcher.
#
# - The control socket goes in the app's shared runtime directory
#   ($XDG_RUNTIME_DIR/app/$FLATPAK_ID), which Flatpak gives every instance of
#   the app and which is the same directory on the host. So the desktop file's
#   actions and compositor key bindings (`flatpak run --command=iwannaread
#   com.lightningstudiosoft.iwannaread ctl toggle`, a new sandbox) reach the running
#   overlay. Inside the sandbox, $XDG_RUNTIME_DIR itself is private to each
#   instance.
# - With no arguments it starts translating (`run`), as the desktop file does.
# - `exec` keeps the app's PID at 2 in the sandbox, so the tray item's D-Bus
#   name is org.kde.StatusNotifierItem-2-1 (the manifest's --own-name).
if [ -z "${IWR_CONTROL_SOCKET:-}" ] && [ -n "${FLATPAK_ID:-}" ] && [ -n "${XDG_RUNTIME_DIR:-}" ]; then
  mkdir -p "$XDG_RUNTIME_DIR/app/$FLATPAK_ID"
  IWR_CONTROL_SOCKET="$XDG_RUNTIME_DIR/app/$FLATPAK_ID/iwannaread.sock"
  export IWR_CONTROL_SOCKET
fi
# Advanced opt-in for COSMIC, sway and niri, which hide layer-shell (and
# screen capture) from sandboxed apps: give the app the compositor's own
# socket with
#   flatpak override --user --nosocket=wayland --filesystem=xdg-run/wayland-1 \
#     --env=IWR_WAYLAND_DISPLAY=wayland-1 com.lightningstudiosoft.iwannaread
# Flatpak unsets WAYLAND_DISPLAY when its own Wayland socket is not granted,
# even when --env sets it, hence the second variable.
if [ -z "${WAYLAND_DISPLAY:-}" ] && [ -n "${IWR_WAYLAND_DISPLAY:-}" ]; then
  WAYLAND_DISPLAY=$IWR_WAYLAND_DISPLAY
  export WAYLAND_DISPLAY
fi
[ "$#" -eq 0 ] && set -- run
exec /app/libexec/iwannaread "$@"
