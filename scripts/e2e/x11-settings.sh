#!/usr/bin/env bash
# Settings take the keyboard on X11, and the game gets it back: Xvfb,
# openbox and picom, iwr-stimulus fullscreen as the game, `iwannaread
# overlay` with its settings sheet.
#
#   nix develop -c scripts/e2e/x11-settings.sh <display> <out-dir>
#
# Knobs: IWR_X11_E2E_DPI=N (Xft.dpi; default 96).
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - opening Settings (`ctl settings`) shows the sheet above the focused
#     fullscreen game without moving the focus;
#   - a click in the API-key field gives the sheet the X focus; typed keys
#     reach the field and not the game; Ctrl+V pastes the CLIPBOARD (an
#     xclip owner) into it; the same in the model field, whose text `ctl
#     status` reports; Ctrl+A Ctrl+C copies the model field to CLIPBOARD;
#   - Escape (typed into the sheet) closes it, and the focus goes back to the
#     game, which gets the next keys;
#   - the pointer shape (XFixes) changes over the text field, the grip and an
#     Arrange handle.
set -uo pipefail
comp=openbox
disp=${1:?display}; out=${2:?out dir}
source "$(dirname "$0")/lib.sh"
mkdir -p "$state/work" "$state/config" "$state/data"
rt=$(iwr_rt_dir "$disp") || exit 1
xwininfo -display ":$disp" -root >/dev/null 2>&1 && { echo "display :$disp is in use" >&2; exit 2; }
rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
for b in iwannaread iwr-stimulus iwr-x11-probe; do
  [ -x "$bin/$b" ] || { echo "build $b first" >&2; exit 2; }
done
[ -x "${IWR_XCLIP:-}" ] || { echo "needs \$IWR_XCLIP (nix develop)" >&2; exit 2; }

unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
export RUST_LOG=${RUST_LOG:-info,iced_layershell=debug}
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

dpi=${IWR_X11_E2E_DPI:-96}
"$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 "$dpi" || exit 2
# shellcheck disable=SC1091
source "$state/env"
export IWR_XVFB_DISPLAY=$DISPLAY IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
  3>"$state/bus" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
export DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus")
"${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
pids+=($!)
sleep 2

work=$state/work
scale=$(awk -v d="$dpi" 'BEGIN { print d / 96 }')
probe() { "$bin/iwr-x11-probe" iwannaread iwr-stimulus >"$out/probe-$1.json"; }
q() { jq -r "$1" "$out/probe-$2.json"; }
sheet() { echo ".windows[] | select(.class | test(\"iwannaread-settings\"))"; }
shot() { import -window root "$out/$1"; }
keys() { grep -c '"key_press"' "$work/game.jsonl" 2>/dev/null; true; }
# A field's centre in root pixels, from `ctl status` (logical pixels).
centre() { jq -r --arg f "$1" --argjson s "$scale" '.settings_fields[$f] | [(.x + .width / 2) * $s, (.y + .height / 2) * $s] | map(round) | "\(.[0]) \(.[1])"'; }
# Wait until a jq condition on `ctl status` holds (20 s).
wait_status() {
  local i
  for i in $(seq 100); do
    ctl status 2>/dev/null >"$work/w.json" && jq -e "$1" "$work/w.json" >/dev/null 2>&1 && return 0
    sleep 0.2
  done
  return 1
}
cursor_shot() { # cursor_shot <name>: the cursor now, its JSON and a PNG
  IWR_X11_PROBE_CURSOR=$work/$1.pam "$bin/iwr-x11-probe" none >"$out/cursor-$1.json"
  magick "$work/$1.pam" -scale 400% "$out/cursor-$1.png" 2>/dev/null
  jq -r '.cursor.sum' "$out/cursor-$1.json"
}

# The game, ready when fullscreen, focused and drawn (x11-overlay.sh).
"$bin/iwr-stimulus" --fullscreen --cjk-font --title iwr-game --log "$work/game.jsonl" >"$state/game.log" 2>&1 &
pids+=($!)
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

"$bin/iwannaread" overlay --log "$work/overlay.jsonl" --text "Settings over a fullscreen game" \
  --panel 240,560,800,150 >"$out/overlay.log" 2>&1 &
