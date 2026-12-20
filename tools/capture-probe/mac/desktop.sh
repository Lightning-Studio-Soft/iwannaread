#!/bin/bash
# The macOS platform runs (docs/phase4/platform.md), on the Mac's desktop. Run
# it INSIDE the S6 runner app (run.sh starts it with `open`), so captures and
# injected events inherit that bundle's privacy grants; never from SSH.
#
#   desktop.sh <dir with the binaries> <out-dir>
#
# Every click is guarded by the runner (the topmost window under the point must
# be the test's), every key meant for the game by the frontmost app. PNGs are
# crops of the test's windows.
set -uo pipefail
BIN=${1:?bin dir}
OUT=${2:?out dir}
R=${RUNNER:?run me through the runner app}
CAP=$BIN/iwr-capture-probe
PROBE=$BIN/mac_platform_probe
mkdir -p "$OUT"
exec >"$OUT/run.log" 2>&1
RES=$OUT/results.jsonl
: >"$RES"
PIDS=()
finish() {
  "$PROBE" --clear-flags >>"$OUT/flags-at-exit.jsonl"
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done
  [ -n "${MOUSE0:-}" ] && "$R" warp $(jq -r '"\(.x) \(.y)"' <<<"$MOUSE0") >/dev/null
  echo "${1:-}" >"$OUT/status"
  exit "${2:-0}"
}
trap 'finish interrupted 1' INT TERM
check() { # name jq-filter file [jq args]: passes when the filter is true over the slurped file
  local name=$1 filter=$2 file=$3 v=false
  shift 3
  jq -s -e "$@" "$filter" "$file" >/dev/null 2>&1 && v=true
  echo "{\"check\":\"$name\",\"pass\":$v}" | tee -a "$RES"
}
# A second look from inside the session. The runner also says false when it gets no
# session data: the strict check is run.sh's, before this starts.
locked() { [ "$("$R" session | jq .locked)" != false ]; }
until_line() { # file jq-filter seconds
  local end=$((SECONDS + $3))
  while ((SECONDS <= end)); do
    jq -s -e "$2" "$1" >/dev/null 2>&1 && return 0
    sleep 0.1
  done
  return 1
}
DOCK=$(pgrep -x Dock | head -1)
game() { # out-name args...: starts a test game, sets GPID
  local log=$OUT/$1.jsonl
  shift
  "$CAP" game "$@" >"$log" 2>&1 &
  GPID=$!
  PIDS+=("$GPID")
  until_line "$log" 'any(.step == "shown")' 10
  settled "$GPID" >/dev/null
}
bounds() { "$R" windows --pids "$1" | jq -c '[.[] | select(.layer == 0)][0].bounds // empty'; }
settled() { # pid: its window's bounds once the opening animation is over
  local a= b i
  for i in $(seq 50); do
    b=$(bounds "$1")
    [ -n "$b" ] && [ "$a" = "$b" ] && break
    a=$b
    sleep 0.2
  done
  echo "$b"
}
front() { # pid x y: a guarded click that makes the game frontmost
  "$R" click "$2" "$3" --expect "$1" --skip "${DOCK:-0}"
  sleep 0.5
}

locked && finish locked 4
MOUSE0=$("$R" mouse)
sw_vers >"$OUT/env.txt"
"$R" preflight | jq -c '{screen_capture, post_event, ax_trusted, locked}' >"$OUT/preflight.json"
"$CAP" displays >"$OUT/displays.json"
SCALE=$(jq '[.displays[] | select(.main)][0].scale' "$OUT/displays.json")
MAINH=$(jq '[.displays[] | select(.main)][0].bounds.height' "$OUT/displays.json")

# --- window capture: pixels, geometry through the script, the window closing
game game-script --script --overlay hidden
"$CAP" window --title "GAME mac" --secs 14 --out "$OUT" >"$OUT/window.jsonl" 2>"$OUT/window.err"
wait "$GPID"

