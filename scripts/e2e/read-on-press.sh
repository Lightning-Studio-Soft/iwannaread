#!/usr/bin/env bash
# Read on press (docs/phase2/read-on-press.md), live:
#
#   scripts/e2e/read-on-press.sh x11 <display> <out-dir>
#   scripts/e2e/read-on-press.sh sway <display> <out-dir>
#
# x11: Xvfb + openbox (scripts/x11/session.sh), the iwr-novel mini game and a
#   second window, xdotool for keys and clicks (XTEST, so the server makes
#   real raw events). `iwannaread run --read-on presses`, then:
#   1. Enter, Space, a click on the scene and keypad Enter in the game: each
#      line is read right after its press;
#   2. `a` (the game's auto mode, not a trigger key): the game goes on by
#      itself and nothing is read;
#   3. Enter and a click in the other window while the game goes on: nothing
#      is read;
#   4. auto off, Enter in the game: read again; `ctl read-now`: read.
# sway (Wayland, nested headless sway): `--read-on presses` falls back with
#   the reason, Settings says why; `--read-on shortcut` reads nothing on
#   Enter and reads on `ctl read-now` (what a sway binding of the read-now
#   shortcut runs).
#
# Build first: cargo build --release -p iwannaread -p iwr-minigames --bins;
# cargo build -p iwr-wl-input (sway). Displays 300-304.
set -uo pipefail

