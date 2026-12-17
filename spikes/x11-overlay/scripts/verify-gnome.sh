#!/usr/bin/env bash
# Spike S1, end to end, on an isolated headless GNOME Shell (scripts/gnome/).
# Run inside `nix develop .#gnome` from anywhere, after building the spike:
#
#   (cd spikes/x11-overlay && cargo build)
#   spikes/x11-overlay/scripts/verify-gnome.sh <display> <out-dir> [scale...]
#
# Default scales for the sharpness section: 1 1.25 1.5. Session knobs
# (IWR_GNOME_SHELL, IWR_GNOME_FEATURES, IWR_GNOME_XSETTINGS) pass through to
# scripts/gnome/session.sh, so the same run works for other GNOME releases.
#
# What it does, at 100% scale:
#   1. fullscreen Wayland "game" (foot running fake-game.sh, which logs clicks,
#      keys and focus changes);
#   2. maps the overlay (click-through) on top; checks stacking, pixels, focus;
#   3. clicks on the overlay through Mutter's virtual pointer: the game must get
#      the click and the overlay must not; types a key: the game must get it;
#   4. switches the overlay to interactive: the overlay must get the click, the
#      game must not, and the game must keep keyboard focus;
#   5. negative controls: no _NET_WM_STATE_ABOVE, and WM_HINTS input=True;
# then, for each scale: re-maps the overlay (scale from Xft.dpi), re-checks
# focus and click-through, and measures sharpness against an ideal render.
# Every check is a line in <out-dir>/results.txt; the exit code is 1 if any failed.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
disp=${1:?display number}; out=${2:?out dir}; shift 2
scales=("$@")
[ ${#scales[@]} -gt 0 ] || scales=(1 1.25 1.5)
G=$repo/scripts/gnome
SPIKE=$repo/spikes/x11-overlay
OV=$repo/.cache/target/x11-overlay/debug/x11-overlay
FONT=$repo/.cache/fonts/nix-noto-cjk-sans/share/fonts/opentype/noto-cjk/NotoSansCJK-VF.otf.ttc
state=$repo/.cache/sessions/s1-$disp
work=$state/work
mkdir -p "$out"
out=$(cd "$out" && pwd)
results=$out/results.txt
: >"$results"
FAILED=0
pass() { echo "PASS $*" | tee -a "$results"; }
fail() { echo "FAIL $*" | tee -a "$results"; FAILED=1; }
note() { echo "INFO $*" | tee -a "$results"; }
check() { local name=$1; shift; if "$@"; then pass "$name"; else fail "$name"; fi; }
wait_for() { local deadline=$((SECONDS + $1)); shift; until "$@" >/dev/null 2>&1; do
  ((SECONDS >= deadline)) && return 1; sleep 0.2; done; }
calc() { awk "BEGIN { print $* }"; }
int() { awk "BEGIN { printf \"%d\", ($*) + 0.5 * (($*) >= 0 ? 1 : -1) }"; }

[ -x "$OV" ] || { echo "build the spike first: (cd spikes/x11-overlay && cargo build)" >&2; exit 2; }

"$G/session.sh" start "$disp" "$state"
overlay_pid=""; game_pid=""
cleanup() {
  [ -n "$overlay_pid" ] && kill "$overlay_pid" 2>/dev/null || true
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null || true
  "$G/session.sh" stop "$state"
}
trap cleanup EXIT
# shellcheck disable=SC1091
source "$state/env"
rm -rf "$work"; mkdir -p "$work"
cp "$state/log/audit.txt" "$out/00-isolation-audit.txt"
check "isolation audit (no real-bus connections, no login session)" grep -q "audit: PASS" "$out/00-isolation-audit.txt"

# Versions.
xw_pid=""
for e in /proc/[0-9]*/environ; do
  p=${e#/proc/}; p=${p%/environ}
  [ "$(cat "/proc/$p/comm" 2>/dev/null)" = Xwayland ] || continue
  env_of=$(tr "\0" "\n" 2>/dev/null <"$e") || continue # not `tr | grep -q` (pipefail + SIGPIPE)
  grep -qx "IWR_GNOME_SESSION=$XDG_RUNTIME_DIR" <<<"$env_of" && xw_pid=$p
done
{
  echo "gnome-shell: $("${IWR_GNOME_SHELL:-gnome-shell}" --version)"
  echo "mutter: $(grep -oE 'using mutter [0-9.]+' "$state/log/gnome-shell.log" | head -n1 | cut -d' ' -f3)"
  if [ -n "$xw_pid" ]; then
    echo "xwayland: $(readlink "/proc/$xw_pid/exe" | grep -oE "xwayland-[0-9.]+" || echo unknown)"
    echo "xwayland cmdline: $(tr "\0" " " <"/proc/$xw_pid/cmdline")"
  else
    echo "xwayland: not found"
  fi
  echo "experimental-features: [${IWR_GNOME_FEATURES:-}]"
  echo "gsd-xsettings: ${IWR_GNOME_XSETTINGS:-flake nixpkgs}"
  echo "mesa for the compositor: ${IWR_GNOME_MESA:-host /run/opengl-driver}"
  echo "foot: $(foot --version)"
  echo "overlay: $OV"
  echo "date: $(date -Iseconds)"
} >"$out/00-versions.txt"
cat "$out/00-versions.txt"

# ---------------------------------------------------------------- the game ---
# IWR_S1_GAME=foot (default): foot --fullscreen running fake-game.sh, a Wayland client.
# IWR_S1_GAME=x11: the x11-game binary, a fullscreen X11 client (as Wine/Proton games are).
GAME=${IWR_S1_GAME:-foot}
game_log=$work/game.log
case "$GAME" in
foot)
  foot --fullscreen --app-id=iwr-game --title=iwr-game "$SPIKE/scripts/fake-game.sh" "$game_log" \
    >"$work/foot.log" 2>&1 &
  game_pid=$!
  wait_for 20 test -s "$game_log.size"
  ;;
x11)
  "$(dirname "$OV")/x11-game" >"$game_log" 2>&1 &
  game_pid=$!
  wait_for 20 grep -q '"event":"ready"' "$game_log"
  ;;
*) echo "IWR_S1_GAME must be foot or x11" >&2; exit 2 ;;
esac
echo "game: $GAME" >>"$out/00-versions.txt"
game_ok() { "$G/windows.sh" "$state" | jq -e '.focus_window.title == "iwr-game" and .focus_window.fullscreen' ; }
wait_for 20 game_ok || true
sleep 1
if [ "$GAME" = foot ]; then
  read -r grows gcols _ <"$game_log.size"
  presses() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | grep -c '^button-press' || true; }
  last_press() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | grep '^button-press' | tail -n1; }
  key_state() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | sed -n 's/^keys: //p' | tr -d '\n'; }
  focus_outs() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | grep -c '^focus-out' || true; }