pids+=($!)
for _ in $(seq 150); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
wait_status '.backend == "x11"'
check "the overlay runs on the X11 backend" test "$(jq -r .backend "$work/w.json")" = x11
ctl setting engine claude >/dev/null
status >"$work/s0.json"

# ---------------------------------------------------------- open settings ---
g_open=$(wc -l <"$work/game.jsonl")
ctl settings >/dev/null
wait_status '.settings_open and .settings_rect != null'
sleep 1
probe open
sx=$(q "$(sheet) | .window" open)
echo "settings window: $sx" >>"$out/game-window.txt"
check "the sheet is a mapped X window (WM_HINTS input = True)" \
  test "$(q "$(sheet) | \"\(.map_state) \(.wm_hints_input)\"" open)" = "VIEWABLE true"
check "the sheet is override-redirect, as the overlay on Openbox" test "$(q "$(sheet) | .override_redirect" open)" = true
check "the sheet is the top window" \
  test "$(q '.root.stacking_bottom_to_top[-1].class' open)" = "$(q "$(sheet) | .class" open)"
check "opening it left the focus on the game" test "$(q .root.focus open)" = "$game"
check "opening it left the game the active window" test "$(q .root.active open)" = "$game"
check "the game logged no focus loss since" bash -c "! tail -n +$((g_open + 1)) '$work/game.jsonl' | grep -q '\"focused\":false'"
xdotool mousemove 5 5; sleep 0.3
shot 01-settings-open.png
# The text fields are below the sheet's fold: scroll it (the wheel moves no
# focus) until `ctl status` reports both on screen.
read -r wx wy < <(jq -r --argjson s "$scale" '.settings_rect | [(.x + .width / 2) * $s, (.y + .height / 2) * $s] | map(round) | "\(.[0]) \(.[1])"' "$work/w.json")
nudge "$wx" "$wy"
for _ in $(seq 30); do
  ctl status >/dev/null; sleep 0.2
  ctl status >"$work/w.json"
  jq -e '.settings_fields.api_key and .settings_fields.model' "$work/w.json" >/dev/null && break
  xdotool click 5; sleep 0.2
done
status >"$work/s1.json"
check "scrolled, ctl status reports both text fields on screen" \
  jq -e '.settings_open and .settings_fields.api_key and .settings_fields.model' "$work/s1.json"
probe scrolled
check "scrolling left the focus on the game" test "$(q .root.focus scrolled)" = "$game"

# ------------------------------------------------------- type and paste ---
read -r ax ay < <(centre api_key <"$work/s1.json")
read -r mx my < <(centre model <"$work/s1.json")
echo "api_key field centre $ax,$ay; model field centre $mx,$my (root px)" | tee "$out/fields.txt"
k0=$(keys)
click "$ax" "$ay"
for _ in $(seq 50); do probe click; [ "$(q .root.focus click)" = "$sx" ] && break; sleep 0.1; done
check "a click in the API-key field gives the sheet the X focus" test "$(q .root.focus click)" = "$sx"
grep -a 'keyboard focus taken' "$out/overlay.log" | sed 's/\x1b\[[0-9;]*m//g' | tail -n1 >"$out/focus-taken.txt"
xdotool type --delay 60 'sk-ant-test-1234'
wait_status '.api_key_chars == 16'
check "the typed key reached the API-key field (16 characters)" test "$(jq -r .api_key_chars "$work/w.json")" = 16
check "the game got none of the typed keys" test "$(keys)" = "$k0"
printf 'PASTED-KEY-5678' | "$IWR_XCLIP" -quiet -selection clipboard -i >/dev/null 2>&1 &
clip=$!; pids+=($clip)
sleep 0.5
xdotool key ctrl+v
wait_status '.api_key_chars == 31'
check "Ctrl+V pasted the CLIPBOARD into the API-key field (16 + 15 characters)" \
  test "$(jq -r .api_key_chars "$work/w.json")" = 31