# --- the window going away while its app lives on: closed and released, closed
# but kept, ordered out. One after another: macOS may stop the stream of one
# process when another of the same program ends its own.
for e in close close-kept order-out; do
  game "game-$e" --title "GAME $e" --end $e
  "$CAP" window --title "GAME $e" --secs 9 >"$OUT/window-$e.jsonl" 2>&1
  kill "$GPID" && echo '{"step":"alive-after-the-capture"}' >>"$OUT/game-$e.jsonl"
  wait "$GPID" 2>/dev/null
done

# --- display capture from another process, then from the one that owns the panel
for mode in hidden shown; do
  # A new game each time: while a process that has captured a display and
  # stopped is still alive, no other process of the same app can start a
  # capture (docs/phase4/platform.md "What the runs found").
  kill "$GPID" 2>/dev/null
  wait "$GPID" 2>/dev/null
  game "game-$mode" --overlay $mode --self-capture-when "$OUT/go-$mode"
  B=$(settled "$GPID")
  front "$GPID" $(jq -r '"\(.[0] + 60) \(.[1] + 200)"' <<<"$B") >>"$OUT/clicks.jsonl"
  crop=$(jq -r --argjson s "$SCALE" 'map(. * $s | floor) | join(",")' <<<"$B")
  # The game's fill, and the panel's centre (460,360 from the bottom left).
  px=$(jq -r --argjson s "$SCALE" --argjson h "$MAINH" \
    '"\((.[0] + 60) * $s | floor),\((.[1] + 200) * $s | floor);\(460 * $s | floor),\(($h - 360) * $s | floor)"' <<<"$B")
  "$CAP" output --crop "$crop" --probe "$px" --out "$OUT/output-$mode.png" >"$OUT/output-$mode.json"
done
# The panel shared, so only the exclusion of its own process can hide it.
touch "$OUT/go-shown"
until_line "$OUT/game-shown.jsonl" 'any(has("self_capture"))' 20
kill "$GPID"
wait "$GPID" 2>/dev/null
game game-restart
"$CAP" restart --rounds 5 --main-loop >"$OUT/restart-display.jsonl"
"$CAP" restart --rounds 5 --title "GAME mac" --main-loop >"$OUT/restart-window.jsonl"
kill "$GPID"
wait "$GPID" 2>/dev/null
locked && finish locked 4

