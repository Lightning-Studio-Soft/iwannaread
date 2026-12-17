#!/usr/bin/env bash
# sandbox.sh CMD [ARGS...]: run CMD where it cannot touch the live desktop.
#
# - Private network namespace (loopback only). Textractor's extension listens on
#   0.0.0.0:6677: here that is only this namespace's loopback, never the LAN or
#   another test's port 6677. Abstract X11/D-Bus sockets of the host (the live
#   :0) are per network namespace, so they are unreachable too. Textractor's
#   update check (WinHTTP to api.github.com) fails without network.
# - Private PID namespace with its own /proc: when CMD exits, everything it
#   started (Xvfb, wineserver, Wine processes) is killed by the kernel.
# - A minimal /dev: no /dev/input, /dev/hidraw*, /dev/snd, /dev/video*, /dev/dri,
#   so Wine's winebus/winealsa never open the host's devices.
# - /run/user and /run/dbus hidden: no session bus, Wayland, PipeWire or system bus.
# - A private /tmp (only /tmp/claude-1000, the scratch space, is shared): the
#   live display's /tmp/.X11-unix/X0 is not there, X lock files and Wine's
#   wineserver sockets (/tmp/.wine-UID) stay inside, and a killed Xvfb leaves
#   no stale lock behind.
set -euo pipefail
mkdir -p /tmp/claude-1000
args=(--dev-bind / / --dev /dev --tmpfs /dev/shm --tmpfs /run/user
  --tmpfs /tmp --bind /tmp/claude-1000 /tmp/claude-1000
  --unshare-net --unshare-pid --proc /proc --die-with-parent)
[ -d /run/dbus ] && args+=(--tmpfs /run/dbus)
[ -d /run/systemd/journal ] && args+=(--tmpfs /run/systemd/journal)
exec bwrap "${args[@]}" -- "$@"
