#!/usr/bin/env bash
# Two monitors with different DPIs on X11: Xvfb 3200x1080 cut into two RandR
# monitors, openbox and picom, iwr-stimulus windowed as the game, `iwannaread
# overlay` told where the game is by `ctl game-rect` from the X11 capture
# geometry (what `run` sends).
#
#   nix develop -c scripts/e2e/x11-monitors.sh <display> <out-dir>
#
# The layout (RandR 1.5 monitors, no Xft.dpi):
#   left  1280x800  px, 338 mm wide: 96 dpi, scale 1, logical (0,0 1280x800)
#   right 1920x1080 px, 339 mm wide: 144 dpi, scale 1.5, logical (1280,0 1280x720)
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - the backend reports both outputs with their own scale and logical rect;
#   - the capture's geometry for the game window uses the same logical
#     coordinates, on each monitor;
#   - the overlay opens on the game's monitor, covers exactly that monitor's
#     pixels, and draws at that monitor's scale; it moves with the game to the
#     other monitor and rescales;
#   - `ctl display copy` puts the copy on the other monitor; `ctl display
#     subtitle` brings it back;
#   - Xft.dpi set while running wins over RandR for every monitor.
set -uo pipefail
comp=openbox
disp=${1:?display}; out=${2:?out dir}
source "$(dirname "$0")/lib.sh"
mkdir -p "$state/work" "$state/config" "$state/data"
rt=$(iwr_rt_dir "$disp") || exit 1
xwininfo -display ":$disp" -root >/dev/null 2>&1 && { echo "display :$disp is in use" >&2; exit 2; }
rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
for b in iwannaread iwr-stimulus iwr-x11-probe iwr-capture-probe; do
  [ -x "$bin/$b" ] || { echo "build $b first" >&2; exit 2; }
done
[ -x "${IWR_XRANDR:-}" ] || { echo "needs \$IWR_XRANDR (nix develop)" >&2; exit 2; }

unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
export RUST_LOG=${RUST_LOG:-info}
pids=()
e2e_cleanup() {
  local p
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  for p in "${pids[@]}"; do kill -9 "$p" 2>/dev/null; done
  "$root/scripts/x11/session.sh" stop "$state"
}
trap e2e_cleanup EXIT
cat /proc/loadavg >"$out/loadavg.txt"

"$root/scripts/x11/session.sh" start "$disp" "$state" openbox 3200x1080 || exit 2
# shellcheck disable=SC1091
source "$state/env"
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
"$IWR_XRANDR" --setmonitor left 1280/338x800/211+0+0 screen >/dev/null
"$IWR_XRANDR" --setmonitor right 1920/339x1080/191+1280+0 none >/dev/null
"$IWR_XRANDR" --listmonitors | tee "$out/monitors.txt"
dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
  3>"$state/bus" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
export DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus")
"${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
pids+=($!)
sleep 2

