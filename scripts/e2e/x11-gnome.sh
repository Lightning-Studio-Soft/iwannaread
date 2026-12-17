#!/usr/bin/env bash
# The real overlay on the X11 backend under GNOME (Mutter + XWayland), in the
# isolated headless GNOME Shell of scripts/gnome/session.sh, over a
# fullscreen game. Run inside `nix develop .#gnome`:
#
#   scripts/e2e/x11-gnome.sh <display> <out-dir> [foot|stimulus]
#
# The game: `foot` (default) is a Wayland client (foot --fullscreen running
# spikes/x11-overlay/scripts/fake-game.sh, which logs clicks, keys and focus);
# `stimulus` is iwr-stimulus started with WAYLAND_DISPLAY unset, so it is an
# X11 client as Wine and Proton games are. The session takes displays N and
# N+1. Session knobs (IWR_GNOME_SHELL, IWR_GNOME_FEATURES, ...) pass through.
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - detection picks X11 through XWayland; the window is managed (not
#     override-redirect) with the S1 recipe, as the X server reports it;
#   - Mutter stacks the managed ABOVE overlay over the focused fullscreen
#     game, also after a second fullscreen window maps;
#   - Reading: a click on the panel body reaches the game, keys reach the game;
#   - Arrange: the grown input shape is applied by withdraw and re-map, and the
#     panel takes the click (two cycles), a drag moves it; back in Reading
#     clicks pass again;
#   - Mutter's focus stays on the game, and the game logs no focus loss.
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}; game_kind=${3:-foot}
comp=gnome-$game_kind
source "$(dirname "$0")/lib.sh"
G=$root/scripts/gnome
SPIKE=$root/spikes/x11-overlay
for b in iwannaread iwr-stimulus iwr-x11-probe; do
  [ -x "$bin/$b" ] || { echo "build $b first" >&2; exit 2; }
done
command -v gnome-shell >/dev/null || { echo "run inside nix develop .#gnome" >&2; exit 2; }

mkdir -p "$state"
pids=()
e2e_cleanup() {
  local p
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  for p in "${pids[@]}"; do kill -9 "$p" 2>/dev/null; done
  "$G/session.sh" stop "$state" >/dev/null 2>&1
}
trap e2e_cleanup EXIT
"$G/session.sh" start "$disp" "$state" || exit 1
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "not an isolated runtime dir" >&2; exit 2 ;; esac
work=$state/work; mkdir -p "$work" "$state/app-config" "$state/app-data"
export XDG_CONFIG_HOME=$state/app-config XDG_DATA_HOME=$state/app-data
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1
export RUST_LOG=${RUST_LOG:-info}
cp "$state/log/audit.txt" "$out/isolation-audit.txt"
check "isolation audit (no real-bus connections, no login session)" grep -q "audit: PASS" "$out/isolation-audit.txt"
{
  echo "gnome-shell: $("${IWR_GNOME_SHELL:-gnome-shell}" --version)"
  echo "mutter: $(grep -oE 'using mutter [0-9.]+' "$state/log/gnome-shell.log" | head -n1 | cut -d' ' -f3)"
  echo "game: $game_kind"
  echo "date: $(date -Iseconds)"
} >"$out/versions.txt"

win() { "$G/windows.sh" "$state"; }
gshot() { "$G/shot.sh" "$state" "$out/$1" >/dev/null; }
gclick() { "$G/input.sh" "$state" move 5 5 >/dev/null; "$G/input.sh" "$state" click "$1" "$2" >/dev/null; sleep 0.6; }
gkey() { "$G/input.sh" "$state" key "$1" >/dev/null; sleep 0.4; }
park() { "$G/input.sh" "$state" move 5 5 >/dev/null; sleep 0.3; }
probe() { "$bin/iwr-x11-probe" iwannaread-overlay iwr-stimulus >"$out/probe-$1.json"; }
q() { jq -r "$1" "$out/probe-$2.json"; }
blog() { sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log"; } # the app's log without colours
# What Mutter picks under a point: the window owning the reactive actor there.
picked() { "$G/eval.sh" "$state" "(() => { let a = global.stage.get_actor_at_pos(imports.gi.Clutter.PickMode.REACTIVE, $1, $2); while (a && !a.meta_window) a = a.get_parent(); return a ? a.meta_window.title : null; })()"; }
ov() { echo ".windows[] | select(.class | test(\"iwannaread-overlay\"))"; }

# ------------------------------------------------------------------ game ---
game_log=$work/game.log
case "$game_kind" in
foot)
  foot --fullscreen --app-id=iwr-game --title=iwr-game "$SPIKE/scripts/fake-game.sh" "$game_log" \
    >"$work/foot.log" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do [ -s "$game_log.size" ] && break; sleep 0.2; done
  presses() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | grep -c '^button-press' || true; }
  keys() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | sed -n 's/^keys: //p' | tr -d '\n' | wc -c; }
  focus_lost() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | grep -c '^focus-out' || true; }
  ;;
