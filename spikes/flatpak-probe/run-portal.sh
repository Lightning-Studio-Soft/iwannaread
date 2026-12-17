#!/usr/bin/env bash
# S4 stretch: ScreenCast portal capture from inside the Flatpak, on nested sway
# with xdg-desktop-portal + xdg-desktop-portal-wlr + PipeWire + WirePlumber,
# all on a private session bus. Run inside `nix develop`, from the repo root,
# after building and installing the Flatpak (docs/spikes/S4-flatpak-sandbox.md):
#
#   spikes/flatpak-probe/run-portal.sh <display-number> [flatpak-first|native-first]
set -euo pipefail

disp=${1:?display number}
order=${2:-flatpak-first}   # or native-first
repo=$(pwd)
ev=$repo/docs/verification/phase0/flatpak
scratch=$repo/.cache/flatpak-probe/portal
state=$repo/.cache/flatpak-probe/sessions/portal
native=$repo/spikes/flatpak-probe/target/release/flatpak-probe
app=dev.iwannaread.FlatpakProbe
mkdir -p "$ev" "$scratch"
rm -f "$ev"/portal-sway-*
rm -f "$scratch"/*.png "$scratch"/*.log

store() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -v -E -- '-(man|doc|dev|lib)$' | head -n1; }
XDP=$(store xdg-desktop-portal)
XDPW=$(store xdg-desktop-portal-wlr)
PW=$(store pipewire)
WP=$(store wireplumber)

scripts/nested/session.sh stop "$state" 2>/dev/null || true
scripts/nested/session.sh start sway "$disp" "$state"
# shellcheck disable=SC1091
source "$state/env"
export XDG_CURRENT_DESKTOP=sway
export FLATPAK_USER_DIR=$HOME/.local/share/flatpak

pids=()
cleanup() {
  for ((i = ${#pids[@]} - 1; i >= 0; i--)); do kill "${pids[i]}" 2>/dev/null || true; done
  scripts/nested/session.sh stop "$state" || true
}
trap cleanup EXIT

wait_for() { local d=$((SECONDS + $1)); shift; until "$@" >/dev/null 2>&1; do ((SECONDS < d)) || return 1; sleep 0.2; done; }
has_name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ListNames | grep -q "\"$1\""; }

# WirePlumber must not touch real hardware: by default it enumerates and opens the
# host's ALSA cards, V4L2/libcamera cameras and BlueZ, which belong to the live session.
mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
cat >"$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/90-no-hardware.conf" <<EOF
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
  }
}
EOF
"$PW/bin/pipewire" >"$scratch/pipewire.log" 2>&1 &
pids+=($!)
wait_for 10 test -S "$XDG_RUNTIME_DIR/pipewire-0"
"$WP/bin/wireplumber" >"$scratch/wireplumber.log" 2>&1 &
pids+=($!)

mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal-wlr" "$XDG_CONFIG_HOME/xdg-desktop-portal"
# No interactive chooser: always share the headless output.
printf '[screencast]\nchooser_type=none\noutput_name=HEADLESS-1\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal-wlr/config"
printf '[preferred]\ndefault=wlr\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
"$XDPW/libexec/xdg-desktop-portal-wlr" -l DEBUG >"$scratch/xdpw.log" 2>&1 &
xdpw_pid=$!
pids+=($xdpw_pid)
"$XDP/libexec/xdg-permission-store" >"$scratch/permission-store.log" 2>&1 &
pids+=($!)
wait_for 10 has_name org.freedesktop.impl.portal.desktop.wlr
XDG_DESKTOP_PORTAL_DIR=$XDPW/share/xdg-desktop-portal/portals \
  "$XDP/libexec/xdg-desktop-portal" -v >"$scratch/xdp.log" 2>&1 &
pids+=($!)
wait_for 15 has_name org.freedesktop.portal.Desktop

{
  echo "# portal stack on nested sway, $(date -Is)"
  echo "sway: $(sway --version)"
  echo "xdg-desktop-portal: $XDP"
  echo "xdg-desktop-portal-wlr: $XDPW"
  echo "pipewire: $PW"
  echo "wireplumber: $WP"
  echo "flatpak: $(flatpak --version)"
  echo "app: $(flatpak --user info "$app" | grep -E 'Commit:' | xargs)"
} >"$ev/portal-sway-versions.txt"

# A toplevel that redraws every 100 ms, so the screencast always has damage
# (with a static screen xdpw can wait forever for the first frame).
foot -a foot sh -c 'while :; do date +%T.%N; sleep 0.1; done' >/dev/null 2>&1 &
pids+=($!)
# Something recognisable on screen: the native probe's magenta overlay.
"$native" --tag sway/portal --hold 240 >"$scratch/native-overlay.log" 2>&1 &
pids+=($!)
sleep 2

# xdpw 0.8.4 sometimes segfaults while tearing down a stream whose consumer
# stalled. Restore data lives in xdg-desktop-portal's permission store, not in
# xdpw, so record the crash and restart xdpw before the next session.
ensure_xdpw() { # ensure_xdpw <after-which-session>
  sleep 1
  kill -0 "$xdpw_pid" 2>/dev/null && return 0
  local st=0
  wait "$xdpw_pid" || st=$?
  echo "xdpw: died after $1 with status $st (139 = SIGSEGV); restarted" | tee -a "$ev/portal-sway-xdpw-restarts.txt"
  "$XDPW/libexec/xdg-desktop-portal-wlr" -l DEBUG >>"$scratch/xdpw.log" 2>&1 &
  xdpw_pid=$!
  pids+=("$xdpw_pid")
  wait_for 10 has_name org.freedesktop.impl.portal.desktop.wlr
}

# The same client natively, as a control: nix python3 + jeepney + GStreamer.
GST_OUT=$(nix build --no-link --print-out-paths nixpkgs#gst_all_1.gstreamer.out 2>/dev/null | head -n1)
GST_BIN=$(store gst_all_1.gstreamer.bin)
GST_BASE=$(store gst_all_1.gst-plugins-base)
GST_GOOD=$(store gst_all_1.gst-plugins-good)
PY=$(store python3)
PY_JEEPNEY=$(store python3Packages.jeepney)
native_portal() {
  PATH=$GST_BIN/bin:$PATH PYTHONPATH=$(echo "$PY_JEEPNEY"/lib/python3*/site-packages) \
    GST_PLUGIN_SYSTEM_PATH_1_0=$GST_OUT/lib/gstreamer-1.0:$GST_BASE/lib/gstreamer-1.0:$GST_GOOD/lib/gstreamer-1.0:$PW/lib/gstreamer-1.0 \
    GST_REGISTRY_1_0=$scratch/gst-registry.bin \
    "$PY/bin/python3" "$repo/spikes/flatpak-probe/portal-probe.py" "$@"
}

