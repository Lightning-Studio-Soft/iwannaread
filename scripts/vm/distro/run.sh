#!/usr/bin/env bash
# Throwaway VMs from distributions' own cloud images, for the native packages
# (docs/phase2/packaging.md): one to build on an old glibc, clean ones to
# install and run the results on.
#
#   scripts/vm/distro/run.sh DISTRO image       # download the cloud image and check it against the distribution's checksum file
#   scripts/vm/distro/run.sh DISTRO create      # a fresh disk (backed by the image) and a cloud-init seed
#   scripts/vm/distro/run.sh DISTRO start       # boot it headless (virtio GPU, no host window)
#   scripts/vm/distro/run.sh DISTRO wait        # until SSH answers
#   scripts/vm/distro/run.sh DISTRO ssh [CMD]   # a shell, or CMD, as the user `tester`
#   scripts/vm/distro/run.sh DISTRO put HOST GUEST | fetch GUEST HOST   # copy files in or out (tar over SSH)
#   scripts/vm/distro/run.sh DISTRO shot OUT.png   # the VM's screen as shown (QMP screendump)
#   scripts/vm/distro/run.sh DISTRO stop
#
# DISTRO: jammy (Ubuntu 22.04, glibc 2.35: the build machine for the .deb and
# the AppImage), noble (Ubuntu 24.04: the clean desktop they are tested on),
# arch (Arch Linux: makepkg, namcap, and the AppImage on Wayland). trixie
# (Debian 13): its cloud image boot-loops right after GRUB in this QEMU (the
# kernel never prints), so it is not used.
# Each runs alone (memory is shared): IWR_VM_MEM (MiB, default 6144) and
# IWR_VM_CPUS (default 6). State in .cache/vm/<distro>/; the disk is a qcow2
# overlay on the downloaded image, so `create` starts clean again.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
distro=${1:?jammy|noble|trixie|arch}; shift
case $distro in
jammy)
  url=https://cloud-images.ubuntu.com/releases/jammy/release-20261109
  base=ubuntu-22.04-server-cloudimg-amd64.img sums=SHA256SUMS sumtool=sha256sum port=2231 ;;
noble)
  url=https://cloud-images.ubuntu.com/releases/noble/release-20261017
  base=ubuntu-24.04-server-cloudimg-amd64.img sums=SHA256SUMS sumtool=sha256sum port=2234 ;;
trixie)
  url=https://cloud.debian.org/images/cloud/trixie/20261130-2678
  base=debian-13-genericcloud-amd64-20261130-2678.qcow2 sums=SHA512SUMS sumtool=sha512sum port=2232 ;;
arch)
  url=https://geo.mirror.pkgbuild.com/images/v20261201.633489
  base=Arch-Linux-x86_64-cloudimg-20261201.633489.qcow2 sums=$base.SHA256 sumtool=sha256sum port=2233 ;;
*) echo "unknown distro $distro" >&2; exit 2 ;;
esac
url=${IWR_VM_URL:-$url} base=${IWR_VM_BASE:-$base}
d=$root/.cache/vm/$distro
key=$root/.cache/vm/distro-id
mkdir -p "$d/dl"
ssh_() {
  ssh -i "$key" -p "$port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o LogLevel=ERROR -o ConnectTimeout=5 -o ServerAliveInterval=30 tester@127.0.0.1 "$@"
}
tool() { nix build --builders "" --inputs-from "$root" --no-link --print-out-paths "nixpkgs#$1^out"; }
qmp() {
  printf '{"execute":"qmp_capabilities"}\n%s\n' "$1" |
    "$(tool socat)/bin/socat" -t 2 - UNIX-CONNECT:"$d/qmp.sock" | tail -n +2
}
running() { [ -f "$d/qemu.pid" ] && kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null; }
case ${1:-} in
image)
  cd "$d/dl"
  # Resumes, and gives up on a stalled connection (it happens) to retry.
  for _ in 1 2 3 4 5; do
    [ -s "$base" ] && break
    curl -fsSL -C - --speed-limit 100000 --speed-time 30 -o "$base.part" "$url/$base" && mv "$base.part" "$base"
  done
  curl -fsSL -o checksums "$url/$sums"
  want=$(awk -v f="$base" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1 }' checksums)
  [ -n "$want" ] || { echo "$base is not in $sums" >&2; exit 1; }
  [ "$($sumtool "$base" | cut -d' ' -f1)" = "$want" ] || { echo "$base: wrong checksum" >&2; exit 1; }
  echo "$base: $sumtool matches $url/$sums" ;;