else
  presses() { grep -c '"event":"button-press"' "$game_log" || true; }
  last_press() { grep '"event":"button-press"' "$game_log" | tail -n1; }
  key_state() { grep -c '"event":"key-press"' "$game_log" || true; }
  focus_outs() { grep -c '"event":"focus-out"' "$game_log" || true; }
fi
key_arrived() { # key_arrived <key_state before> <char>: the game got the key typed since
  local now; now=$(key_state)
  if [ "$GAME" = foot ]; then [[ "${now:${#1}}" == *"$2"* ]]; else [ "$now" -gt "$1" ]; fi
}

# ------------------------------------------------------------- geometry ------
# Sets S (monitor scale), WL HL (logical size), XS (X pixels per logical px),
# OVS (overlay render scale = Xft.dpi/96), panel position/size in X and logical px.
geometry() {
  local j=$1
  S=$(jq -r .scale <<<"$j")
  WL=$(jq -r .logical_monitor <<<"$j" | cut -dx -f1); HL=$(jq -r .logical_monitor <<<"$j" | cut -dx -f2)
  RW=$(jq -r .x_root <<<"$j" | cut -dx -f1)
  XS=$(calc "$RW / $WL")
  local dpi; dpi=$(jq -r '.xft_dpi // 96' <<<"$j")
  OVS=$(calc "$dpi / 96")
  PW=$(int "760 * $OVS"); PH=$(int "196 * $OVS")              # panel, X px
  PWL=$(calc "$PW / $XS"); PHL=$(calc "$PH / $XS")            # panel, logical px
  XL=$(( ($(int "($WL - $PWL) / 2") / 4) * 4 ))                # logical, multiple of 4
  YL=$(( ($(int "$HL - $PHL - 60") / 4) * 4 ))
  XX=$(int "$XL * $XS"); XY=$(int "$YL * $XS")                # X root coords
  CX=$(int "$XL + $PWL / 2"); CY=$(int "$YL + $PHL / 2")      # click target, logical
  note "geometry scale=$S logical=${WL}x$HL x_root_scale=$XS overlay_scale=$OVS panel_x=${PW}x$PH@$XX,$XY panel_logical=${PWL}x$PHL@$XL,$YL"
}
# Region of the panel in screenshot (physical) pixels: design-px rect -> "WxH+X+Y".
phys() { # phys dx dy dw dh (design px, i.e. logical px inside a 760x196 panel)
  local k; k=$(calc "$PWL / 760")
  printf '%dx%d+%d+%d' "$(int "$3 * $k * $S")" "$(int "$4 * $k * $S")" \
    "$(int "($XL + $1 * $k) * $S")" "$(int "($YL + $2 * $k) * $S")"
}
mean_rgb() { magick "$1" -crop "$2" +repage -format '%[fx:round(255*mean.r)] %[fx:round(255*mean.g)] %[fx:round(255*mean.b)]' info:; }