comp=${1:?x11 or sway}; disp=${2:?display}; out=${3:?out dir}
case $comp in x11 | sway) ;; *) echo "x11 or sway" >&2; exit 2 ;; esac
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
rel=$root/target/${IWR_E2E_PROFILE:-release}
for b in "$rel/iwannaread" "$rel/iwr-novel"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 2; }
done
mkdir -p "$state/config" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
rm -f "$out"/*.png "$out"/*.jsonl "$out"/*.json "$out"/*.txt "$out"/*.stderr 2>/dev/null
cat /proc/loadavg >"$out/loadavg-start.txt"

app_pid=; pids=()
finish() {
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 50); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  local q; for q in "${pids[@]}"; do kill "$q" 2>/dev/null; done
  if [ "$comp" = x11 ]; then "$root/scripts/x11/session.sh" stop "$state"; else e2e_cleanup; fi
}
trap finish EXIT
trap 'exit 1' TERM INT

if [ "$comp" = sway ]; then
  e2e_start
else
  rt=/tmp/claude-1000/iwr-rt$disp
  rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
  unset WAYLAND_DISPLAY
  export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
  "$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 96 || exit 2
  # shellcheck disable=SC1091
  source "$state/env"
  export IWR_XVFB_DISPLAY=$DISPLAY
  dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
    3>"$state/bus" >/dev/null 2>&1 &
  pids+=($!)
  for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
  DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus"); export DBUS_SESSION_BUS_ADDRESS
  # A compositor, so the root window's screenshot holds the game's GL picture.
  "${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
  pids+=($!)
  use_wl_input=0
  shot() { import -window root "$out/$1"; }
fi
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
bin=$rel
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { local n; n=$(grep -c "\"event\":\"$2\"" "$1" 2>/dev/null); echo "${n:-0}"; }
logged() { [ "$(countlog "$1" "$2")" -ge "${3:-1}" ]; }
plog=$out/pipeline.jsonl
glog=$out/game.jsonl
translations() { countlog "$plog" translation; }
reads() { countlog "$plog" settled; }
complete() { jq -s '[.[] | select(.event == "text_complete" and .kind == "dialogue")] | length' "$glog" 2>/dev/null || echo 0; }
shown() { jq -s '[.[] | select(.event == "text_shown" and .kind == "dialogue")] | length' "$glog" 2>/dev/null || echo 0; }
line_done() { [ "$(complete)" -ge "$(shown)" ] && [ "$(shown)" -ge 1 ]; }
more_than() { [ "$("$1")" -gt "$2" ]; }
park() { move 1275 795; }
key() { DISPLAY="$IWR_XVFB_DISPLAY" xdotool key "$1"; }
phase() { echo "== $*"; echo "{\"phase\":\"$*\",\"translations\":$(translations),\"reads\":$(reads),\"lines_shown\":$(shown)}" >>"$out/phases.jsonl"; }

# The game, past its title card, on its first line.
title=iwr-press
"$bin/iwr-novel" --size 1120x700 --title "$title" --log "$glog" >"$out/game.stderr" 2>&1 &
pids+=($!)
wait_for_event "$glog" screen 100 || { echo "the game did not start"; exit 1; }
if [ "$comp" = x11 ]; then
  for _ in $(seq 100); do w=$(xdotool search --name "^$title\$" 2>/dev/null | head -n1); [ -n "$w" ] && break; sleep 0.2; done
  xdotool windowmove "$w" 80 50; sleep 1
  eval "$(xdotool getwindowgeometry --shell "$w")"
  gx=$X; gy=$Y; gw=$WIDTH; gh=$HEIGHT
else
  for _ in $(seq 20); do
    swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
    sleep 0.5
    read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" \
      '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
    [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
  done
fi
echo "game at $gx,$gy ${gw}x$gh"
cx=$((gx + gw / 2)); cy=$((gy + gh / 3))
click "$cx" "$cy"
wait_until 300 line_done
park

start_app() { # start_app <read-on>
  "$bin/iwannaread" run --capture "$([ "$comp" = x11 ] && echo x11 || echo ext)" --window "$title" \
    --read-on "$1" --translator opus-mt --tm off \
    --log "$plog" --overlay-log "$out/overlay.jsonl" >>"$out/app.stderr" 2>&1 &
  app_pid=$!
  wait_until 300 logged "$plog" capture_started || { echo "capture did not start"; exit 1; }
}

if [ "$comp" = x11 ]; then
  # The other window, top-left, outside the game's rectangle at (20, 20).
  "$bin/iwr-novel" --size 240x160 --title iwr-other --log "$out/other.jsonl" >"$out/other.stderr" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do ow=$(xdotool search --name '^iwr-other$' 2>/dev/null | head -n1); [ -n "$ow" ] && break; sleep 0.2; done
  xdotool windowmove "$ow" 0 0; sleep 0.5
  xdotool windowactivate --sync "$w" 2>/dev/null; sleep 0.5

  start_app presses
  check press_watch_on_x11 jq -se 'any(.[]; .event == "press_watch" and .watching == true and .backend == "x11-xinput2")' "$plog"
  # What is on screen at the start is read once.
  wait_until 600 more_than translations 0
  check line_on_screen_read_at_start more_than translations 0
  sleep 2; park; shot 01-start.png
  phase start

  # 1. Presses in the game.
  n=0
  for p in Return space click KP_Enter; do
    wait_until 300 line_done
    sleep 1
    t0=$(translations); l0=$(shown)
    if [ "$p" = click ]; then click "$cx" "$cy"; park; else key "$p"; fi
    wait_until 100 more_than shown "$l0"
    wait_until 100 more_than translations "$t0"
    if more_than translations "$t0"; then n=$((n + 1)); fi
    echo "press $p: line $(shown), translations $t0 -> $(translations)"
  done
  check every_press_read_its_line test "$n" = 4
  wait_until 300 line_done; sleep 2
  shot 02-after-presses.png
  phase presses
  check triggers_name_only_key_or_click \
    jq -se '[.[] | select(.event == "trigger") | .from] | (length >= 4) and all(. == "key" or . == "click" or . == "read-now")' "$plog"

  # 2. The game goes on by itself (auto mode: `a`, not a trigger key).
  t0=$(translations); l0=$(shown); u0=$(countlog "$plog" settled_unread)
  key a
  sleep 14
  echo "auto: lines $l0 -> $(shown), translations $t0 -> $(translations)"
  check game_went_on_by_itself test "$(shown)" -ge $((l0 + 3))
  check nothing_read_without_a_press test "$(translations)" = "$t0"
  check its_changes_were_seen_not_read test "$(countlog "$plog" settled_unread)" -gt "$u0"
  shot 03-auto-not-read.png
  phase auto

  # 3. Enter and a click in the other window, while the game goes on.
  t0=$(translations); g0=$(countlog "$plog" trigger)
  xdotool windowactivate --sync "$ow" 2>/dev/null; sleep 0.5
  key Return; sleep 0.5; key space; sleep 0.5
  click 20 20; park
  sleep 5
  check other_window_got_the_keys jq -se '[.[] | select(.event == "input")] | length >= 1' "$out/other.jsonl"
  check presses_elsewhere_not_read test "$(translations)" = "$t0"
  check no_trigger_from_other_window test "$(countlog "$plog" trigger)" = "$g0"
  phase other-window

  # 4. Back in the game: auto off (`a`), then Enter; then read-now.
  xdotool windowactivate --sync "$w" 2>/dev/null; sleep 0.5
  key a; sleep 3
  wait_until 300 line_done; sleep 1
  t0=$(translations)
  key Return
  wait_until 100 more_than translations "$t0"
  check enter_in_the_game_read_again more_than translations "$t0"
  wait_until 300 line_done; sleep 2
  r0=$(reads)
  ctl read-now >/dev/null
  wait_until 50 more_than reads "$r0"
  check read_now_reads more_than reads "$r0"
  check read_now_logged jq -se 'any(.[]; .event == "trigger" and .from == "read-now")' "$plog"
  sleep 1; shot 04-after-read-now.png
  phase end
else
  # Wayland: presses cannot be watched; the reason is logged and shown.
  start_app presses
  check press_watch_refused_on_wayland \
    jq -se 'any(.[]; .event == "press_watch" and .watching == false and (.why | startswith("Wayland")))' "$plog"
  wait_until 600 more_than translations 0
  check falls_back_to_changes more_than translations 0
  ctl settings >/dev/null; sleep 2; park
  shot 01-settings-wayland.png
  ctl quit >/dev/null 2>&1; wait "$app_pid" 2>/dev/null; app_pid=

  # The shortcut mode: Enter reads nothing, read-now reads.
  start_app shortcut
  wait_until 600 more_than translations 0
  sleep 2
  t0=$(translations)
  wait_until 300 line_done; sleep 1
  l0=$(shown)
  vin key 28 # Enter, to the focused game
  wait_until 100 more_than shown "$l0"
  wait_until 300 line_done; sleep 3
  check game_advanced_on_enter more_than shown "$l0"
  check enter_not_read_on_wayland test "$(translations)" = "$t0"
  shot 02-shortcut-before.png
  ctl read-now >/dev/null
  wait_until 100 more_than translations "$t0"
  check read_now_reads_the_new_line more_than translations "$t0"
  sleep 1.5; shot 03-shortcut-after-read-now.png
fi

cat /proc/loadavg >"$out/loadavg-end.txt"
check no_key_contents_logged bash -c "! grep -hiE '\"(keycode|keysym|detail|key_name)\"' '$plog' '$out/overlay.jsonl'"
ctl quit >/dev/null 2>&1; sleep 0.5
jq -sc '[.[] | select(.event == "trigger" or .event == "press_watch" or .event == "summary")]' "$plog" >"$out/triggers.json"
{
  echo "{\"compositor\":\"$comp\",\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "]}"
} | jq . >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
exit $fail