create)
  running && { echo "stop it first" >&2; exit 1; }
  qemu=$(tool qemu_kvm)
  rm -f "$d/disk.qcow2" "$d/seed.iso"
  "$qemu/bin/qemu-img" create -q -f qcow2 -F qcow2 -b "$d/dl/$base" "$d/disk.qcow2" "${IWR_VM_DISK:-40G}"
  [ -f "$key" ] || ssh-keygen -q -t ed25519 -N "" -C iwr-distro-vm -f "$key"
  mkdir -p "$d/seed"
  printf 'instance-id: iwr-%s-%s\nlocal-hostname: iwr-%s\n' "$distro" "$(date +%s)" "$distro" >"$d/seed/meta-data"
  # A throwaway test user (password `tester` for the display manager only;
  # SSH takes the key only).
  cat >"$d/seed/user-data" <<EOF
#cloud-config
users:
  - name: tester
    groups: [video, render, audio, input]
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    shell: /bin/bash
    lock_passwd: false
    ssh_authorized_keys: ["$(cat "$key.pub")"]
chpasswd:
  expire: false
  users: [{name: tester, password: tester, type: text}]
ssh_pwauth: false
growpart: {mode: auto, devices: ["/"]}
EOF
  "$(tool xorriso)/bin/xorriso" -as mkisofs -quiet -o "$d/seed.iso" -V cidata -J -r "$d/seed/user-data" "$d/seed/meta-data"
  echo "created $d/disk.qcow2 and $d/seed.iso" ;;
start)
  [ -f "$d/disk.qcow2" ] || { echo "create first" >&2; exit 1; }
  running && { echo "already running"; exit 0; }
  qemu=$(tool qemu_kvm)
  "$qemu/bin/qemu-system-x86_64" -enable-kvm -machine "${IWR_VM_MACHINE:-q35}" -cpu "${IWR_VM_CPU:-host}" \
    -smp "${IWR_VM_CPUS:-6}" -m "${IWR_VM_MEM:-6144}" \
    -device qemu-xhci,id=usb -device usb-kbd,bus=usb.0 -device usb-tablet,bus=usb.0 \
    -drive file="$d/disk.qcow2",if=virtio,format=qcow2 \
    -drive file="$d/seed.iso",if=virtio,format=raw,readonly=on \
    -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$port-:22 \
    -display none -vga none -device virtio-gpu-pci,xres=1280,yres=800 \
    -device virtio-rng-pci \
    -qmp unix:"$d/qmp.sock",server=on,wait=off \
    -serial file:"$d/serial.log" -pidfile "$d/qemu.pid" -daemonize
  echo "started (pid $(cat "$d/qemu.pid"))" ;;
wait)
  for _ in $(seq 150); do
    if ssh_ true 2>/dev/null; then echo "ssh is up"; exit 0; fi
    running || { echo "qemu exited; see $d/serial.log" >&2; exit 1; }
    sleep 2
  done
  echo "no ssh; see $d/serial.log" >&2; exit 1 ;;
ssh)
  shift
  if [ $# = 0 ]; then ssh_ -t; else ssh_ "$*"; fi ;;
put)
  src=${2:?host path}; dst=${3:?guest dir}
  ssh_ "mkdir -p '$dst'"
  tar -C "$(dirname "$src")" -cf - "$(basename "$src")" | ssh_ "tar -xf - -C '$dst'" ;;
fetch)
  src=${2:?guest dir}; dst=${3:?host dir}
  mkdir -p "$dst"
  ssh_ "tar -C '$src' -cf - ." | tar -xf - -C "$dst" ;;
shot)
  out=$(realpath -m "${2:?out.png}")
  rm -f "$out"
  qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$out\",\"format\":\"png\"}}" >/dev/null
  for _ in $(seq 50); do [ -s "$out" ] && break; sleep 0.1; done
  [ -s "$out" ] || { echo "no screendump" >&2; exit 1; } ;;
stop)
  if [ -f "$d/qemu.pid" ]; then
    ssh_ "sudo systemctl poweroff" 2>/dev/null || true
    for _ in $(seq 30); do kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null || break; sleep 1; done
    kill "$(cat "$d/qemu.pid")" 2>/dev/null || true
    rm -f "$d/qemu.pid"
  fi
  echo stopped ;;
*)
  echo "usage: $0 DISTRO image|create|start|wait|ssh [CMD]|put|fetch|shot OUT|stop" >&2; exit 2 ;;
esac