start_overlay() { # start_overlay <log> [extra args...]
  local log=$1; shift
  "$OV" run --x "$XX" --y "$XY" --scale auto --font "$FONT" "$@" >"$log" 2>&1 &
  overlay_pid=$!
  wait_for 15 grep -q '"event":"expose"' "$log" || { fail "overlay did not draw ($log)"; return 1; }
  sleep 0.7
}
stop_overlay() { [ -n "$overlay_pid" ] && kill "$overlay_pid" 2>/dev/null; wait "$overlay_pid" 2>/dev/null || true; overlay_pid=""; sleep 0.5; }
stack_ok() { # overlay actor is above the game actor in Mutter's stacking order
  jq -e '(.stack_bottom_to_top | map(.title)) as $t
         | ($t | index("iwr-x11-overlay")) != null and ($t | index("iwr-x11-overlay")) > ($t | index("iwr-game"))' "$1" >/dev/null
}
focus_on_game() { jq -e '.focus_window.title == "iwr-game" and ([.stack_bottom_to_top[] | select(.title == "iwr-x11-overlay") | .has_focus] | all(. == false))' "$1" >/dev/null; }
press_near() { # press_near <x> <y>: the game's last press is where we clicked (logical x, y)
  local l; l=$(last_press)
  if [ "$GAME" = foot ]; then # within one terminal cell
    local c r ec er; c=$(sed -E 's/.*col=([0-9]+).*/\1/' <<<"$l"); r=$(sed -E 's/.*row=([0-9]+).*/\1/' <<<"$l")
    ec=$(int "$1 * $gcols / $WL + 0.5"); er=$(int "$2 * $grows / $HL + 0.5")
    note "game press: $l (expected col~$ec row~$er)"
    (( c - ec <= 1 && ec - c <= 1 && r - er <= 1 && er - r <= 1 ))
  else # within 2 X pixels
    local x y ex ey; x=$(jq -r .x <<<"$l"); y=$(jq -r .y <<<"$l"); ex=$(int "$1 * $XS"); ey=$(int "$2 * $XS")
    note "game press: $l (expected x~$ex y~$ey)"
    (( x - ex <= 2 && ex - x <= 2 && y - ey <= 2 && ey - y <= 2 ))
  fi
}

# ======================================================= 100 %: behaviour ===
j=$("$G/scale.sh" "$state" 1); echo "$j" >"$out/scale-1.00.json"; geometry "$j"
"$G/windows.sh" "$state" | jq . >"$out/10-windows-before-overlay.json"
check "game is fullscreen and focused before the overlay" game_ok
"$G/shot.sh" "$state" "$out/01-game-only.png"
sources() { "$G/eval.sh" "$state" "JSON.stringify(Main.messageTray.getSources().map(s => s.title))"; }
src0=$(sources)

