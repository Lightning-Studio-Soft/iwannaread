#!/usr/bin/env bash
# Settings take the keyboard on X11 under GNOME (Mutter + XWayland), and the
# game gets it back: the isolated headless GNOME Shell of
# scripts/gnome/session.sh, a fullscreen game, `iwannaread overlay` with its
# settings sheet. Run inside `nix develop .#gnome`:
#
#   scripts/e2e/x11-settings-gnome.sh <display> <out-dir> [foot|stimulus]
#
# The game: `foot` (default) is a Wayland client (fake-game.sh logs keys and
# focus); `stimulus` is iwr-stimulus as an X11 client. The session takes
# displays N and N+1.
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - opening Settings shows the sheet as a managed X window above the
#     fullscreen game, and Mutter's focus stays on the game;
#   - a click in the API-key field gives the sheet Mutter's focus; typed keys
#     reach the field and not the game; Ctrl+V pastes the X CLIPBOARD selection's
#     text; the same in the model field, which `ctl status` reports;
#   - Escape closes the sheet, Mutter's focus goes back to the game, and the
#     game gets the next keys;
#   - the backend reads back where Mutter put the sheet (log line "x11 window
#     moved by the window manager" or none, with its geometry checked).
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
[ -x "${IWR_XCLIP:-}" ] || XCLIP=$(command -v xclip) || { echo "needs xclip" >&2; exit 2; }
XCLIP=${IWR_XCLIP:-$XCLIP}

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
cat /proc/loadavg >"$out/loadavg.txt"
"$G/session.sh" start "$disp" "$state" || exit 1
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "not an isolated runtime dir" >&2; exit 2 ;; esac
work=$state/work; mkdir -p "$work" "$state/app-config" "$state/app-data"
export XDG_CONFIG_HOME=$state/app-config XDG_DATA_HOME=$state/app-data
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1
export RUST_LOG=${RUST_LOG:-info,iced_layershell=debug}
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
gin() { "$G/input.sh" "$state" "$@" >/dev/null; }
park() { gin move 5 5; sleep 0.3; }
probe() { "$bin/iwr-x11-probe" iwannaread >"$out/probe-$1.json"; }
q() { jq -r "$1" "$out/probe-$2.json"; }
sheet() { echo ".windows[] | select(.class | test(\"iwannaread-settings\"))"; }
focus_title() { win | jq -r '.focus_window.title'; }
wait_status() { # wait_status <jq condition on ctl status> (20 s)
  local i
  for i in $(seq 100); do
    ctl status 2>/dev/null >"$work/w.json" && jq -e "$1" "$work/w.json" >/dev/null 2>&1 && return 0
    sleep 0.2
  done
  return 1
}
wait_focus() { # wait_focus <title regex> (10 s)
  local i
  for i in $(seq 50); do focus_title | grep -qE "$1" && return 0; sleep 0.2; done
  return 1
}

# ------------------------------------------------------------------ game ---
game_log=$work/game.log
case "$game_kind" in
foot)
  foot --fullscreen --app-id=iwr-game --title=iwr-game "$SPIKE/scripts/fake-game.sh" "$game_log" \
    >"$work/foot.log" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do [ -s "$game_log.size" ] && break; sleep 0.2; done
  keys() { "$SPIKE/scripts/decode-game-log.sh" "$game_log" | sed -n 's/^keys: //p' | tr -d '\n' | wc -c; }
  ;;
stimulus)
  env -u WAYLAND_DISPLAY "$bin/iwr-stimulus" --fullscreen --title iwr-game \
    --log "$game_log" >"$work/stimulus.log" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do grep -q '"resized"' "$game_log" 2>/dev/null && break; sleep 0.2; done
  keys() { grep -c '"key_press"' "$game_log"; true; }
  ;;
*) echo "game must be foot or stimulus" >&2; exit 2 ;;
esac
game_ok() { win | jq -e '.focus_window.title == "iwr-game" and .focus_window.fullscreen' >/dev/null; }
for _ in $(seq 50); do game_ok && break; sleep 0.2; done
sleep 1
check "the game is fullscreen and focused" game_ok
read -r W H < <(win | jq -r '.focus_window.rect | "\(.[2]) \(.[3])"')

# --------------------------------------------------------------- overlay ---
"$bin/iwannaread" overlay --log "$work/overlay.jsonl" --text "Settings over a fullscreen game" \
  --panel "$(( (W - 800) / 2 )),$(( H - 240 )),800,150" >"$out/overlay.log" 2>&1 &
pids+=($!)
wait_status '.backend == "x11" and .panel != null'
check "the overlay runs on the X11 backend" test "$(jq -r .backend "$work/w.json")" = x11
ctl setting engine claude >/dev/null
sleep 1

# ---------------------------------------------------------- open settings ---
ctl settings >/dev/null
wait_status '.settings_open and .settings_rect != null'
for _ in $(seq 50); do probe open; [ "$(q "$(sheet) | .map_state" open)" = VIEWABLE ] && break; sleep 0.2; done
sleep 1
probe open
win | jq . >"$out/windows-open.json"
check "the sheet is a mapped, managed X window (not override-redirect)" \
  test "$(q "$(sheet) | \"\(.map_state) \(.override_redirect)\"" open)" = "VIEWABLE false"