# --- hotkeys, the menu-bar item, read on press
game game-press --overlay hidden
GAME=$GPID
game game-other --title "GAME other" --at 900,200
OTHER=$GPID
"$CAP" list >"$OUT/list.json"
HANDLE=$(jq -r '.games[] | select(.title == "GAME mac") | .handle' "$OUT/list.json")
GB=$(settled "$GAME")
OB=$(settled "$OTHER")
P=$OUT/platform.jsonl
"$PROBE" --secs 14 --press "$HANDLE" --open-menu >"$P" 2>"$OUT/platform.err" &
PP=$!
PIDS+=("$PP")
until_line "$P" 'any(.event == "press_watch" or .event == "press_error")' 20
mark() { echo "{\"mark\":\"$1\",\"at_ms\":$(tail -1 "$OUT/inject.jsonl" | jq '.at_ms // 0')}" >>"$OUT/inject.jsonl"; }
inject() { "$PROBE" --post "$@" >>"$OUT/inject.jsonl" 2>&1; }
# In the game, so a key nobody took lands in no one's window.
front "$GAME" $(jq -r '"\(.[0] + 60) \(.[1] + 200)"' <<<"$GB") >>"$OUT/clicks.jsonl"
# Control 0x40000, Shift 0x20000, Option 0x80000, and fn 0x800000, which every
# keyboard sets on a function key (the last line has it off and must fire
# nothing): F13, F15, F16, then Option+F13 and Option+Shift+F16, all held.
inject 0x69,0x860000 --modkeys --front "$GAME" --repeat 3
inject 0x71,0x860000 --modkeys --front "$GAME" --repeat 3
inject 0x6A,0x8E0000 --modkeys --front "$GAME" --repeat 3
inject 0x69,0x880000 --modkeys --front "$GAME" --repeat 3
inject 0x6A,0x8A0000 --modkeys --front "$GAME" --repeat 3
inject 0x69,0x060000 --modkeys --front "$GAME"
# Return (with auto-repeat), keypad Enter, Space, and a letter.
mark game-keys
inject 0x24 --front "$GAME" --repeat 3
inject 0x4C --front "$GAME"
inject 0x31 --front "$GAME"
inject 0x00 --front "$GAME"
# Through the click-through panel, then the same in another window: not counted.
mark panel-click
"$R" click 460 $(jq -n --argjson h "$MAINH" '$h - 360') --expect "$GAME" --skip "${DOCK:-0}" >>"$OUT/clicks.jsonl"
sleep 0.5
mark other
"$R" windows --pids "$GAME,$OTHER" >"$OUT/before-other.json"
front "$OTHER" $(jq -r '"\(.[0] + 400) \(.[1] + 200)"' <<<"$OB") >>"$OUT/clicks.jsonl"
inject 0x24 --front "$OTHER"
# The menu-bar item and its open menu, each a capture of its own rectangle.
rect=$(jq -s -r --argjson h "$MAINH" '[.[] | select(.event == "tray_after")][0].rect | "\(.[0]),\($h - .[1] - .[3]),\(.[2]),\(.[3])"' "$P")
echo "$rect" >"$OUT/item-rect.txt"
screencapture -x -R "$rect" "$OUT/menu-bar-item.png"
until_line "$P" 'any(.event == "menu_open")' 30
sleep 1
"$R" windows --pids "$PP" >"$OUT/menu-windows.json"
MENU=$(jq '[.[] | select(.layer > 25)][0].number // empty' "$OUT/menu-windows.json")
[ -n "$MENU" ] && screencapture -x -o -l "$MENU" "$OUT/menu.png"
until_line "$P" 'any(.event == "done")' 15
"$PROBE" --clear-flags >"$OUT/flags.jsonl"