start_overlay "$work/overlay-main.log" --mode click-through
"$G/windows.sh" "$state" | jq . >"$out/11-windows-after-overlay-map.json"
"$OV" query >"$out/12-overlay-query-click-through.json"
"$G/shot.sh" "$state" "$out/02-overlay-above-fullscreen-game.png"
check "overlay stacks above the fullscreen game (Mutter actor order)" stack_ok "$out/11-windows-after-overlay-map.json"
check "focus stays on the game after the overlay maps" focus_on_game "$out/11-windows-after-overlay-map.json"
check "game still fullscreen after the overlay maps" jq -e '[.stack_bottom_to_top[] | select(.title == "iwr-game") | .fullscreen] == [true]' "$out/11-windows-after-overlay-map.json"
src1=$(sources); note "message tray sources before=$src0 after=$src1"
check "no GNOME notification for the overlay (it is SKIP_TASKBAR; Mutter marks it DEMANDS_ATTENTION)" test "$src1" = "$src0"
q=$out/12-overlay-query-click-through.json
check "X: 32-bit visual" jq -e '.overlays[0].depth == 32' "$q"
check "X: _NET_WM_STATE has ABOVE" jq -e '.overlays[0].net_wm_state | index("_NET_WM_STATE_ABOVE") != null' "$q"
check "X: WM_HINTS input = false" jq -e '.overlays[0].wm_hints.input == false' "$q"
check "X: no WM_TAKE_FOCUS" jq -e '.overlays[0].wm_protocols | index("WM_TAKE_FOCUS") == null' "$q"
check "X: not reparented into a frame (no decorations)" jq -e '.overlays[0].parent_is_root' "$q"
check "X: empty XShape input region" jq -e '.overlays[0].shape_input_rectangles == []' "$q"
check "X: overlay is not the active window and has no X input focus" jq -e '.overlays[0].is_active_window == false and .overlays[0].has_input_focus == false' "$q"
check "X: overlay at the requested position" jq -e ".overlays[0].geometry.x == $XX and .overlays[0].geometry.y == $XY" "$q"

# Pixel probe: a text-free patch of the panel must be the panel colour (14,16,24
# at alpha 204) composited over whatever the game shows there.
box=$(phys 304 129 38 16)
read -r gr gg gb <<<"$(mean_rgb "$out/01-game-only.png" "$box")"
read -r ar ag ab <<<"$(mean_rgb "$out/02-overlay-above-fullscreen-game.png" "$box")"
er=$(int "0.8 * 14 + 0.2 * $gr"); eg=$(int "0.8 * 16 + 0.2 * $gg"); eb=$(int "0.8 * 24 + 0.2 * $gb")
note "pixel probe $box: game-only=($gr,$gg,$gb) with-overlay=($ar,$ag,$ab) expected~($er,$eg,$eb)"
close() { local d=$(( $1 - $2 )); (( d <= $3 && -d <= $3 )); }
check "screenshot: panel pixels are the translucent panel over the game (per-pixel alpha)" \
  bash -c "$(declare -f close); close $ar $er 12 && close $ag $eg 12 && close $ab $eb 12"

# Click-through.
k0=$(key_state); p0=$(presses); o0=$(grep -c '"button-press"' "$work/overlay-main.log" || true)
"$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
"$G/input.sh" "$state" key x >/dev/null; sleep 0.4
p1=$(presses); o1=$(grep -c '"button-press"' "$work/overlay-main.log" || true)
"$G/windows.sh" "$state" | jq . >"$out/13-windows-after-click-through-click.json"
check "click-through: the click on the overlay reached the game" test "$p1" -eq $((p0 + 1))
check "click-through: the game saw it at the overlay's position" press_near "$CX" "$CY"
check "click-through: the overlay got no button event" test "$o1" -eq "$o0"
check "click-through: focus still on the game after the click" focus_on_game "$out/13-windows-after-click-through-click.json"
check "click-through: a key typed after the click reached the game" key_arrived "$k0" x
# Control: a click away from the overlay also reaches the game.
"$G/input.sh" "$state" click 200 200 >/dev/null; sleep 0.5
check "control: a click elsewhere reached the game" test "$(presses)" -eq $((p1 + 1))