stimulus)
  env -u WAYLAND_DISPLAY "$bin/iwr-stimulus" --fullscreen --title iwr-game \
    --log "$game_log" >"$work/stimulus.log" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do grep -q '"resized"' "$game_log" 2>/dev/null && break; sleep 0.2; done
  presses() { grep -c '"pointer_press"' "$game_log" || true; }
  keys() { grep -c '"key_press"' "$game_log" || true; }
  focus_lost() { grep -c '"focused":false' "$game_log" || true; }
  ;;
*) echo "game must be foot or stimulus" >&2; exit 2 ;;
esac
game_ok() { win | jq -e '.focus_window.title == "iwr-game" and .focus_window.fullscreen' >/dev/null; }
for _ in $(seq 50); do game_ok && break; sleep 0.2; done
sleep 1
win | jq . >"$out/windows-game-alone.json"
check "the game is fullscreen and focused ($(jq -r .focus_window.client "$out/windows-game-alone.json") client)" game_ok
read -r W H < <(jq -r '.focus_window.rect | "\(.[2]) \(.[3])"' "$out/windows-game-alone.json")
park
gshot 00-game-alone.png

# --------------------------------------------------------------- overlay ---
"$bin/iwannaread" probe >"$out/iwannaread-probe.json" 2>/dev/null
check "detection picks X11 through XWayland (GNOME has no layer-shell)" \
  test "$(jq -r .backend "$out/iwannaread-probe.json")" = x11
px=$(( (W - 800) / 2 )); py=$(( H - 240 )); pw=800; ph=150
fl0=$(focus_lost)
"$bin/iwannaread" overlay --log "$work/overlay.jsonl" --panel "$px,$py,$pw,$ph" >"$out/overlay.log" 2>&1 &
pids+=($!)
for _ in $(seq 600); do ctl status 2>/dev/null | jq -e .panel >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1.5
status >"$work/s0.json"
check "the overlay reports the x11 backend" test "$(jq -r .backend "$work/s0.json")" = x11
# The output as the backend told the app (on Mutter: the monitor cut to the
# work area, below the top bar's strut). `ctl status` reports the panel in
# global logical pixels, which are root pixels here (scale 1).
read -r OX OY OW OH < <(jq -r 'select(.event == "layout") | .outputs[0].rect | [.x, .y, .width, .height] | map(round) | @tsv' "$work/overlay.jsonl" | tail -n1)
read -r WX WY WW WH < <(xprop -root _NET_WORKAREA | grep -oE '[0-9]+' | head -n4 | paste -sd' ')
echo "output for the app: $OX,$OY ${OW}x$OH; X work area: $WX,$WY ${WW}x$WH" | tee -a "$out/pixels.txt"
P='.panel | [.x, .y, .width, .height] | map(round) | @tsv'
C='.panel | "\(.x + .width / 2 | round) \(.y + .height / 2 + 20 | round)"'
pj() { jq -r --argjson ox "$OX" --argjson oy "$OY" "$1" "$2"; }
win | jq . >"$out/windows-reading.json"
probe reading
park
gshot 01-reading.png

