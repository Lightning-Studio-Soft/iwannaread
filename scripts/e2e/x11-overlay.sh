#!/usr/bin/env bash
# The real overlay on the X11 backend, on a nested X server with a window
# manager from nixpkgs: Xvfb, openbox and picom (a compositing manager, so
# ARGB windows blend), with iwr-stimulus fullscreen as the game.
#
#   nix develop -c scripts/e2e/x11-overlay.sh <display> <out-dir> [run [FRAMES_DIR]]
#
# Knobs: IWR_X11_OVERRIDE_REDIRECT=1 (the overlay's override-redirect mode),
# IWR_X11_E2E_DPI=N (Xft.dpi; default 96), IWR_X11_E2E_NO_PICOM=1 (no
# compositing manager: the control for "real transparency").
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - detection picks X11 and the window has the S1 recipe (ARGB visual,
#     ABOVE, UTILITY, WM_HINTS input=False, SKIP_TASKBAR/PAGER), as the X
#     server reports it (iwr-x11-probe);
#   - real transparency: the game shows unchanged where nothing is drawn and
#     blended under the panel;
#   - the overlay stays above the focused fullscreen game;
#   - Reading: the input shape is the grip only, a click on the panel body
#     reaches the game, keys reach the game;
#   - Arrange: the input shape is the whole surface, the panel takes the
#     click and a drag moves it;
#   - the game keeps the focus all along.
set -uo pipefail
comp=openbox
disp=${1:?display}; out=${2:?out dir}; mode=${3:-overlay}; frames=${4:-}
source "$(dirname "$0")/lib.sh"
# IWR_X11_E2E_BIN: another build's binaries (an A/B of two commits).
bin=${IWR_X11_E2E_BIN:-$bin}
mkdir -p "$state/work" "$state/config" "$state/data"
rt=$(iwr_rt_dir "$disp") || exit 1
xwininfo -display ":$disp" -root >/dev/null 2>&1 && { echo "display :$disp is in use" >&2; exit 2; }
rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
for b in iwannaread iwr-stimulus iwr-x11-probe iwr-hdmi-sim; do
  [ -x "$bin/$b" ] || { echo "build $b first" >&2; exit 2; }
done

# A private environment: never the live session.
unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
export RUST_LOG=${RUST_LOG:-info}
use_wl_input=0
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

# Xvfb and openbox (the flake's $IWR_OPENBOX) through the shared X11 session
# script; Xft.dpi in the root's RESOURCE_MANAGER (Xvfb runs with -noreset,
# which keeps root properties when the last client leaves).
"$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 "${IWR_X11_E2E_DPI:-96}" || exit 2
# shellcheck disable=SC1091
source "$state/env"
export IWR_XVFB_DISPLAY=$DISPLAY IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1
dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
  3>"$state/bus" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
export DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus")
xprop -root RESOURCE_MANAGER | tee "$out/resource-manager.txt"
# The compositing manager, the flake's $IWR_PICOM (a path, not a shell
# package: a larger shell environment broke linking with E2BIG).
if [ -z "${IWR_X11_E2E_NO_PICOM:-}" ]; then
  "${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
  pids+=($!)
  sleep 2
fi

probe() { "$bin/iwr-x11-probe" iwannaread-overlay iwr-stimulus | tee "$out/probe-$1.json"; }
q() { jq -r "$1" "$out/probe-$2.json"; }
ov() { echo ".windows[] | select(.class | test(\"iwannaread-overlay\"))"; }
shot() { import -window root "$out/$1"; }
key() { xdotool key --delay 80 "$@"; sleep 0.3; }
work=$state/work

# ------------------------------------------------------------- run mode ---
# `x11-overlay.sh <display> <out> run [FRAMES_DIR]`: the whole app, `iwannaread
# run`, on this X server, reading a folder of frames as a capture card
# (`--capture card:frames:DIR`, as scripts/e2e/mirror.sh does on sway) with
# real OCR and a real translator (OPUS-MT, local; IWR_X11_E2E_TRANSLATOR
# overrides). Without FRAMES_DIR it plays two visual-novel screens of the card
# simulator (licence-clean). Proves that a translation reaches the X11
# overlay: the mirror panel shows the frame with English text drawn over the
# Japanese line.
if [ "$mode" = run ]; then
  export IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
  export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
  if [ -z "$frames" ]; then
    frames=$work/clip; rows=$work/rows
    mkdir -p "$frames/pics"
    "$bin/iwr-hdmi-sim" --png-out "$rows" --scene vn >/dev/null || exit 2
    cp "$rows/row-01.png" "$frames/pics/a.png"; cp "$rows/row-02.png" "$frames/pics/b.png"
    # 90 frames of each line: 3 s at 30 fps, about 30 s in a debug build,
    # which decodes about 3 frames a second. The folder loops.
    for i in $(seq 0 89); do ln -s pics/a.png "$(printf '%s/%05d.png' "$frames" "$i")"; done
    for i in $(seq 90 179); do ln -s pics/b.png "$(printf '%s/%05d.png' "$frames" "$i")"; done
  fi
  "$bin/iwannaread" run --capture "card:frames:$frames" --translator "${IWR_X11_E2E_TRANSLATOR:-opus-mt}" --tm off \
    --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl" >"$out/app.log" 2>&1 &
  app=$!; pids+=($app)
  for _ in $(seq 300); do ctl status >/dev/null 2>&1 && break; kill -0 "$app" 2>/dev/null || break; sleep 0.2; done
  status >"$work/r0.json"
  check "run: the app reports the x11 backend" test "$(jq -r .backend "$work/r0.json")" = x11
  # A translation on screen: a block with Latin text (OCR and the model in a
  # debug build take a while).
  got=""
  for _ in $(seq 240); do
    ctl status >"$work/r1.json" 2>/dev/null
    got=$(jq -r '[.blocks[]? | .text | select(test("[A-Za-z]{3}"))] | first // empty' "$work/r1.json")
    [ -n "$got" ] && break; kill -0 "$app" 2>/dev/null || break
    sleep 0.5
  done
  # The translation streams in: wait until it stops changing.
  for _ in $(seq 60); do
    sleep 1
    now=$(ctl status 2>/dev/null | jq -r '[.blocks[]? | .text | select(test("[A-Za-z]{3}"))] | first // empty')
    [ "$now" = "$got" ] && break
    got=$now
  done
  status >"$work/r1.json"
  jq '{panel, blocks: [.blocks[]? | {text, rect, original}]}' "$work/r1.json" >"$out/run-blocks.json"
  echo "translation on screen: $got" | tee "$out/run-translation.txt"
  check "run: a translation (Latin text) is drawn in the overlay" test -n "$got"
  xdotool mousemove 5 5; sleep 0.3
  shot 10-run-translation.png
  probe run >/dev/null
  check "run: the overlay window is ARGB and on top" \
    bash -c "test \"\$(jq -r '$(ov) | .depth' '$out/probe-run.json')\" = 32 && jq -r '.root.stacking_bottom_to_top[-1].class' '$out/probe-run.json' | grep -q iwannaread-overlay"
  # The mirror shows the frame: the panel is not a flat backplate.
  read -r px py pw ph < <(jq -r '.panel | [.x, .y, .width, .height] | map(round) | @tsv' "$work/r1.json")
  sd=$(magick "$out/10-run-translation.png" -crop "$((pw - 40))x$((ph - 40))+$((px + 20))+$((py + 20))" +repage \
    -colorspace gray -format '%[fx:int(1000*standard_deviation)]' info:)
  echo "mirror panel $px,$py ${pw}x$ph: grey stddev $sd" | tee -a "$out/pixels.txt"
  check "run: the mirror panel shows the picture (not flat)" test "$sd" -ge 20
  # The next line replaces the first one's translation.
  first=$got; next=""
  for _ in $(seq 240); do
    ctl status >"$work/r2.json" 2>/dev/null
    next=$(jq -r '[.blocks[]? | .text | select(test("[A-Za-z]{3}"))] | first // empty' "$work/r2.json")
    [ -n "$next" ] && [[ "$next" != "$first"* && "$first" != "$next"* ]] && break; kill -0 "$app" 2>/dev/null || break
    sleep 0.5
  done
  for _ in $(seq 60); do
    [ -n "$next" ] || break
    sleep 1
    now=$(ctl status 2>/dev/null | jq -r '[.blocks[]? | .text | select(test("[A-Za-z]{3}"))] | first // empty')
    [ "$now" = "$next" ] && break
    next=$now
  done
  echo "next translation: $next" | tee -a "$out/run-translation.txt"
  check "run: the next line's translation replaces the first" bash -c "[[ -n \"\$1\" && \"\$1\" != \"\$2\"* && \"\$2\" != \"\$1\"* ]]" _ "$next" "$first"
  xdotool mousemove 5 5; sleep 0.3
  shot 11-run-next-line.png
  ctl quit >/dev/null 2>&1
  for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
  check "run: no panic" test -z "$(grep -l panicked "$out/app.log")"
  sed 's/\x1b\[[0-9;]*m//g' "$out/app.log" | grep -E 'x11 (backend|window|input region)|alpha mode|Selected format' >"$out/backend.log" || true
  e2e_finish "\"display\":$disp,\"mode\":\"run\",\"translator\":\"${IWR_X11_E2E_TRANSLATOR:-opus-mt}\""
fi

# The game: fullscreen, focused, logging its input.
"$bin/iwr-stimulus" --fullscreen --cjk-font --title iwr-game --log "$work/game.jsonl" >"$state/game.log" 2>&1 &
pids+=($!)
# Ready means: the window covers the screen, the game logged its focus, and
# the screen shows its picture (not the black of a window that has not drawn
# yet). Waited on, not slept: at load ~70 the fullscreen resize and the first
# focus came after a fixed second, so the focus check saw them as losses.
game=""
for _ in $(seq 150); do
  game=$(xdotool search --name '^iwr-game$' 2>/dev/null | head -n1)
  if [ -n "$game" ] && xwininfo -id "$game" 2>/dev/null | grep -q 'Width: 1280' \
    && grep -q '"focused":true' "$work/game.jsonl" 2>/dev/null \
    && [ "$(import -window root -crop 64x64+600+300 +repage png:- 2>/dev/null | magick png:- -format '%[fx:int(1000*mean)]' info:)" -gt 50 ]; then
    break
  fi
  sleep 0.2
done
sleep 0.5
game=$(printf '%#x' "$game")
echo "game window: $game" >"$out/game-window.txt"
shot 00-game-alone.png

"$bin/iwannaread" probe >"$out/iwannaread-probe.json" 2>/dev/null
check "detection picks the X11 backend (no WAYLAND_DISPLAY)" \
  test "$(jq -r '.backend' "$out/iwannaread-probe.json")" = x11
check "probe calls it implemented" test "$(jq -r '.implemented' "$out/iwannaread-probe.json")" = true

game_lines=$(wc -l <"$work/game.jsonl")
"$bin/iwannaread" overlay --log "$work/overlay.jsonl" \
  --panel 240,560,800,150 >"$out/overlay.log" 2>&1 &
ovpid=$!; pids+=($ovpid)
for _ in $(seq 150); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1.5
status >"$work/s0.json"
check "the overlay reports the x11 backend" test "$(jq -r .backend "$work/s0.json")" = x11
probe reading >/dev/null
xdotool mousemove 5 5; sleep 0.3
shot 01-reading.png

check "the overlay window has a 32-bit TrueColor (ARGB) visual" \
  test "$(q "$(ov) | \"\(.depth) \(.visual_class)\"" reading)" = "32 TRUE_COLOR"
