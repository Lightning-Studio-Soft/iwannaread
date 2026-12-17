#!/usr/bin/env bash
# S4, GNOME (globals only): the probe natively and as a Flatpak against a
# headless Mutter. Run inside `nix develop .#gnome`, from the repo root:
#
#   spikes/flatpak-probe/run-gnome.sh <display-number>
#
# A weston harness session provides the private runtime dir, the private
# session bus and the dead system bus; Mutter runs beside it on its own socket.
# Headless Mutter offers no screenshot path without gnome-shell, so the
# evidence is the probes' logs (globals, surface configure and draw).
set -euo pipefail

disp=${1:?display number}
repo=$(pwd)
ev=$repo/docs/verification/phase0/flatpak
scratch=$repo/.cache/flatpak-probe/gnome
state=$repo/.cache/flatpak-probe/sessions/gnome
native=$repo/spikes/flatpak-probe/target/release/flatpak-probe
app=dev.iwannaread.FlatpakProbe
mkdir -p "$ev" "$scratch"

scripts/nested/session.sh stop "$state" 2>/dev/null || true
scripts/nested/session.sh start weston "$disp" "$state"
# shellcheck disable=SC1091
source "$state/env"
export FLATPAK_USER_DIR=$HOME/.local/share/flatpak

# Hide real input and KMS devices; keep only the render node.
bwrap --dev-bind / / --tmpfs /dev/input --tmpfs /dev/dri --dev-bind /dev/dri/renderD128 /dev/dri/renderD128 -- \
  mutter --wayland --headless --no-x11 --virtual-monitor 1280x800 --wayland-display wayland-gnome \
  >"$scratch/mutter.log" 2>&1 &
mutter_pid=$!
cleanup() {
  kill "$mutter_pid" 2>/dev/null || true
  scripts/nested/session.sh stop "$state" || true
}
trap cleanup EXIT
for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/wayland-gnome" ] && break; sleep 0.2; done
[ -S "$XDG_RUNTIME_DIR/wayland-gnome" ] || { echo "mutter socket did not appear; see $scratch/mutter.log" >&2; exit 1; }
export WAYLAND_DISPLAY=wayland-gnome
sleep 1

{
  echo "# gnome (headless mutter), $(date -Is)"
  echo "mutter: $(mutter --version | head -n1)"
  echo "flatpak: $(flatpak --version)"
} >"$ev/gnome-versions.txt"

"$native" --tag gnome --hold 2 >"$ev/gnome-native.log" 2>&1 || true
flatpak run "$app" --tag gnome --hold 2 >"$ev/gnome-flatpak.log" 2>&1 || true
# Which socket the sandbox really gets, and Flatpak's own decision.
flatpak run -vv --command=sh "$app" -c "echo WAYLAND_DISPLAY=\$WAYLAND_DISPLAY; ls -la /run/flatpak/ /run/user/\$(id -u)/; grep -E \"wayland\" /proc/self/mountinfo" \
  >"$ev/gnome-flatpak-sandbox-socket.txt" 2>"$scratch/flatpak-vv.log" || true
grep -i -E "security context|security_context|Wayland socket" "$scratch/flatpak-vv.log" | cut -c1-300 >>"$ev/gnome-flatpak-sandbox-socket.txt" || true
echo "done: gnome"