ovw() { echo ".stack_bottom_to_top | map(select(.title == \"iwannaread-overlay\"))"; }
above_game() { # above_game <windows.json>: the overlay actor is above every game actor
  jq -e '(.stack_bottom_to_top | map(.title)) as $t
    | ($t | index("iwannaread-overlay")) as $o
    | $o != null and ([$t | to_entries[] | select(.value | test("^iwr-game")) | .key] | all(. < $o))' "$1" >/dev/null
}
focus_game() { jq -e '.focus_window.title == "iwr-game"' "$1" >/dev/null; }
check "Mutter: the overlay is one x11 window, not fullscreen, ABOVE, skip-taskbar" \
  jq -e "$(ovw) | length == 1 and (.[0].client == \"x11\" and .[0].fullscreen == false and .[0].above and .[0].skip_taskbar)" "$out/windows-reading.json" >/dev/null
check "Mutter: the overlay stacks above the fullscreen game" above_game "$out/windows-reading.json"
check "Mutter: focus stays on the game after the overlay maps" focus_game "$out/windows-reading.json"
check "Mutter: the game is still fullscreen" \
  jq -e '[.stack_bottom_to_top[] | select(.title == "iwr-game") | .fullscreen] == [true]' "$out/windows-reading.json" >/dev/null
check "X: 32-bit TrueColor visual" test "$(q "$(ov) | \"\(.depth) \(.visual_class)\"" reading)" = "32 TRUE_COLOR"
check "X: managed (not override-redirect) on Mutter" test "$(q "$(ov) | .override_redirect" reading)" = false
check "X: ABOVE, SKIP_TASKBAR, SKIP_PAGER" \
  test "$(q "$(ov) | .net_wm_state | map(select(. == \"_NET_WM_STATE_ABOVE\" or . == \"_NET_WM_STATE_SKIP_TASKBAR\" or . == \"_NET_WM_STATE_SKIP_PAGER\")) | length" reading)" = 3

check "X: UTILITY, WM_HINTS input = False" \
  test "$(q "$(ov) | \"\(.net_wm_window_type[0]) \(.wm_hints_input)\"" reading)" = "_NET_WM_WINDOW_TYPE_UTILITY false"
check "the app's output is the X work area ($WX,$WY ${WW}x$WH)" test "$OX,$OY,$OW,$OH" = "$WX,$WY,$WW,$WH"
check "X: the window covers the work area, where Mutter left it ($OX,$OY ${OW}x$OH)" \
  test "$(q "$(ov) | .geometry | map(tostring) | join(\",\")" reading)" = "$OX,$OY,$OW,$OH"
check "Mutter: the overlay's frame is where it asked to be" \
  jq -e "$(ovw) | .[0].rect == [$OX, $OY, $OW, $OH]" "$out/windows-reading.json" >/dev/null
check "X: Reading input shape is the app's region (1 or 2 rects)" \
  test "$(q "[$(ov) | .input_shape[]] | length" reading)" -le 2 -a "$(q "[$(ov) | .input_shape[]] | length" reading)" -ge 1

pix() { magick "$1" -format "%[fx:int(255*p{$2,$3}.r)],%[fx:int(255*p{$2,$3}.g)],%[fx:int(255*p{$2,$3}.b)]" info:; }
same_px() { test "$(pix "$out/00-game-alone.png" "$1" "$2")" = "$(pix "$out/01-reading.png" "$1" "$2")"; }
check "transparent: the game shows unchanged away from the panel (4 probes)" \
  bash -c "$(declare -f pix same_px); out=$out; same_px 100 100 && same_px $((W - 100)) 100 && same_px $((W / 2)) $((H / 3)) && same_px 100 $((H - 20))"
# The panel as the app placed it (it adjusts the requested rect), in logical
# pixels, which are root pixels at scale 1.
read -r px py pw ph < <(pj "$P" "$work/s0.json")
bx=$((px + 12)); by=$((py + ph - 12))
g=$(pix "$out/00-game-alone.png" $bx $by); o=$(pix "$out/01-reading.png" $bx $by)
echo "panel corner probe ($bx,$by): game $g, overlay $o" | tee -a "$out/pixels.txt"
check "blended: the panel's backplate changes the game pixel without hiding it" test "$g" != "$o"
# Drawn where the app placed it: the panel's top edge is at its logical y
# (Mutter moved a UTILITY window down by its top bar's 32 px).
in_px() { test "$(pix "$out/00-game-alone.png" "$1" "$2")" != "$(pix "$out/01-reading.png" "$1" "$2")"; }
check "the panel's top edge is where the app put it (y $py: changed at y+3, unchanged at y-3)" \
  bash -c "$(declare -f pix same_px in_px); out=$out; in_px $((px + 60)) $((py + 3)) && same_px $((px + 60)) $((py - 3))"