check "Mutter stacks the sheet above the game" \
  jq -e '(.stack_bottom_to_top | map(.title)) as $t | ($t | map(test("iwannaread-settings")) | index(true)) as $s
    | $s != null and ([$t | to_entries[] | select(.value | test("^iwr-game")) | .key] | all(. < $s))' "$out/windows-open.json"
check "opening it left Mutter's focus on the game" test "$(jq -r .focus_window.title "$out/windows-open.json")" = iwr-game
park
gshot 05-gnome-settings-open.png
# Where Mutter put it, as X reports it, against what the backend asked for.
jq -c "$(sheet) | .geometry" "$out/probe-open.json" >"$out/sheet-geometry.txt"
sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log" | grep -a 'x11 window \(opened\|moved\)' | grep -a 'settings\|moved' >>"$out/sheet-geometry.txt"
jq -c '.settings_rect' "$work/w.json" >>"$out/sheet-geometry.txt"
check "the app's idea of the sheet matches where X says Mutter put it" \
  test "$(jq -c "$(sheet) | .geometry" "$out/probe-open.json")" = "$(jq -c '.settings_rect | [.x, .y, .width, .height] | map(round)' "$work/w.json")"
if [ "${IWR_X11_WORKAREA:-}" = 0 ]; then
  # Placed over the top bar on purpose (IWR_X11_WORKAREA=0): Mutter moves
  # the windows below it, and the backend has to notice.
  check "the backend read back that Mutter moved its windows" \
    grep -aq 'moved by the window manager' "$out/overlay.log"
fi

# Scroll the sheet until both fields are on screen (the wheel moves no focus).
read -r wx wy < <(jq -r '.settings_rect | [.x + .width / 2, .y + .height / 2] | map(round) | "\(.[0]) \(.[1])"' "$work/w.json")
for _ in $(seq 30); do
  ctl status >/dev/null; sleep 0.2
  ctl status >"$work/w.json"
  jq -e '.settings_fields.api_key and .settings_fields.model' "$work/w.json" >/dev/null && break
  gin scroll "$wx" "$wy" 2; sleep 0.2
done
status >"$work/s1.json"
check "scrolled, ctl status reports both text fields on screen" \
  jq -e '.settings_fields.api_key and .settings_fields.model' "$work/s1.json"
check "scrolling left Mutter's focus on the game" test "$(focus_title)" = iwr-game

# ------------------------------------------------------- type and paste ---
centre() { jq -r --arg f "$1" '.settings_fields[$f] | [.x + .width / 2, .y + .height / 2] | map(round) | "\(.[0]) \(.[1])"' "$work/s1.json"; }
read -r ax ay < <(centre api_key)
read -r mx my < <(centre model)
echo "api_key field centre $ax,$ay; model field centre $mx,$my (stage px)" | tee "$out/fields.txt"
k0=$(keys)
gin click "$ax" "$ay"
wait_focus 'iwannaread-settings'
check "a click in the API-key field gives the sheet Mutter's focus" test "$(focus_title)" = iwannaread-settings
gin type 'sk-ant-test-1234'
wait_status '.api_key_chars == 16'
check "the typed key reached the API-key field (16 characters)" test "$(jq -r .api_key_chars "$work/w.json")" = 16
printf 'PASTED-KEY-5678' | "$XCLIP" -quiet -selection clipboard -i >/dev/null 2>&1 &
pids+=($!)
sleep 0.5
gin combo Control_L+v
wait_status '.api_key_chars == 31'
check "Ctrl+V pasted the CLIPBOARD into the API-key field (16 + 15 characters)" \
  test "$(jq -r .api_key_chars "$work/w.json")" = 31
gin click "$mx" "$my"
gin type 'my-org/model-1'
wait_status '.model_entry == "my-org/model-1"'
check "the typed text reached the model field" test "$(jq -r .model_entry "$work/w.json")" = my-org/model-1
check "the game got none of the typed keys" test "$(keys)" = "$k0"
gin combo Control_L+a; gin combo Control_L+c; sleep 0.5
copied=$("$XCLIP" -selection clipboard -o 2>/dev/null)
echo "CLIPBOARD after Ctrl+A Ctrl+C in the model field: $copied" | tee "$out/copied.txt"
check "Ctrl+A Ctrl+C copied the model field to the CLIPBOARD" test "$copied" = my-org/model-1
park
gshot 06-gnome-typed-and-pasted.png

# --------------------------------------------------- close: focus returns ---
gin key Escape
wait_status '.settings_open == false'
check "Escape typed into the sheet closed it" test "$(jq -r .settings_open "$work/w.json")" = false
wait_focus '^iwr-game$'
check "Mutter's focus went back to the game" test "$(focus_title)" = iwr-game
sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log" | grep -a 'focus handed back\|focus taken' >"$out/focus.txt"
k1=$(keys)
gin type zq
for _ in $(seq 30); do [ "$(keys)" -ge $((k1 + 2)) ] && break; sleep 0.2; done
check "keys typed after closing reach the game" test "$(keys)" -ge $((k1 + 2))
park
gshot 07-gnome-closed-game-has-keys.png

sed 's/\x1b\[[0-9;]*m//g' "$out/overlay.log" | grep -aE 'x11 (backend|window|keyboard|focus|outputs)' >"$out/backend.log" || true
check "no panic" bash -c "! grep -q panicked '$out/overlay.log'"
e2e_finish "\"display\":$disp"