# Interactive mode (input region = panel rect), toggled at run time twice. The
# overlay switches by withdrawing and re-mapping itself (the default "remap"
# strategy); see the "shape" control below for why.
for cycle in 1 2; do
  "$OV" set-mode interactive >/dev/null; sleep 0.6
  "$OV" query >"$out/14-overlay-query-interactive-$cycle.json"
  check "[cycle $cycle] X: interactive input region is the panel rect" jq -e ".overlays[0].shape_input_rectangles == [[0,0,$PW,$PH]]" "$out/14-overlay-query-interactive-$cycle.json"
  check "[cycle $cycle] X: still ABOVE after the switch" jq -e '.overlays[0].net_wm_state | index("_NET_WM_STATE_ABOVE") != null' "$out/14-overlay-query-interactive-$cycle.json"
  k2=$(key_state); p2=$(presses); o2=$(grep -c '"button-press"' "$work/overlay-main.log" || true); fo2=$(focus_outs)
  "$G/input.sh" "$state" move 200 300 >/dev/null
  "$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
  "$G/input.sh" "$state" key y >/dev/null; sleep 0.4
  p3=$(presses); o3=$(grep -c '"button-press"' "$work/overlay-main.log" || true)
  "$G/windows.sh" "$state" | jq . >"$out/15-windows-after-interactive-click-$cycle.json"
  "$OV" query >"$out/16-overlay-query-after-interactive-click-$cycle.json"
  check "[cycle $cycle] interactive: overlay above the game after the switch" stack_ok "$out/15-windows-after-interactive-click-$cycle.json"
  check "[cycle $cycle] interactive: the overlay got the click" test "$o3" -eq $((o2 + 1))
  check "[cycle $cycle] interactive: the game did not get the click" test "$p3" -eq "$p2"
  check "[cycle $cycle] interactive: Mutter focus still on the game after clicking the overlay" focus_on_game "$out/15-windows-after-interactive-click-$cycle.json"
  check "[cycle $cycle] interactive: the game saw no focus-out" test "$(focus_outs)" -eq "$fo2"
  check "[cycle $cycle] interactive: a key typed after the click reached the game" key_arrived "$k2" y
  check "[cycle $cycle] interactive: overlay has no X input focus" jq -e '.overlays[0].has_input_focus == false and .overlays[0].is_active_window == false' "$out/16-overlay-query-after-interactive-click-$cycle.json"
  check "[cycle $cycle] interactive: overlay never received FocusIn" bash -c "! grep -q '\"focus-in\"' '$work/overlay-main.log'"
  [ "$cycle" = 1 ] && "$G/shot.sh" "$state" "$out/03-interactive-after-click.png"
  "$OV" set-mode click-through >/dev/null; sleep 0.6
  "$OV" query >"$out/17-overlay-query-back-to-click-through-$cycle.json"
  check "[cycle $cycle] X: back to an empty input region" jq -e '.overlays[0].shape_input_rectangles == []' "$out/17-overlay-query-back-to-click-through-$cycle.json"
  p4=$(presses); o4=$(grep -c '"button-press"' "$work/overlay-main.log" || true)
  "$G/input.sh" "$state" move 200 300 >/dev/null
  "$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
  check "[cycle $cycle] back to click-through: the click reached the game" test "$(presses)" -eq $((p4 + 1))
  check "[cycle $cycle] back to click-through: the overlay got no click" test "$(grep -c '"button-press"' "$work/overlay-main.log" || true)" -eq "$o4"
done
cp "$work/overlay-main.log" "$out/18-overlay-events-100.jsonl"
stop_overlay