# --- the checks
near='def near($a): . as $p | ($p | length) == 3 and ([range(3) | ($p[.] - $a[.]) | fabs] | max) <= 12;'
W=$OUT/window.jsonl
check window-first-frame "$near"' .[0] | .size == [1280,864] and (.centre | near([40,120,200]))' "$W"
check window-moves-without-resizing '[.[] | select(.size == [1280,864]) | .geometry.content | [.x, .y]] | unique | length >= 2' "$W"
check window-resized "$near"' [.[] | select(.size == [1600,1064])] | length > 0 and (.[-1].centre | near([40,120,200]))' "$W"
# Minimised at 7 s, back at 9 s, closed at 12 s: no geometry while it is
# away, frames again after, and an error only once it is closed.
t() { jq -s "[.[] | select(.step == \"$1\")][0].at_ms" "$OUT/game-script.jsonl"; }
check window-minimised-has-no-geometry '[.[] | select(.size) | select(.arrival_ms > $a and .arrival_ms < $b)] | length > 0 and .[-1].geometry == null' "$W" --argjson a "$(t minimised)" --argjson b "$(t restored)"
check window-restored "$near"' [.[] | select(.size) | select(.arrival_ms > $b + 1000)] | length > 0 and (.[-1] | .size == [1600,1064] and .geometry.content.width == 800 and (.centre | near([40,120,200])))' "$W" --argjson b "$(t restored)"
check window-app-quit-is-an-error '[.[] | select(has("error"))] | length == 1 and .[0].at_ms > $b + 2000' "$W" --argjson b "$(t restored)"
check frame-times-are-in-order '(map(select(has("started_ms")))[0].started_ms) as $s | [.[] | select(.size)] | all(.timestamp_ms >= $s and .timestamp_ms <= .arrival_ms)' "$W"
# at STEP NAME: when the game of that run took a step.
at() { jq -s "[.[] | select(.step == \"$1\")][0].at_ms" "$OUT/game-$2.jsonl"; }
check closed-and-released-ends-the-capture '[.[] | select(has("error"))] | length == 1 and .[0].at_ms > $a and $alive == 1' "$OUT/window-close.jsonl" --argjson a "$(at closed close)" --argjson alive "$(grep -c alive-after "$OUT/game-close.jsonl")"
for e in order-out:ordered-out close-kept:closed-kept; do
  check "${e#*:}-is-away-then-back" '(any(has("error")) | not) and ([.[] | select(.size)] | ([.[] | select(.arrival_ms > $a and .arrival_ms < $b)] | length > 0 and .[-1].geometry == null) and ([.[] | select(.arrival_ms > $b + 300)] | length > 0 and .[-1].geometry.content.width == 640))' "$OUT/window-${e%:*}.jsonl" --argjson a "$(at "${e#*:}" "${e%:*}")" --argjson b "$(at shown-again "${e%:*}")"
done
# The same window and shared panel: another process sees both, its own neither.
check another-process-sees-the-window-and-panel '.[0].shares | .window > 0.95 and .panel > 0.95' "$OUT/output-shown.json"
check own-process-left-out 'any(.self_capture? | .excludes_overlays == true and .shares.window < 0.05 and .shares.panel < 0.05)' "$OUT/game-shown.jsonl"
check display-from-another-process "$near"' .[0].probes[0].rgb | near([40,120,200])' "$OUT/output-shown.json"
check display-shows-a-shared-panel "$near"' .[0].probes[1].rgb | near([255,128,0])' "$OUT/output-shown.json"
check display-leaves-out-a-sharing-none-panel "$near"' .[0].probes[1].rgb | near([40,120,200])' "$OUT/output-hidden.json"
check restart-in-one-process 'any(.rounds == 5 and .with_a_frame == 5)' "$OUT/restart-display.jsonl"
check restart-a-window 'any(.rounds == 5 and .with_a_frame == 5)' "$OUT/restart-window.jsonl"
check hotkeys-fire-once '[.[] | select(.event == "hotkey") | .id] == ["toggle-arrange","hold-peek","hold-peek:released","snapshot","option-only","option-shift"]' "$P"
check fn-less-function-key-was-posted 'any(.keycode == 105 and .flags == 393216)' "$OUT/inject.jsonl"
check macos-shortcuts-refused 'any(.event == "system_shortcuts" and (.unavailable | length) == 2 and (.unavailable | all(.[1] | contains("is a macOS shortcut"))))' "$P"
check no-modifier-left-set '(map(select(.event == "posted")) | length) >= 11 and all(.[] | select(.event == "posted"); .flags_left == [0,0])' "$OUT/inject.jsonl"
check no-modifier-left-at-the-end '.[0].before == [0,0] and .[0].left == [0,0]' "$OUT/flags.jsonl"
check held-key-refused 'any(.event == "second_provider" and (.unavailable | length) == 1)' "$P"
check defaults-all-bound 'any(.event == "defaults" and .unavailable == [])' "$P"
check tray-actions '[.[] | select(.event == "tray_action") | .action] == ["Activate","Arrange","Settings","Pause { paused: true }","Pause { paused: false }","Quit"]' "$P"
check tray-in-the-menu-bar 'any(.event == "tray_after" and .rect[2] > 0 and .rect[3] > 0)' "$P"
# Two clicks (the window, through the panel) and three keys; not the letter,
# not the repeats, nothing from the other window.
check presses-in-the-game-only '([.[] | select(.event == "press") | .kind]) as $k | ($k | map(select(. == "click")) | length) == 2 and ($k | map(select(. == "key")) | length) == 3' "$P"
check other-window-got-its-input '(map(select(.mark == "other")) | length) == 1 and .[-1].event == "posted"' "$OUT/inject.jsonl"
finish ok 0
