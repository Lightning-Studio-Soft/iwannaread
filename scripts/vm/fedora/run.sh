#!/usr/bin/env bash
# A Fedora 44 KDE Plasma test VM: a real Fedora KDE PC runs Fedora KDE, and
# the Flatpak is tested there as a user would install it (docs/phase2/fedora.md).
#
#   scripts/vm/fedora/run.sh image       # download Fedora 44 Cloud Base and check its signed checksum
#   scripts/vm/fedora/run.sh create      # a fresh disk (backed by the image) and a cloud-init seed
#   scripts/vm/fedora/run.sh start       # boot it headless (no host window), SSH on 127.0.0.1:2224
#   scripts/vm/fedora/run.sh provision   # KDE Plasma (the edition's package group), SDDM, the fake card; reboots
#   scripts/vm/fedora/run.sh login       # type the password at the login screen, then wait for Plasma
#   scripts/vm/fedora/run.sh wait        # until SSH answers and Plasma's Wayland socket exists
#   scripts/vm/fedora/run.sh ssh [CMD]   # a shell, or CMD, as the logged-in user in the Plasma session
#   scripts/vm/fedora/run.sh shot OUT.png  # the VM screen as shown (QMP screendump; also before login)
#   scripts/vm/fedora/run.sh type <TEXT  # type stdin on the VM keyboard; key NAME; click X Y (1280x800)
#   scripts/vm/fedora/run.sh unplug kbd|tablet   # and plug: USB input out and back (start with IWR_VM_HOTPLUG=1)
#   scripts/vm/fedora/run.sh fetch GUEST HOST
#   scripts/vm/fedora/run.sh stop
#
# The guest mounts the host's /nix/store and the repository at /repo
# (read-only, 9p) for the test tools only (iwr-hdmi-sim, ctl, Chromium); the
# app under test is the Flatpak, installed in the guest. Ports: 2224 → SSH,
# 47616 → the phone view's 47615 (from outside the guest, through its firewall).
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
d=$root/.cache/vm/fedora
key=$d/id
rel=44 build=1.7
base=Fedora-Cloud-Base-Generic-$rel-$build.x86_64.qcow2
url=https://dl.fedoraproject.org/pub/fedora/linux/releases/$rel/Cloud/x86_64/images
mkdir -p "$d/dl"
ssh_() {
  ssh -i "$key" -p 2224 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o LogLevel=ERROR -o ConnectTimeout=5 tester@127.0.0.1 "$@"
}
# Plasma's session socket is wayland-0 or wayland-1 (the login screen's KWin
# can still hold wayland-0 when the session starts): use the one that exists.
session_env='export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus; export WAYLAND_DISPLAY=$(cd $XDG_RUNTIME_DIR && ls -d wayland-[0-9] 2>/dev/null | head -n1);'
tool() { nix build --builders "" --inputs-from "$root" --no-link --print-out-paths "nixpkgs#$1^out"; }
# One QMP command on the VM's monitor socket, after the handshake.
qmp() {
  printf '{"execute":"qmp_capabilities"}\n%s\n' "$1" |
    "$(tool socat)/bin/socat" -t 2 - UNIX-CONNECT:"$d/qmp.sock" | tail -n +2
}
case ${1:-} in
image)
  cd "$d/dl"
  [ -s "$base" ] || curl -fL -O "$url/$base"
  curl -fsSL -O "$url/Fedora-Cloud-$rel-$build-x86_64-CHECKSUM"
  curl -fsSL -o fedora.gpg https://fedoraproject.org/fedora.gpg
  export GNUPGHOME=$d/dl/gnupg
  mkdir -p -m 700 "$GNUPGHOME"
  gpg=$(tool gnupg)/bin/gpg
  "$gpg" -q --import fedora.gpg
  "$gpg" --verify "Fedora-Cloud-$rel-$build-x86_64-CHECKSUM" 2>&1 | grep -q "Good signature from \"Fedora ($rel)" \
    || { echo "the CHECKSUM file's signature is not Fedora $rel's" >&2; exit 1; }
  want=$(sed -n "s/^SHA256 ($base) = //p" "Fedora-Cloud-$rel-$build-x86_64-CHECKSUM")
  [ "$(sha256sum "$base" | cut -d' ' -f1)" = "$want" ] || { echo "$base: wrong sha256" >&2; exit 1; }
  echo "$base: signature and sha256 good" ;;
