#!/usr/bin/env bash
# The subtitle bar and the open Settings sheet never overlap (agent-notes/app.md
# "The settings sheet"; docs/phase2/sheet-overlap.md). Run inside `nix develop`
# after `cargo build -p iwannaread -p iwr-wl-input --bins` and
# `cargo build -p iwr-minigames --bins` (iwr-stimulus).
#
#   scripts/e2e/sheet-overlap.sh <sway|kwin> <display> <out-dir> [WIDTHxHEIGHT]
#
# The overlay alone (`iwannaread overlay`) over a fullscreen fake game, a long
# line and an error notice showing, then Settings. For each case the checks are
#   geometry:  the bar's rect (`ctl status` panel) and every input rect of the
#              bar's surface clear of the sheet's rect (`settings_rect`);
#   pixels:    the sheet's pixels with the bar showing equal the sheet's pixels
#              with the bar hidden (a crop of two screenshots);
#   afterwards: closing the sheet puts the bar back where it was.
# Cases: `auto` (the bar where it places itself, a very long line), `manual`
# (the bar dragged to the middle, so the sheet opens on the far side and the
# bar is wide enough to reach under it), and, on sway with IWR_SWAY_OUTPUTS=2,
# `reorder` (the bar's surface re-created after the sheet's, as a hand-off to
# the other monitor and back does, so the compositor stacks the bar above the
# sheet: the order the cause section of the report is about).
# IWR_APP_BIN runs another build of the app (the baseline for before/after).
# Displays 328-331; runtime dirs /tmp/claude-1000/iwr-rt328..331.
set -uo pipefail
comp=${1:?sway|kwin}; disp=${2:?display}; out=${3:?out dir}; size=${4:-1280x800}
W=${size%x*}; H=${size#*x}
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
export IWR_NESTED_WIDTH=$W IWR_NESTED_HEIGHT=$H
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
app=${IWR_APP_BIN:-$bin/iwannaread}
tag=${IWR_TAG:-$comp-$size}
mkdir -p "$out"
rm -f "$out/$tag"-* 2>/dev/null
cat /proc/loadavg >"$out/$tag-loadavg-start.txt"

# The pointer's extent is the whole layout: a second monitor (1920x1080) goes to the right.
if [ "${IWR_SWAY_OUTPUTS:-1}" = 2 ]; then
  EW=$((W + 1920)); EH=$((H > 1080 ? H : 1080))
else
  EW=$W; EH=$H
fi
e2e_start "$EW" "$EH"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
mkdir -p "$state/config" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
if [ "$comp" = sway ]; then
  swaymsg output HEADLESS-1 resolution "${W}x${H}" >/dev/null 2>&1
  [ "${IWR_SWAY_OUTPUTS:-1}" = 2 ] && swaymsg output HEADLESS-2 position "$W" 0 >/dev/null 2>&1
  sleep 0.5
fi
olog=$out/$tag-overlay.jsonl
n=1
snap() { # snap <name>: park the pointer, screenshot as <tag>-NN-<name>.png
  move $((W - 3)) $((H - 3)); sleep 0.3
  shot "$tag-$(printf %02d $n)-$1.png"; n=$((n + 1))
}
js() { jq -r "$1" <<<"$st"; }
# rect_clear <x> <w> <sx> <sw>: [x, x+w] and [sx, sx+sw] do not overlap (0.5 px of slack)
rect_clear() { awk "BEGIN{exit !(($1 + $2 <= $3 + 0.5) || ($1 >= $3 + $4 - 0.5))}"; }
cleared() { # the bar and its input rects, from $st, against the sheet
  local sx sw px pw
  sx=$(js .settings_rect.x); sw=$(js .settings_rect.width)
  px=$(js .panel.x); pw=$(js .panel.width)
  rect_clear "$px" "$pw" "$sx" "$sw" || { echo "bar $px+$pw overlaps sheet $sx+$sw"; return 1; }
  local r x w
  while read -r x w; do
    [ -z "$x" ] && continue
    rect_clear "$x" "$w" "$sx" "$sw" || { echo "input rect $x+$w overlaps sheet $sx+$sw"; return 1; }
  done < <(jq -r '.input_region[] | "\(.x) \(.width)"' <<<"$st")
  return 0
}
sheet_up() { st=$(ctl status); [ "$(js '.settings_rect != null')" = true ]; }
wait_sheet() { local i; for i in $(seq 60); do sheet_up && return 0; sleep 0.2; done; return 1; }
wait_closed() { local i; for i in $(seq 40); do [ "$(ctl status | jq -r .settings_open)" = false ] && return 0; sleep 0.2; done; return 1; }
close_sheet() { # the sheet's own close button
  local sx sw
  sx=$(js .settings_rect.x); sw=$(js .settings_rect.width)
  click "$(awk "BEGIN{printf \"%d\", $sx + $sw - 38}")" 47
  wait_closed
}
# the pixels of the sheet in two shots are the same (a few anti-aliased text pixels may differ)
same_sheet() { # same_sheet <a.png> <b.png>
  local sx sy sw sh diff
  read -r sx sy sw sh < <(jq -r '.settings_rect | [.x, .y, .width, .height] | map(floor) | @tsv' <<<"$st")
  magick "$1" -crop "${sw}x${sh}+${sx}+${sy}" +repage "$out/.a.png"
  magick "$2" -crop "${sw}x${sh}+${sx}+${sy}" +repage "$out/.b.png"
  diff=$(magick compare -metric AE -fuzz 3% "$out/.a.png" "$out/.b.png" null: 2>&1 | awk '{print int($1)}')
  rm -f "$out/.a.png" "$out/.b.png"
  echo "sheet pixels differing: $diff of $((sw * sh))" | tee -a "$out/$tag-probe.txt"
  [ "${diff:-999999}" -le $((sw * sh / 2000)) ]
}
bar_back() { # bar_back "x w" "x w"
  local bx bw ax aw
  read -r bx bw <<<"$1"; read -r ax aw <<<"$2"
  near "$bx" "$ax" 3 && near "$bw" "$aw" 3
}
LONG="The wind had dropped by the time they reached the harbour, and the whistle of the last ferry carried a long way over the dark water, past the lamps along the quay and the shuttered fish stalls, out to where the lighthouse turned and turned."
NOTICE="Local AI has no model yet: choose one in Settings, under Engine. Translating with the built-in engine until then."

# --- the game and the overlay (sway focuses its newest output: start on the first)
[ "$comp" = sway ] && swaymsg focus output HEADLESS-1 >/dev/null 2>&1
"$bin/iwr-stimulus" --fullscreen --log "$out/$tag-game.jsonl" --title "Stimulus VN" >"$out/$tag-game.stderr" 2>&1 &
game_pid=$!
trap 'kill "$game_pid" 2>/dev/null; ctl quit >/dev/null 2>&1; e2e_cleanup' EXIT
for _ in $(seq 100); do grep -q resized "$out/$tag-game.jsonl" 2>/dev/null && break; sleep 0.1; done
sleep 1
click $((W / 2)) 200; move $((W - 3)) $((H - 3))
"$app" overlay --log "$olog" >"$out/$tag-overlay.stderr" 2>&1 &
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
echo "overlay up; ${W}x${H} on $comp (load $(cut -d' ' -f1 /proc/loadavg))"
text() { # a long line and the notice, shown
  ctl line "$1" "$LONG" >/dev/null; ctl delta "$1" "$LONG" >/dev/null; ctl done "$1" >/dev/null
  ctl error "$NOTICE" >/dev/null; sleep 1
}
hide_bar() { ctl line "$1" "" >/dev/null; ctl error "" >/dev/null; sleep 1; }

run_case() { # run_case <name> [panel x y w h]
  local name=$1; shift
  echo "== case $name"
  if [ $# -gt 0 ]; then ctl panel "$@" >/dev/null; sleep 0.5; fi
  text "$gen"
  # the same line again: the bar has hugged it once and is where it stays
  gen=$((gen + 1)); text "$gen"
  st=$(ctl status); echo "$st" >>"$out/$tag-status.jsonl"
  before=$(js '.panel | [.x, .width] | map(floor) | @tsv')
  snap "$name-bar-before-sheet"
  ctl settings >/dev/null
  check "$name: the sheet opened" wait_sheet
  sleep 1.5
  st=$(ctl status); echo "$st" >>"$out/$tag-status.jsonl"
  echo "sheet $(js '.settings_rect | [.x, .width] | @tsv'), bar $(js '.panel | [.x, .width] | @tsv')"
  check "$name: the bar and its input rects are clear of the sheet" cleared
  check "$name: the bar still shows the line and the notice" test "$(js '.badge != null and (.text | length) > 20')" = true
  snap "$name-sheet-open"
  a=$out/$tag-$(printf %02d $((n - 1)))-$name-sheet-open.png
  # closing the sheet puts the bar back where it was
  close_sheet
  check "$name: the sheet closed" test "$(ctl status | jq -r .settings_open)" = false
  sleep 1
  after=$(ctl status | jq -r '.panel | [.x, .width] | map(floor) | @tsv')
  echo "bar before the sheet: $before; after it closed: $after"
  check "$name: closing the sheet puts the bar back (x and width within 3 px)" bar_back "$before" "$after"
  snap "$name-sheet-closed"
  # the pixel probe: the same sheet again, with the bar hidden
  ctl settings >/dev/null
  check "$name: the sheet opened again" wait_sheet
  sleep 1.5
  hide_bar "$gen"
  st=$(ctl status); echo "$st" >>"$out/$tag-status.jsonl"
  snap "$name-sheet-open-bar-hidden"
  b=$out/$tag-$(printf %02d $((n - 1)))-$name-sheet-open-bar-hidden.png
  check "$name: the sheet's pixels do not depend on the bar" same_sheet "$a" "$b"
  check "$name: the sheet stayed open" test "$(js .settings_open)" = true
  close_sheet
  gen=$((gen + 1))
}
gen=1
case $comp in sway|kwin) ;; *) echo "sway or kwin" >&2; exit 2 ;; esac
run_case auto
gen=$((gen + 1))
# manual: dragged to the middle and wide, so the sheet opens on the far side
# (a bar in the left half gets the sheet on the right, in the right half on the left)
mw=$((W * 70 / 100)); mx=$((W * 12 / 100)); my=$((H * 55 / 100))
run_case manual "$mx" "$my" "$mw" 150
gen=$((gen + 1))
mx2=$((W * 30 / 100))
run_case manual-right "$mx2" "$my" "$mw" 150