flatpak_pair() {
  # Flatpak, no restore token; then a new sandbox instance with that token.
  local token
  flatpak run --filesystem="$scratch" --command=portal-probe "$app" "$scratch/flatpak-portal-frame.png" \
    >"$ev/portal-sway-flatpak.log" 2>&1 || true
  ensure_xdpw "flatpak session 1"
  token=$(sed -n 's/^restore_token: //p' "$ev/portal-sway-flatpak.log")
  flatpak run --filesystem="$scratch" --command=portal-probe "$app" "$scratch/flatpak-portal-frame-restored.png" "$token" \
    >"$ev/portal-sway-flatpak-restore.log" 2>&1 || true
  ensure_xdpw "flatpak session 2"
}
native_pair() {
  # The native control, same two steps.
  local token
  native_portal "$scratch/native-portal-frame.png" >"$ev/portal-sway-native.log" 2>&1 || true
  ensure_xdpw "native session 1"
  token=$(sed -n 's/^restore_token: //p' "$ev/portal-sway-native.log")
  native_portal "$scratch/native-portal-frame-restored.png" "$token" >"$ev/portal-sway-native-restore.log" 2>&1 || true
  ensure_xdpw "native session 2"
}
if [ "$order" = native-first ]; then native_pair; flatpak_pair; else flatpak_pair; native_pair; fi
echo "order: $order" >>"$ev/portal-sway-versions.txt"

scripts/nested/shot.sh "$state" "$scratch/screen.png"
for f in flatpak-portal-frame flatpak-portal-frame-restored native-portal-frame native-portal-frame-restored; do
  if [ -s "$scratch/$f.png" ]; then
    n=$(magick "$scratch/$f.png" -alpha off -fill black +opaque "#FF00FF" -fill white -opaque "#FF00FF" -format '%[fx:round(mean*w*h)]' info:)
    echo "pixel-probe $f: $n px of #FF00FF; size=$(magick identify -format '%wx%h' "$scratch/$f.png")" | tee -a "$ev/portal-sway-pixel-probe.txt"
  else
    echo "pixel-probe $f: no frame" | tee -a "$ev/portal-sway-pixel-probe.txt"
  fi
done
for f in flatpak-portal-frame flatpak-portal-frame-restored; do
  [ -s "$scratch/$f.png" ] && magick "$scratch/$f.png" -resize 640x "$ev/portal-sway-$f.png"
done
grep -i -E "screencast|restore|persist|app_id|app id|flatpak|XdpAppInfo" "$scratch/xdp.log" | cut -c1-240 | head -60 >"$ev/portal-sway-xdp.log" || true
# xdpw stream events, repeated lines counted.
grep -E "stream state|Format negotiated|out of buffers|session closed|destroying|ERROR" "$scratch/xdpw.log" | cut -c21- | uniq -c >"$ev/portal-sway-xdpw.log" || true
echo "done: portal"