create)
  [ -f "$d/qemu.pid" ] && kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null && { echo "stop it first" >&2; exit 1; }
  qemu=$(tool qemu_kvm)
  rm -f "$d/disk.qcow2" "$d/seed.iso"
  "$qemu/bin/qemu-img" create -q -f qcow2 -F qcow2 -b "$d/dl/$base" "$d/disk.qcow2" 60G
  [ -f "$key" ] || ssh-keygen -q -t ed25519 -N "" -C iwr-fedora-vm -f "$key"
  mkdir -p "$d/seed"
  printf 'instance-id: iwr-fedora-%s\nlocal-hostname: iwr-fedora\n' "$(date +%s)" >"$d/seed/meta-data"
  # A throwaway test user. Its password exists only so SDDM and KWallet
  # behave as on a real install; SSH takes the key only.
  cat >"$d/seed/user-data" <<EOF
#cloud-config
users:
  - name: tester
    groups: [wheel, video]
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    lock_passwd: false
    ssh_authorized_keys: ["$(cat "$key.pub")"]
chpasswd:
  expire: false
  users: [{name: tester, password: tester, type: text}]
ssh_pwauth: false
EOF
  "$(tool xorriso)/bin/xorriso" -as mkisofs -quiet -o "$d/seed.iso" -V cidata -J -r "$d/seed/user-data" "$d/seed/meta-data"
  echo "created $d/disk.qcow2 and $d/seed.iso" ;;
start)
  [ -f "$d/disk.qcow2" ] || { echo "create first" >&2; exit 1; }
  if [ -f "$d/qemu.pid" ] && kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null; then echo "already running"; exit 0; fi
  qemu=$(tool qemu_kvm)
  # Headless: a virtio GPU and no display window on the host. The USB
  # controller and keyboard give the capture card's power fix
  # (packaging/iwannaread-usb-power-fix) a USB device to work on in tests.
  # IWR_VM_HOTPLUG=1: the only keyboard and pointer are USB devices named
  # kbd and tablet, which `unplug`/`plug` take out and put back, so the
  # seat's capabilities change as when a monitor's USB hub sleeps.
  input=(-device usb-kbd,bus=usb.0 -device virtio-keyboard-pci -device virtio-tablet-pci)
  [ "${IWR_VM_HOTPLUG:-0}" = 1 ] &&
    input=(-device usb-kbd,bus=usb.0,id=kbd -device usb-tablet,bus=usb.0,id=tablet)
  "$qemu/bin/qemu-system-x86_64" -enable-kvm -machine q35 -cpu host -smp 8 -m 12288 \
    -device qemu-xhci,id=usb "${input[@]}" \
    -drive file="$d/disk.qcow2",if=virtio,format=qcow2 \
    -drive file="$d/seed.iso",if=virtio,format=raw,readonly=on \
    -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2224-:22,hostfwd=tcp:127.0.0.1:47616-:47615 \
    -display none -vga none -device virtio-gpu-pci,xres=1280,yres=800 \
    -device virtio-rng-pci \
    -virtfs local,path=/nix/store,mount_tag=nixstore,security_model=none,readonly=on \
    -virtfs local,path="$root",mount_tag=repo,security_model=none,readonly=on \
    -qmp unix:"$d/qmp.sock",server=on,wait=off \
    -serial file:"$d/serial.log" -pidfile "$d/qemu.pid" -daemonize
  echo "started (pid $(cat "$d/qemu.pid"))" ;;
provision)
  # Copy the provisioning script in and run it as root; it reboots the guest.
  ssh_ "sudo install -m 755 /dev/stdin /root/provision.sh" <"$root/scripts/vm/fedora/provision.sh"
  ssh_ "sudo /root/provision.sh ${2:-}" ;;
login)
  # At the login screen (tester is the only user, so the password field has
  # the focus): type the password, as a person would.
  for _ in $(seq 150); do ssh_ "pgrep -f '[p]lasmalogin|[s]ddm-greeter' >/dev/null" 2>/dev/null && break; sleep 2; done
  sleep 5
  # Plasma Login Manager opens on a clock: a click brings up the password field.
  "$0" click 640 400; sleep 2
  printf 'tester\n' | "$0" type
  "$0" wait ;;
wait)
  for _ in $(seq 300); do
    if ssh_ "ls /run/user/\$(id -u)/wayland-[0-9] >/dev/null 2>&1" 2>/dev/null; then echo "Plasma is up"; exit 0; fi
    sleep 2
  done
  echo "the VM did not come up; see $d/serial.log" >&2; exit 1 ;;
ssh)
  shift
  if [ $# = 0 ]; then ssh_ -t; else ssh_ "$session_env $*"; fi ;;
shot)
  # The screen exactly as the VM shows it (works before login too).
  out=$(realpath -m "${2:?out.png}")
  qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$out\",\"format\":\"png\"}}" >/dev/null
  for _ in $(seq 50); do [ -s "$out" ] && break; sleep 0.1; done
  [ -s "$out" ] || { echo "no screendump" >&2; exit 1; } ;;