# Negative controls (informative: they show which part of the recipe matters).
start_overlay "$work/overlay-no-above.log" --mode click-through --no-above
"$G/windows.sh" "$state" | jq . >"$out/20-control-no-above-windows.json"
"$G/shot.sh" "$state" "$work/control-no-above.png"
magick "$work/control-no-above.png" -crop "$(phys -40 -40 840 276)" +repage "$out/04-control-no-above-crop.png"
if stack_ok "$out/20-control-no-above-windows.json"; then note "control without ABOVE: overlay still stacked above the game"
else note "control without ABOVE: overlay stacked BELOW the fullscreen game (ABOVE is required)"; fi
stop_overlay
fo4=$(focus_outs)
start_overlay "$work/overlay-input-true.log" --mode interactive --input-hint --type normal
"$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
"$G/windows.sh" "$state" | jq . >"$out/21-control-input-hint-true-windows.json"
if focus_on_game "$out/21-control-input-hint-true-windows.json" && [ "$(focus_outs)" -eq "$fo4" ]; then
  note "control WM_HINTS input=True + NORMAL type: clicking it did NOT move focus"
else
  note "control WM_HINTS input=True + NORMAL type: clicking it MOVED focus away from the game (input=False is required)"
fi
cp "$work/overlay-input-true.log" "$out/22-control-input-hint-true-events.jsonl"
stop_overlay
# Control: toggle by changing the input shape of the mapped window only.
IWR_TOGGLE_STRATEGY=shape start_overlay "$work/overlay-shape.log" --mode click-through
shape_cycle() {
  local o0; o0=$(grep -c '"button-press"' "$work/overlay-shape.log" || true)
  "$OV" set-mode interactive >/dev/null; sleep 0.6
  "$G/input.sh" "$state" move 200 300 >/dev/null
  "$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
  local o1; o1=$(grep -c '"button-press"' "$work/overlay-shape.log" || true)
  "$OV" set-mode click-through >/dev/null; sleep 0.6
  [ "$o1" -eq $((o0 + 1)) ] && echo honoured || echo ignored
}
r1=$(shape_cycle); r2=$(shape_cycle); r3=$(shape_cycle)
note "control IWR_TOGGLE_STRATEGY=shape (XShape change on the mapped window): interactive switch 1=$r1 2=$r2 3=$r3"
cp "$work/overlay-shape.log" "$out/23-control-shape-toggle-events.jsonl"
stop_overlay
"$G/input.sh" "$state" click 200 300 >/dev/null; sleep 0.5 # give focus back to the game
"$G/windows.sh" "$state" | jq -e '.focus_window.title == "iwr-game"' >/dev/null || note "game did not regain focus"