# Reading: a click on the panel body goes to the game, keys too.
cx=$((px + pw / 2)); cy=$((py + ph / 2 + 20))
c0=$(presses); p0=$(jq .pointer_presses "$work/s0.json")
gclick $cx $cy
status >"$work/s1.json"
check "Reading: a click on the panel body reaches the game" test "$(presses)" -gt "$c0"
check "Reading: the overlay did not get that click" test "$(jq .pointer_presses "$work/s1.json")" = "$p0"
k0=$(keys)
gkey a; gkey b
check "Reading: keys typed with the pointer over the panel reach the game" test "$(keys)" -ge $((k0 + 2))
win | jq . >"$out/windows-after-reading-click.json"
check "Reading: focus still on the game after the click" focus_game "$out/windows-after-reading-click.json"

# Arrange, twice: the grown input shape is applied by withdraw + re-map.
remaps0=$(blog | grep -c "x11 input region.*remap=true")
for cycle in 1 2; do
  ctl arrange >/dev/null; sleep 1.2
  status >"$work/a$cycle.json"
  # Click where the panel is now (the drag in cycle 1 moves it).
  read -r cx cy < <(pj "$C" "$work/a$cycle.json")
  probe arrange-$cycle
  win | jq . >"$out/windows-arrange-$cycle.json"
  check "[Arrange $cycle] X: the input shape is the whole window" \
    test "$(q "$(ov) | .input_shape | map(map(tostring) | join(\",\")) | join(\" \")" arrange-$cycle)" = "0,0,$OW,$OH"
  check "[Arrange $cycle] the backend re-mapped the window to grow the shape" \
    test "$(blog | grep -c 'x11 input region.*remap=true')" -ge "$((cycle + remaps0))"
  check "[Arrange $cycle] Mutter: overlay still above the game after the re-map" above_game "$out/windows-arrange-$cycle.json"
  check "[Arrange $cycle] Mutter: focus still on the game" focus_game "$out/windows-arrange-$cycle.json"
  c1=$(presses); p1=$(jq .pointer_presses "$work/a$cycle.json"); k1=$(keys)
  gclick $cx $cy
  status >"$work/a$cycle-click.json"
  check "[Arrange $cycle] the panel takes the click" test "$(jq .pointer_presses "$work/a$cycle-click.json")" -gt "$p1"
  check "[Arrange $cycle] the game did not get it" test "$(presses)" = "$c1"
  gkey c
  check "[Arrange $cycle] a key typed after clicking the overlay reaches the game" test "$(keys)" -gt "$k1"
  win | jq . >"$out/windows-arrange-$cycle-click.json"
  check "[Arrange $cycle] Mutter: focus still on the game after clicking the overlay" focus_game "$out/windows-arrange-$cycle-click.json"
  if [ "$cycle" = 1 ]; then
    park; gshot 02-arrange.png
    "$G/input.sh" "$state" drag $cx $cy $cx $((cy - 400)) 10 >/dev/null; sleep 0.8
    status >"$work/a1-drag.json"
    ny=$(pj '.panel.y | round' "$work/a1-drag.json")
    echo "drag: panel y $py -> $ny" | tee -a "$out/pixels.txt"
    check "[Arrange 1] a drag moves the panel up (y $py -> $ny)" test "$ny" -lt $((py - 250))
    park; gshot 03-arrange-dragged.png
  fi
  ctl read >/dev/null; sleep 1
  probe read-$cycle
  check "[Reading after $cycle] the input shape shrinks back" test "$(q "[$(ov) | .input_shape[]] | length" read-$cycle)" -le 2
  status >"$work/r$cycle.json"
  r=$(pj "$C" "$work/r$cycle.json")
  c2=$(presses); p2=$(jq .pointer_presses "$work/r$cycle.json")
  echo "[Reading after $cycle] Mutter picks at ${r% *},${r#* }: $(picked ${r% *} ${r#* })" | tee -a "$out/pixels.txt"
  gclick ${r% *} ${r#* }
  status >"$work/r$cycle-click.json"
  check "[Reading after $cycle] a click on the panel reaches the game again" test "$(presses)" -gt "$c2"
  check "[Reading after $cycle] the overlay did not get it" test "$(jq .pointer_presses "$work/r$cycle-click.json")" = "$p2"
done
park; gshot 04-back-to-reading.png

# Over every step from the overlay's start to here.
check "the game never lost focus while the overlay ran (focus-out events: before $fl0, now $(focus_lost))" \
  test "$(focus_lost)" = "$fl0"
check "the overlay never had Mutter's focus (has_focus false in every snapshot)" \
  bash -c "! cat '$out'/windows-*.json | jq -e 'select(.stack_bottom_to_top) | .stack_bottom_to_top[] | select(.title == \"iwannaread-overlay\") | select(.has_focus)' >/dev/null"

# A second fullscreen window, mapped and activated after the overlay (as a
# launcher or another game would be): Mutter's ABOVE layer keeps the overlay
# over it. Mutter maps it below the focused game (focus-stealing
# prevention), so activate it as the user would.
case "$game_kind" in
foot) foot --fullscreen --app-id=iwr-game2 --title=iwr-game2 sh -c 'printf "\033[44m\033[2J SECOND GAME"; sleep 600' \
        >"$work/foot2.log" 2>&1 & ;;
stimulus) env -u WAYLAND_DISPLAY "$bin/iwr-stimulus" --fullscreen --title iwr-game2 \
            --log "$work/game2.jsonl" >"$work/stimulus2.log" 2>&1 & ;;