type)
  # Types stdin on the VM's keyboard (stdin, so a key never sits in argv).
  events=$(LC_ALL=C awk 'BEGIN { RS = "\0" } {
    lower = "abcdefghijklmnopqrstuvwxyz"; upper = toupper(lower)
    n = split($0, ch, "")
    for (i = 1; i <= n; i++) {
      c = ch[i]; shift = 0; q = ""
      if (index(lower, c)) q = c
      else if (index(upper, c)) { q = tolower(c); shift = 1 }
      else if (c ~ /[0-9]/) q = c
      else if (c == "-") q = "minus"; else if (c == "_") { q = "minus"; shift = 1 }
      else if (c == ".") q = "dot"; else if (c == "/") q = "slash"; else if (c == ":") { q = "semicolon"; shift = 1 }
      else if (c == " ") q = "spc"; else if (c == "\n") q = "ret"
      else { printf "unsupported character\n" > "/dev/stderr"; exit 1 }
      if (shift) printf "{\"type\":\"key\",\"data\":{\"down\":true,\"key\":{\"type\":\"qcode\",\"data\":\"shift\"}}},"
      printf "{\"type\":\"key\",\"data\":{\"down\":true,\"key\":{\"type\":\"qcode\",\"data\":\"%s\"}}},", q
      printf "{\"type\":\"key\",\"data\":{\"down\":false,\"key\":{\"type\":\"qcode\",\"data\":\"%s\"}}}", q
      if (shift) printf ",{\"type\":\"key\",\"data\":{\"down\":false,\"key\":{\"type\":\"qcode\",\"data\":\"shift\"}}}"
      printf "\n"
    } }')
  while read -r e; do
    qmp "{\"execute\":\"input-send-event\",\"arguments\":{\"events\":[$e]}}" >/dev/null
    sleep 0.03
  done <<<"$events" ;;
key)
  # key NAME or a chord, e.g. key alt+shift+a: QEMU key codes, pressed in
  # order and released in reverse.
  IFS=+ read -r -a ks <<<"${2:?key}"
  ev() { printf '{"type":"key","data":{"down":%s,"key":{"type":"qcode","data":"%s"}}}' "$1" "$2"; }
  evs=()
  for k in "${ks[@]}"; do evs+=("$(ev true "$k")"); done
  for ((i = ${#ks[@]} - 1; i >= 0; i--)); do evs+=("$(ev false "${ks[i]}")"); done
  qmp "{\"execute\":\"input-send-event\",\"arguments\":{\"events\":[$(IFS=,; echo "${evs[*]}")]}}" >/dev/null ;;
unplug)
  # unplug kbd|tablet (IWR_VM_HOTPLUG=1): the USB device leaves the guest.
  qmp "{\"execute\":\"device_del\",\"arguments\":{\"id\":\"${2:?kbd|tablet}\"}}" ;;
plug)
  # plug kbd|tablet: put it back.
  case "${2:?kbd|tablet}" in kbd) drv=usb-kbd ;; tablet) drv=usb-tablet ;; *) exit 2 ;; esac
  qmp "{\"execute\":\"device_add\",\"arguments\":{\"driver\":\"$drv\",\"bus\":\"usb.0\",\"id\":\"$2\"}}" ;;
click)
  # click X Y: the VM's tablet, in screen pixels of the 1280x800 display.
  x=$(( ${2:?x} * 32767 / 1279 )); y=$(( ${3:?y} * 32767 / 799 ))
  qmp "{\"execute\":\"input-send-event\",\"arguments\":{\"events\":[{\"type\":\"abs\",\"data\":{\"axis\":\"x\",\"value\":$x}},{\"type\":\"abs\",\"data\":{\"axis\":\"y\",\"value\":$y}}]}}" >/dev/null
  sleep 0.1
  qmp '{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":true,"button":"left"}}]}}' >/dev/null
  sleep 0.05
  qmp '{"execute":"input-send-event","arguments":{"events":[{"type":"btn","data":{"down":false,"button":"left"}}]}}' >/dev/null ;;
fetch)
  src=${2:?guest dir}; dst=${3:?host dir}
  mkdir -p "$dst"
  ssh_ "tar -C '$src' -cf - ." | tar -xf - -C "$dst" ;;
stop)
  if [ -f "$d/qemu.pid" ]; then
    ssh_ "sudo systemctl poweroff" 2>/dev/null || true
    for _ in $(seq 30); do kill -0 "$(cat "$d/qemu.pid")" 2>/dev/null || break; sleep 1; done
    kill "$(cat "$d/qemu.pid")" 2>/dev/null || true
    rm -f "$d/qemu.pid"
  fi
  echo stopped ;;
*)
  echo "usage: $0 image|create|start|provision|login|wait|ssh [CMD]|shot OUT|type|key NAME|click X Y|fetch GUEST HOST|stop" >&2; exit 2 ;;
esac