work=$state/work
probe() { "$bin/iwr-x11-probe" iwannaread-overlay iwr-stimulus >"$out/probe-$1.json"; }
q() { jq -r "$1" "$out/probe-$2.json"; }
ov() { echo ".windows[] | select(.class | test(\"iwannaread-overlay\"))"; }
shot() { import -window root "$out/$1"; }
blog() { sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log"; }
wait_status() { # wait_status <jq condition on ctl status> (20 s)
  local i
  for i in $(seq 100); do
    ctl status 2>/dev/null >"$work/w.json" && jq -e "$1" "$work/w.json" >/dev/null 2>&1 && return 0
    sleep 0.2
  done
  return 1
}
# The game window's geometry from the X11 capture provider: logical rect.
geometry() {
  "$bin/iwr-capture-probe" geometry --title iwr-game --provider xwayland >"$out/geometry-$1.json" 2>"$work/geometry-$1.log"
  jq -r '.geometry.global | map(round) | @tsv' "$out/geometry-$1.json"
}
# The overlay window's root geometry once it has settled on <monitor px rect>.
wait_overlay() {
  local i
  for i in $(seq 60); do
    probe "$1"
    [ "$(q "[$(ov) | select(.map_state == \"Viewable\" or .map_state == \"VIEWABLE\") | .geometry] | first | tostring" "$1")" = "$2" ] && return 0
    sleep 0.25
  done
  return 1
}

# The game, windowed on the left monitor.
"$bin/iwr-stimulus" --size 960x540 --cjk-font --title iwr-game --log "$work/game.jsonl" >"$state/game.log" 2>&1 &
pids+=($!)
game=""
for _ in $(seq 150); do
  game=$(xdotool search --name '^iwr-game$' 2>/dev/null | head -n1)
  [ -n "$game" ] && xwininfo -id "$game" 2>/dev/null | grep -q 'Map State: IsViewable' && break
  sleep 0.2
done
xdotool windowmove "$game" 160 130; sleep 1

"$bin/iwannaread" overlay --log "$work/overlay.jsonl" --text "Two monitors, two scales" >"$out/overlay.log" 2>&1 &
pids+=($!)
wait_status '.backend == "x11" and (.outputs | length) == 2'
status >"$work/s0.json"
blog | grep -a 'x11 backend' | tail -n1 >"$out/backend-outputs.txt"
check "the app sees two outputs: left (0,0 1280x800) and right logical (1280,0 1280x720)" \
  jq -e '.outputs == [["left", {"x":0,"y":0,"width":1280,"height":800}], ["right", {"x":1280,"y":0,"width":1280,"height":720}]]' "$work/s0.json"
check "the backend gives left scale 1 and right scale 1.5 (RandR mm, no Xft.dpi)" \
  bash -c "grep -q 'name: \"left\".*scale: 1.0' '$out/backend-outputs.txt' && grep -q 'name: \"right\".*scale: 1.5' '$out/backend-outputs.txt'"

# ------------------------------------------------------------ left monitor ---
read -r gx gy gw gh < <(geometry left)
echo "game on the left: logical $gx,$gy ${gw}x$gh" | tee "$out/game-rects.txt"
check "capture geometry on the left monitor is the window's root rect (scale 1)" \
  test "$gx $gy $gw $gh" = "$(xwininfo -id "$game" | awk '/Absolute upper-left X/{x=$NF} /Absolute upper-left Y/{y=$NF} /Width:/{w=$NF} /Height:/{h=$NF} END{print x, y, w, h}')"
ctl game-rect "$gx" "$gy" "$gw" "$gh" >/dev/null
wait_status '.output == "left"'
check "the overlay is on the game's monitor (left)" test "$(jq -r .output "$work/w.json")" = left
wait_overlay left '[0,0,1280,800]'
check "the overlay window covers exactly the left monitor's pixels" \
  test "$(q "[$(ov) | .geometry] | first | tostring" left)" = '[0,0,1280,800]'
xdotool mousemove 3190 1070; sleep 0.5
shot 08-left-monitor-scale-1.png
status >"$work/s-left.json"

# ----------------------------------------------- the game moves to the right ---
xdotool windowmove "$game" 1580 150; sleep 1
read -r gx gy gw gh < <(geometry right)
read -r ax ay aw ah < <(xwininfo -id "$game" | awk '/Absolute upper-left X/{x=$NF} /Absolute upper-left Y/{y=$NF} /Width:/{w=$NF} /Height:/{h=$NF} END{print x, y, w, h}')
want=$(awk -v x="$ax" -v y="$ay" -v w="$aw" -v h="$ah" 'BEGIN { printf "%d %d %d %d", 1280 + (x - 1280) / 1.5 + 0.5, y / 1.5 + 0.5, w / 1.5 + 0.5, h / 1.5 + 0.5 }')
echo "game on the right: logical $gx,$gy ${gw}x$gh; root px $ax,$ay ${aw}x$ah, so logical should be $want" | tee -a "$out/game-rects.txt"
check "capture geometry on the right monitor is logical: 1280 + (px - 1280) / 1.5, px / 1.5" test "$gx $gy $gw $gh" = "$want"
ctl game-rect "$gx" "$gy" "$gw" "$gh" >/dev/null
wait_status '.output == "right"'
check "the overlay moved with the game to the right monitor" test "$(jq -r .output "$work/w.json")" = right
wait_overlay right '[1280,0,1920,1080]'
check "the overlay window covers exactly the right monitor's pixels" \
  test "$(q "[$(ov) | .geometry] | first | tostring" right)" = '[1280,0,1920,1080]'
check "the backend opened it at scale 1.5" bash -c "sed 's/\x1b\[[0-9;]*m//g' '$out/overlay.log' | grep -a 'x11 window opened' | tail -n1 | grep -q 'scale=1.5'"
status >"$work/s-right.json"
# The panel in root pixels: right origin + (logical - 1280) * 1.5; it should
# sit within the game window's pixels horizontally.
read -r ppx ppw < <(jq -r '.panel | [1280 + (.x - 1280) * 1.5, .width * 1.5] | map(round) | @tsv' "$work/s-right.json")
echo "panel on the right: logical $(jq -c .panel "$work/s-right.json"), root px x $ppx width $ppw" | tee -a "$out/game-rects.txt"
xdotool mousemove 5 1070; sleep 0.5
shot 09-right-monitor-scale-1.5.png

# ------------------------------------------------------------- ctl display ---
# A copy needs an area: a strip of the game window (logical, on the right).
ctl area "$((gx + 40))" "$((gy + 200))" 560 120 >/dev/null
ctl display copy >/dev/null
wait_status '.display == "copy" and .output == "left"'
check "with an area set, ctl display copy puts the copy on the other monitor (left)" \
  test "$(jq -r '"\(.display) \(.output)"' "$work/w.json")" = "copy left"
wait_overlay copy '[0,0,1280,800]'
shot 10-copy-on-the-other-monitor.png
ctl display subtitle >/dev/null
ctl game-rect "$gx" "$gy" "$gw" "$gh" >/dev/null
wait_status '.display == "subtitle" and .output == "right"'
check "ctl display subtitle brings it back over the game (right)" \
  test "$(jq -r '"\(.display) \(.output)"' "$work/w.json")" = "subtitle right"

# ------------------------------------------------------- Xft.dpi wins ---
xprop -root -f RESOURCE_MANAGER 8s -set RESOURCE_MANAGER "$(printf 'Xft.dpi:\t192\n')"
for _ in $(seq 50); do blog | grep -a 'x11 outputs' | tail -n1 | grep -q 'name: "right".*scale: 2.0' && break; sleep 0.2; done
blog | grep -a 'x11 outputs' | tail -n1 >"$out/backend-outputs-xft192.txt"
check "Xft.dpi 192 set while running: both monitors scale 2" \
  bash -c "grep -q 'name: \"left\".*scale: 2.0' '$out/backend-outputs-xft192.txt' && grep -q 'name: \"right\".*scale: 2.0' '$out/backend-outputs-xft192.txt'"
wait_status '.outputs == [["left", {"x":0,"y":0,"width":640,"height":400}], ["right", {"x":640,"y":0,"width":960,"height":540}]]'
check "and the app's outputs are the monitors' pixels halved" \
  jq -e '.outputs == [["left", {"x":0,"y":0,"width":640,"height":400}], ["right", {"x":640,"y":0,"width":960,"height":540}]]' "$work/w.json"

blog | grep -aE 'x11 (backend|window|outputs)' >"$out/backend.log" || true
check "no panic" bash -c "! grep -q panicked '$out/overlay.log'"
e2e_finish "\"display\":$disp"