esac
g2=$!; pids+=($g2)
for _ in $(seq 50); do win | jq -e '.stack_bottom_to_top | map(.title) | index("iwr-game2") != null' >/dev/null && break; sleep 0.2; done
sleep 1
"$G/eval.sh" "$state" 'global.get_window_actors().map(a => a.meta_window).find(w => w.title === "iwr-game2").activate(global.get_current_time())' >/dev/null
sleep 1
win | jq . >"$out/windows-second-game.json"
park; gshot 05-second-game-activated.png
check "control: the second fullscreen window has the focus and is above the first game" \
  jq -e '.focus_window.title == "iwr-game2" and .focus_window.fullscreen
    and ((.stack_bottom_to_top | map(.title)) as $t | ($t | index("iwr-game2")) > ($t | index("iwr-game")))' \
  "$out/windows-second-game.json" >/dev/null
check "Mutter: the overlay stays above the second fullscreen window" above_game "$out/windows-second-game.json"
read -r px py pw ph < <(pj "$P" "$work/r2.json")
g=$(pix "$out/04-back-to-reading.png" $((px + pw / 2)) $((py + 4))); o=$(pix "$out/05-second-game-activated.png" $((px + pw / 2)) $((py + 4)))
echo "panel probe over the second game ($((px + pw / 2)),$((py + 4))): over the first game $g, over the second $o" | tee -a "$out/pixels.txt"
check "the panel is drawn over the second game (its pixel differs from the second game's flat blue)" \
  test "$o" != "0,0,0" -a "$(pix "$out/05-second-game-activated.png" 100 $((py + 4)))" != "$o"
kill "$g2" 2>/dev/null; sleep 1

if [ "$game_kind" = foot ]; then "$SPIKE/scripts/decode-game-log.sh" "$game_log" >"$out/game-events.txt"; else cp "$game_log" "$out/game.jsonl"; fi
cp "$work/overlay.jsonl" "$out/overlay.jsonl" 2>/dev/null
blog | grep -E 'x11 (backend|window|input region|re-raised|withdrawn)|alpha mode|Selected format' >"$out/backend.log" || true
e2e_finish "\"display\":$disp,\"game\":\"$game_kind\",\"gnome\":\"$("${IWR_GNOME_SHELL:-gnome-shell}" --version | grep -oE '[0-9.]+$')\""