click "$mx" "$my"
xdotool type --delay 60 'my-org/model-1'
wait_status '.model_entry == "my-org/model-1"'
check "the typed text reached the model field" test "$(jq -r .model_entry "$work/w.json")" = my-org/model-1
printf -- '-pasted' | "$IWR_XCLIP" -quiet -selection clipboard -i >/dev/null 2>&1 &
pids+=($!)
sleep 0.5
xdotool key ctrl+v
wait_status '.model_entry == "my-org/model-1-pasted"'
check "Ctrl+V pasted into the model field" test "$(jq -r .model_entry "$work/w.json")" = my-org/model-1-pasted
check "the game still got none of the keys" test "$(keys)" = "$k0"
cur_text=$(cursor_shot text-field)
xdotool mousemove 5 5; sleep 0.3
shot 02-typed-and-pasted.png
xdotool mousemove "$mx" "$my"; sleep 0.2
xdotool key ctrl+a ctrl+c
sleep 0.5
copied=$("$IWR_XCLIP" -selection clipboard -o 2>/dev/null)
echo "CLIPBOARD after Ctrl+A Ctrl+C in the model field: $copied" | tee "$out/copied.txt"
check "Ctrl+A Ctrl+C copied the model field to the CLIPBOARD" test "$copied" = my-org/model-1-pasted

# --------------------------------------------------- close: focus returns ---
glines=$(wc -l <"$work/game.jsonl")
xdotool key Escape
wait_status '.settings_open == false'
check "Escape typed into the sheet closed it" test "$(jq -r .settings_open "$work/w.json")" = false
for _ in $(seq 50); do probe closed; [ "$(q .root.focus closed)" = "$game" ] && break; sleep 0.1; done
check "the focus went back to the game" test "$(q .root.focus closed)" = "$game"
check "the game is the active window again" test "$(q .root.active closed)" = "$game"
check "the game logged getting the focus back" bash -c "tail -n +$((glines + 1)) '$work/game.jsonl' | grep -q '\"focused\":true'"
check "no sheet window is left" test -z "$(q "$(sheet) | .window" closed)"
k1=$(keys)
xdotool key --delay 80 z q
for _ in $(seq 30); do [ "$(keys)" -ge $((k1 + 2)) ] && break; sleep 0.1; done
check "keys typed after closing reach the game" test "$(keys)" -ge $((k1 + 2))
grep -a 'focus handed back' "$out/overlay.log" | sed 's/\x1b\[[0-9;]*m//g' | tail -n1 >"$out/focus-back.txt"
xdotool mousemove 5 5; sleep 0.3
shot 03-closed-game-has-keys.png

# ------------------------------------------------------- pointer shapes ---
cur_game=$(cursor_shot game)
status >"$work/s2.json"
read -r gx gy < <(jq -r --argjson s "$scale" '.input_region[0] | [(.x + .width / 2) * $s, (.y + .height / 2) * $s] | map(round) | "\(.[0]) \(.[1])"' "$work/s2.json")
nudge "$gx" "$gy"; sleep 0.3
cur_grip=$(cursor_shot grip)
ctl arrange >/dev/null
wait_status '.mode == "arrange"'
read -r hx hy < <(jq -r --argjson s "$scale" '.panel | [(.x + .width) * $s, (.y + .height) * $s] | map(round) | "\(.[0]) \(.[1])"' "$work/w.json")
nudge "$hx" "$hy"; sleep 0.3
cur_handle=$(cursor_shot handle)
echo "cursor sums: game $cur_game, text field $cur_text, grip $cur_grip, handle $cur_handle" | tee "$out/cursors.txt"
# The four shapes side by side, on grey: game, text field, grip, handle.
magick "$out"/cursor-{game,text-field,grip,handle}.png -background '#808080' -alpha remove +append "$out/04-cursors-game-text-grip-handle.png"
check "the pointer over the text field is not the game's" test "$cur_text" != "$cur_game"
check "the pointer over the grip is not the game's" test "$cur_grip" != "$cur_game"
check "the pointer over a resize handle is not the game's nor the grip's" \
  bash -c "[ '$cur_handle' != '$cur_game' ] && [ '$cur_handle' != '$cur_grip' ]"
ctl read >/dev/null

sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log" | grep -aE 'x11 (backend|window|keyboard|focus|cursor|outputs)' >"$out/backend.log" || true
check "no panic" bash -c "! grep -q panicked '$out/overlay.log'"
e2e_finish "\"display\":$disp,\"dpi\":$dpi"