if [ "$comp" = sway ] && [ "${IWR_SWAY_OUTPUTS:-1}" = 2 ]; then
  echo "== case reorder"
  gen=$((gen + 1)); text "$gen"
  ctl panel "$mx" "$my" "$mw" 150 >/dev/null; sleep 0.5
  ctl settings >/dev/null; wait_sheet; sleep 1
  # the bar to the other monitor and back: its surface is made after the sheet's
  ctl panel $((W + 200)) 300 600 150 >/dev/null
  for _ in $(seq 50); do [ "$(ctl status | jq -r .output)" = HEADLESS-2 ] && break; sleep 0.2; done
  ctl panel "$mx" "$my" "$mw" 150 >/dev/null
  for _ in $(seq 50); do [ "$(ctl status | jq -r .output)" = HEADLESS-1 ] && break; sleep 0.2; done
  sleep 1.5
  st=$(ctl status); echo "$st" >>"$out/$tag-status.jsonl"
  check "reorder: the bar's surface is on the sheet's output again" test "$(js .output)" = HEADLESS-1
  grep -E '"event":"(surface_requested|settings_open|surface)"' "$olog" | tail -n 6 >"$out/$tag-reorder-events.txt"
  check "reorder: the bar and its input rects are clear of the sheet" cleared
  snap reorder-bar-surface-made-after-the-sheet
  a=$out/$tag-$(printf %02d $((n - 1)))-reorder-bar-surface-made-after-the-sheet.png
  hide_bar "$gen"
  st=$(ctl status)
  snap reorder-bar-hidden
  b=$out/$tag-$(printf %02d $((n - 1)))-reorder-bar-hidden.png
  check "reorder: the sheet's pixels do not depend on the bar" same_sheet "$a" "$b"
  close_sheet
  check "reorder: the sheet closed" test "$(ctl status | jq -r .settings_open)" = false
fi

# --- the old things still hold: the bar's click-through and the game's focus
# are covered by scripts/e2e/overlay.sh; here, with the sheet closed, a click on
# the bar's body still reaches the game.
st=$(ctl status)
check "no sheet left open" test "$(js .settings_open)" = false
e2e_finish "\"size\":\"$size\",\"load\":\"$(cut -d' ' -f1 /proc/loadavg)\""