check "_NET_WM_STATE has ABOVE, SKIP_TASKBAR and SKIP_PAGER" \
  test "$(q "$(ov) | .net_wm_state | map(select(. == \"_NET_WM_STATE_ABOVE\" or . == \"_NET_WM_STATE_SKIP_TASKBAR\" or . == \"_NET_WM_STATE_SKIP_PAGER\")) | length" reading)" = 3
check "_NET_WM_WINDOW_TYPE is UTILITY" \
  test "$(q "$(ov) | .net_wm_window_type[0]" reading)" = _NET_WM_WINDOW_TYPE_UTILITY
check "WM_HINTS input = False" test "$(q "$(ov) | .wm_hints_input" reading)" = false
# Override-redirect by default everywhere but GNOME.
or_expected=$([ "${IWR_X11_OVERRIDE_REDIRECT:-1}" = 1 ] && echo true || echo false)
check "override-redirect is $or_expected" test "$(q "$(ov) | .override_redirect" reading)" = "$or_expected"
check "the window covers the output (1280x800 at 0,0)" \
  test "$(q "$(ov) | .geometry | map(tostring) | join(\",\")" reading)" = "0,0,1280,800"
# Reading: the input shape is the app's input region (grip and close mark).
# The shape covers the grip's logical rect with whole pixels.
# ctl status is in logical pixels; the screen in root pixels (Xft.dpi / 96).
scale=$(awk -v d="${IWR_X11_E2E_DPI:-96}" 'BEGIN { print d / 96 }')
read -r gx gy gw gh < <(jq -r --argjson s "$scale" '.input_region[0] | [.x, .y, .width, .height] | map(. * $s) | "\(.[0]) \(.[1]) \(.[2]) \(.[3])"' "$work/s0.json")
read -r sx sy sw sh < <(q "$(ov) | .input_shape[0] | map(tostring) | join(\" \")" reading)
echo "grip $gx,$gy ${gw}x$gh; input shape $sx,$sy ${sw}x$sh" | tee -a "$out/pixels.txt"
check "Reading: the input shape is the app's region (at most 2 rects, the first covering the grip in whole pixels)" \
  awk -v n="$(q "[$(ov) | .input_shape[]] | length" reading)" -v gx="$gx" -v gy="$gy" -v gw="$gw" -v gh="$gh" \
    -v s="$scale" -v sx="$sx" -v sy="$sy" -v sw="$sw" -v sh="$sh" \
    'BEGIN { exit !(n >= 1 && n <= 2 && sx <= gx && sy <= gy && sx + sw >= gx + gw && sy + sh >= gy + gh && sw <= gw + 2 * s + 1 && sh <= gh + 2 * s + 1) }'
focus0=$(q .root.focus reading)
check "the game has the input focus, not the overlay" test "$focus0" = "$game"
check "the game is the active window" test "$(q .root.active reading)" = "$game"
top=$(q '.root.stacking_bottom_to_top[-1].class' reading)
check "the overlay is the topmost window, above the fullscreen game" grep -q iwannaread-overlay <<<"$top"

# Transparency: where nothing is drawn the game is unchanged; under the
# panel it is blended (neither the game nor an opaque fill).
pix() { magick "$1" -format "%[fx:int(255*p{$2,$3}.r)],%[fx:int(255*p{$2,$3}.g)],%[fx:int(255*p{$2,$3}.b)]" info:; }
same_px() { test "$(pix "$out/00-game-alone.png" "$1" "$2")" = "$(pix "$out/01-reading.png" "$1" "$2")"; }
check "transparent: the game shows unchanged away from the panel (4 probes)" \
  bash -c "$(declare -f pix same_px); out=$out; same_px 100 100 && same_px 1180 100 && same_px 640 300 && same_px 100 780"
read -r px py pw ph < <(jq -r --argjson s "$scale" '.panel | [.x, .y, .width, .height] | map(. * $s | round) | "\(.[0]) \(.[1]) \(.[2]) \(.[3])"' "$work/s0.json")
bx=$((px + 12)); by=$((py + ph - 12))
g=$(pix "$out/00-game-alone.png" $bx $by); o=$(pix "$out/01-reading.png" $bx $by)
echo "panel corner probe ($bx,$by): game $g, overlay $o" | tee -a "$out/pixels.txt"
check "blended: the panel's backplate changes the game pixel without hiding it" test "$g" != "$o"

# Reading: a click on the panel body goes to the game.
game_clicks() { grep -c '"pointer_press"' "$work/game.jsonl"; }
c0=$(game_clicks); p0=$(jq .pointer_presses "$work/s0.json")
click $((px + pw / 2)) $((py + ph / 2 + 20)); sleep 0.5
status >"$work/s1.json"
check "Reading: a click on the panel body reaches the game" test "$(game_clicks)" -gt "$c0"
check "Reading: the overlay did not get that click" test "$(jq .pointer_presses "$work/s1.json")" = "$p0"
k0=$(grep -c '"key_press"' "$work/game.jsonl")
key a b
check "keys typed with the pointer over the panel reach the game" \
  test "$(grep -c '"key_press"' "$work/game.jsonl")" -ge $((k0 + 2))

# Arrange: the whole surface takes the pointer.
ctl arrange >/dev/null; sleep 1
status >"$work/s2.json"
probe arrange >/dev/null
check "Arrange: the input shape is the whole window" \
  test "$(q "$(ov) | .input_shape | map(map(tostring) | join(\",\")) | join(\" \")" arrange)" = "0,0,1280,800"
c1=$(game_clicks); p1=$(jq .pointer_presses "$work/s2.json")
click $((px + pw / 2)) $((py + ph / 2 + 20)); sleep 0.5
status >"$work/s3.json"
check "Arrange: the panel takes the click" test "$(jq .pointer_presses "$work/s3.json")" -gt "$p1"
check "Arrange: the game did not get it" test "$(game_clicks)" = "$c1"
xdotool mousemove 5 5; sleep 0.3
shot 02-arrange.png
# Arrange ends by itself after 6 s without input (ARRANGE_IDLE). At load ~140
# the screenshot above took long enough that the drag landed in Reading
# (arrange_idle_exit in overlay.jsonl, the panel did not move); A/B runs of
# both builds: docs/verification/phase2/x11/drag-ab/. So enter Arrange
# again if it ended, and wait for the panel to move instead of sleeping.
if [ "$(status | jq -r .mode)" != arrange ]; then
  echo "Arrange ended before the drag (idle exit); entering it again" | tee -a "$out/pixels.txt"
  ctl arrange >/dev/null
  for _ in $(seq 50); do [ "$(status | jq -r .mode)" = arrange ] && break; sleep 0.1; done
fi
drag $((px + pw / 2)) $((py + ph / 2 + 20)) $((px + pw / 2)) $((py + ph / 2 - 280)) 8
for _ in $(seq 50); do
  status >"$work/s4.json"
  [ "$(jq --argjson s "$scale" '.panel.y * $s | round' "$work/s4.json")" -lt $((py - 150)) ] && break
  sleep 0.1
done
ny=$(jq --argjson s "$scale" '.panel.y * $s | round' "$work/s4.json")
echo "drag: panel y $py -> $ny" | tee -a "$out/pixels.txt"
check "Arrange: a drag moves the panel up (y $py -> $ny)" test "$ny" -lt $((py - 150))
xdotool mousemove 5 5; sleep 0.3
shot 03-arrange-dragged.png
probe after-arrange >/dev/null
check "the game kept the focus through Arrange and the drag" \
  test "$(q '.root.focus' after-arrange)" = "$game"
ctl read >/dev/null; sleep 0.8
probe back-to-reading >/dev/null
check "back in Reading: the input shape shrinks to the grip again" \
  test "$(q "[$(ov) | .input_shape[]] | length" back-to-reading)" -le 2

# The game raised and activated again (as a game does when it redraws its
# fullscreen window or the user alt-tabs back): the overlay must stay above.
xdotool windowactivate "$game" 2>/dev/null; xdotool windowraise "$game" 2>/dev/null; sleep 1
probe raised >/dev/null
xdotool mousemove 5 5; sleep 0.3
shot 04-after-game-raised.png
top=$(q '.root.stacking_bottom_to_top[-1].class' raised)
echo "top after the game was raised: $top" | tee -a "$out/pixels.txt"
check "after the game is activated and raised, the overlay is still topmost" grep -q iwannaread-overlay <<<"$top"
o2=$(pix "$out/04-after-game-raised.png" $bx $((by - (py - ny))))
g2=$(pix "$out/00-game-alone.png" $bx $((by - (py - ny))))
echo "panel probe after raise: game $g2, screen $o2" | tee -a "$out/pixels.txt"
check "the panel is still drawn over the game after the raise" test "$g2" != "$o2"

# Over every step above (map, clicks, keys, Arrange, the drag, the raise).
game_focus_lost=$(tail -n +"$((game_lines + 1))" "$work/game.jsonl" | grep -c '"focused":false' || true)
check "the game never lost focus while the overlay ran (no focus=false in its log)" test "$game_focus_lost" = 0

# A window mapped after the overlay starts on top of the stacking order
# (a launcher, a second game): an override-redirect overlay must re-raise
# itself; a managed one relies on the window manager's layers.
"$bin/iwr-stimulus" --fullscreen --cjk-font --title iwr-game2 --log "$work/game2.jsonl" >"$state/game2.log" 2>&1 &
pids+=($!); g2pid=$!
for _ in $(seq 100); do grep -q '"resized"' "$work/game2.jsonl" 2>/dev/null && break; sleep 0.1; done
sleep 1.5
probe second-game >/dev/null
xdotool mousemove 5 5; sleep 0.3
shot 05-second-game-mapped.png
top=$(q '.root.stacking_bottom_to_top[-1].class' second-game)
echo "top after a second fullscreen window was mapped: $top" | tee -a "$out/pixels.txt"
check "a fullscreen window mapped after the overlay does not cover it" grep -q iwannaread-overlay <<<"$top"
raises=$(grep -c 'x11 re-raised' "$out/overlay.log" || true)
echo "re-raises logged: $raises" | tee -a "$out/pixels.txt"
if [ "$or_expected" = true ]; then
  check "the override-redirect overlay re-raised itself (x11 re-raised in its log)" test "$raises" -ge 1
fi
kill "$g2pid" 2>/dev/null; sleep 1
xdotool windowactivate "$game" 2>/dev/null; sleep 0.5

cp "$work/game.jsonl" "$out/game.jsonl"; cp "$work/overlay.jsonl" "$out/overlay.jsonl"
grep -E 'x11 (backend|window|input region|re-raised|withdrawn)|alpha mode|Selected format' \
  "$out/overlay.log" >"$out/backend.log" || true
e2e_finish "\"display\":$disp,\"override_redirect\":$or_expected,\"dpi\":${IWR_X11_E2E_DPI:-96},\"picom\":$([ -z "${IWR_X11_E2E_NO_PICOM:-}" ] && echo true || echo false)"
