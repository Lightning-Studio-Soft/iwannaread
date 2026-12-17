#!/usr/bin/env bash
# The KDE Plasma test VM (configuration.nix next to this file).
#
#   scripts/vm/kde/run.sh build          # nix build the VM runner into .cache/vm/kde/result
#   scripts/vm/kde/run.sh start          # boot it headless (no host window), SSH on 127.0.0.1:2223
#   scripts/vm/kde/run.sh wait           # until SSH answers and Plasma's Wayland socket exists
#   scripts/vm/kde/run.sh ssh [CMD...]   # a shell, or CMD, as the logged-in user in the Plasma session
#   scripts/vm/kde/run.sh fetch GUEST HOST  # copy a directory out (the repo is mounted read-only)
#   scripts/vm/kde/run.sh stop
#
# The disk image is .cache/vm/kde/disk.qcow2 (delete it for a fresh guest).
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
d=$root/.cache/vm/kde
key=$d/id
mkdir -p "$d"
ssh_() {
  ssh -i "$key" -p 2223 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o LogLevel=ERROR -o ConnectTimeout=5 tester@127.0.0.1 "$@"
}
# The Plasma session's environment, for commands run over SSH.
session_env='export XDG_RUNTIME_DIR=/run/user/$(id -u) WAYLAND_DISPLAY=wayland-0 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus;'
case ${1:-} in
build)
  nix build --builders "" "$root#nixosConfigurations.kde-test-vm.config.system.build.vm" -o "$d/result" ;;
start)
  [ -x "$d/result/bin/run-iwr-kde-vm" ] || { echo "build first" >&2; exit 1; }
  if [ -f "$d/qemu.pid" ] && kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null; then echo "already running"; exit 0; fi
  # Headless: a virtio GPU and no display window on the host.
  IWR_REPO=$root NIX_DISK_IMAGE=$d/disk.qcow2 \
    QEMU_OPTS="-display none -vga none -device virtio-gpu-pci,xres=1280,yres=800" \
    "$d/result/bin/run-iwr-kde-vm" >"$d/qemu.log" 2>&1 &
  echo $! >"$d/qemu.pid"
  echo "started (pid $(cat "$d/qemu.pid"))" ;;
wait)
  for _ in $(seq 180); do
    if ssh_ "test -S /run/user/\$(id -u)/wayland-0" 2>/dev/null; then echo "Plasma is up"; exit 0; fi
    sleep 2
  done
  echo "the VM did not come up; see $d/qemu.log" >&2; exit 1 ;;
ssh)
  shift
  if [ $# = 0 ]; then ssh_ -t; else ssh_ "$session_env $*"; fi ;;
fetch)
  # fetch <guest dir> <host dir>: copy a directory out (the repo is mounted read-only).
  src=${2:?guest dir}; dst=${3:?host dir}
  mkdir -p "$dst"
  ssh_ "tar -C '$src' -cf - ." | tar -xf - -C "$dst" ;;
stop)
  if [ -f "$d/qemu.pid" ]; then kill "$(cat "$d/qemu.pid")" 2>/dev/null || true; rm -f "$d/qemu.pid"; fi
  echo stopped ;;
*)
  echo "usage: $0 build|start|wait|ssh [CMD]|fetch GUEST HOST|stop" >&2; exit 2 ;;
esac