# ================================================= scales: sharpness ========
n=30
for sc in "${scales[@]}"; do
  tag=$(printf '%.2f' "$sc")
  [ "$GAME" = foot ] && read -r _ _ d0 <"$game_log.size"
  j=$("$G/scale.sh" "$state" "$sc"); echo "$j" >"$out/scale-$tag.json"; geometry "$j"
  # Let the game repaint at the new size (it redraws on SIGWINCH).
  [ "$sc" = 1 ] || [ "$GAME" != foot ] || wait_for 10 sh -c "read -r _ _ d <\"$game_log.size\"; [ \"\$d\" -gt \"$d0\" ]" || note "game did not repaint after the scale change"
  sleep 1
  [ "$GAME" = foot ] && read -r grows gcols _ <"$game_log.size"
  check "[$tag] game still fullscreen and focused" game_ok
  "$G/shot.sh" "$state" "$work/game-$tag.png"
  start_overlay "$work/overlay-$tag.log" --mode click-through
  "$G/windows.sh" "$state" | jq . >"$out/$n-windows-scale-$tag.json"
  "$OV" query >"$out/$((n + 1))-overlay-query-scale-$tag.json"
  "$G/shot.sh" "$state" "$out/$((n + 2))-overlay-scale-$tag.png"
  check "[$tag] overlay above the fullscreen game" stack_ok "$out/$n-windows-scale-$tag.json"
  check "[$tag] focus on the game" focus_on_game "$out/$n-windows-scale-$tag.json"
  pp=$(presses)
  "$G/input.sh" "$state" click "$CX" "$CY" >/dev/null; sleep 0.6
  check "[$tag] click-through: click on the overlay reached the game" test "$(presses)" -eq $((pp + 1))
  check "[$tag] click-through: overlay got no button event" bash -c "! grep -q '\"button-press\"' '$work/overlay-$tag.log'"

  # Sharpness. The ideal is the same panel rendered directly at the monitor
  # scale (what a fractional-scale-aware Wayland client would show), composited
  # over the same game pixels.
  panel=$(phys 0 0 760 196)
  magick "$out/$((n + 2))-overlay-scale-$tag.png" -alpha off -crop "$panel" +repage "$work/actual-$tag.png"
  magick "$work/game-$tag.png" -alpha off -crop "$panel" +repage "$work/bg-$tag.png"
  "$OV" render --scale "$sc" --font "$FONT" --out "$work/ideal-raw-$tag.png" >/dev/null
  magick "$work/bg-$tag.png" "$work/ideal-raw-$tag.png" -compose over -composite -alpha off "$work/ideal-$tag.png"
  pw=$(magick identify -format '%w' "$work/actual-$tag.png"); ph=$(magick identify -format '%h' "$work/actual-$tag.png")
  text="${pw}x$(int "128 * $S")+0+0"
  magick "$work/actual-$tag.png" -crop "$text" +repage "$work/actual-text-$tag.png"
  magick "$work/ideal-$tag.png" -resize "${pw}x${ph}!" -crop "$text" +repage "$work/ideal-text-$tag.png"
  psnr=$(magick compare -metric PSNR "$work/ideal-text-$tag.png" "$work/actual-text-$tag.png" null: 2>&1 | awk '{print $1}' || true)
  lap() { magick "$1" -colorspace gray -morphology Convolve Laplacian:0 -evaluate abs 0 -format '%[fx:mean*1000]' info:; }
  la=$(lap "$work/actual-text-$tag.png"); li=$(lap "$work/ideal-text-$tag.png")
  ratio=$(calc "$la / $li")
  # Zoomed crops, 4x nearest neighbour, stacked top to bottom:
  # ideal JA, actual JA, ideal EN, actual EN (design-px regions 24,22 160x46 and 24,84 160x40).
  zja="$(int "160 * $S")x$(int "46 * $S")+$(int "24 * $S")+$(int "22 * $S")"
  zen="$(int "160 * $S")x$(int "40 * $S")+$(int "24 * $S")+$(int "84 * $S")"
  for which in ideal actual; do
    magick "$work/$which-$tag.png" -crop "$zja" +repage -filter point -resize 400% "$work/z-$which-ja-$tag.png"
    magick "$work/$which-$tag.png" -crop "$zen" +repage -filter point -resize 400% "$work/z-$which-en-$tag.png"
  done
  magick "$work/z-ideal-ja-$tag.png" "$work/z-actual-ja-$tag.png" "$work/z-ideal-en-$tag.png" "$work/z-actual-en-$tag.png" \
    -bordercolor '#ff00ff' -border 2 -append \
    "$out/$((n + 3))-zoom4x-rows-idealJA-actualJA-idealEN-actualEN-scale-$tag.png"
  cp "$work/actual-$tag.png" "$out/$((n + 4))-panel-crop-actual-scale-$tag.png"
  cp "$work/ideal-$tag.png" "$out/$((n + 5))-panel-crop-ideal-scale-$tag.png"
  echo "$tag,$S,$XS,$OVS,$psnr,$la,$li,$ratio" >>"$work/sharpness.csv"
  note "[$tag] sharpness: PSNR(actual vs ideal)=$psnr dB, edge energy actual=$la ideal=$li ratio=$ratio"
  cp "$work/overlay-$tag.log" "$out/$((n + 6))-overlay-events-scale-$tag.jsonl"
  stop_overlay
  n=$((n + 10))
done
{ echo "scale_tag,monitor_scale,x_px_per_logical_px,overlay_render_scale,psnr_db_vs_ideal,edge_energy_actual,edge_energy_ideal,edge_ratio"; cat "$work/sharpness.csv"; } >"$out/40-sharpness.csv"

if [ "$GAME" = foot ]; then "$SPIKE/scripts/decode-game-log.sh" "$game_log" >"$out/19-game-events.txt"; else cp "$game_log" "$out/19-game-events.jsonl"; fi
cp "$state/log/gnome-shell.log" "$out/99-gnome-shell.log"
echo "results: $results"
grep -c '^PASS' "$results" | sed 's/^/passed: /'
grep -c '^FAIL' "$results" | sed 's/^/failed: /' || true
exit "$FAILED"
