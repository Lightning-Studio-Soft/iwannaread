#!/usr/bin/env bash
# `iwannaread run` against the mini games (tools/minigames) on nested sway:
# each game windowed (floating 1120x700 at 80,50), autoplaying, read with the
# echo translator. The games log every text with its rect and the truth, so
# tools/minigames/examples/score.rs scores what the pipeline read (CER),
# whether each finished line was translated once, and where the overlay drew.
#
#   scripts/e2e/minigames.sh all <out-dir>                     # the four parts, displays 256-259
#   scripts/e2e/minigames.sh novel-subtitle|novel-area|rhythm-area|novel-default <display> <out-dir>
#
#   novel-subtitle  iwr-novel, subtitle panel, the region picked on the dialogue
#                   box (name plate and text, not the quick-menu row): the whole
#                   story on autoplay (~30 lines, ~3 min)
#   novel-default   the same with run's default dialogue region (the
#                   bottom 38 %, quick-menu labels included): the check that
#                   English UI labels stay out of the Japanese lines (it read
#                   0/30 before that fix, docs/phase2/minigames.md "Found")
#   novel-area      iwr-novel, an area in place on the dialogue text (12 lines)
#   rhythm-area     iwr-rhythm, 「放課後ネオン」 (a lyric every 3 s), an area in
#                   place on the lyric and the next lyric, the whole song
#
# Build first:
#   cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
# Environment: IWR_MODELS_DIR (default .cache/models), IWR_E2E_PROFILE
# (debug, default, or release for iwannaread and the games), IWR_E2E_WRAP (a
# command put before the game and the app, e.g. "taskset -c 0-3", a laptop
# proxy), IWR_E2E_APP_ARGS (more `run` flags, e.g. "--stall-grace 0"),
# IWR_E2E_TRANSLATOR (echo, default; opus-mt for real translations),
# IWR_E2E_TASKSET (CPUs to pin the app alone to, e.g. 0-3), IWR_SPAN_LOG (span
# timings, scripts/e2e/latency.sh).
# Displays 256-259; runtime dirs /tmp/claude-1000/iwr-rt256..259.
set -uo pipefail

part=${1:?all, novel-subtitle, novel-area, rhythm-area or novel-default}
if [ "$part" = all ]; then
  out=${2:?out dir}
  rc=0
  bash "$0" novel-subtitle 256 "$out" || rc=1
  bash "$0" novel-area 257 "$out" || rc=1
  bash "$0" rhythm-area 258 "$out" || rc=1
  bash "$0" novel-default 259 "$out" || rc=1
  if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q "$out"/*.png; fi
  jq -s '{pass: (map(.pass) | all), parts: .}' "$out"/*-score.json >"$out/results.json"
  echo "results: $out/results.json (rc=$rc)"
  exit $rc
fi
disp=${2:?display}; out=${3:?out dir}
case $part in novel-subtitle | novel-default | novel-area | rhythm-area) ;; *) echo "unknown part $part" >&2; exit 2 ;; esac
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
profile=${IWR_E2E_PROFILE:-debug}
bin=$root/target/$profile
dbg=$root/target/debug
score=$dbg/examples/score
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
for b in "$bin/iwannaread" "$bin/iwr-novel" "$bin/iwr-rhythm" "$dbg/iwr-wl-input" "$score"; do
  [ -x "$b" ] || { echo "missing $b (see the header for the build command)" >&2; exit 1; }
done
rm -f "$out/$part"-* 2>/dev/null

e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
app_pid=; game_pid=; poll_pid=
finish() {
  [ -n "$poll_pid" ] && kill "$poll_pid" 2>/dev/null
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 50); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  e2e_cleanup
}
trap finish EXIT
trap 'exit 1' TERM INT

p=$out/$part
game_log=$p-game.jsonl
plog=$p-pipeline.jsonl
park() { move 1275 6; }
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
gt() { [ "$(countlog "$1" "$2")" -gt "$3" ]; }
has() { grep -q "$2" "$1" 2>/dev/null; }

title="iwr-$part"
case $part in
  novel-*) game=("$bin/iwr-novel" --autoplay --hold "${IWR_E2E_HOLD_MS:-9000}" --auto-delay 3000 --quit-at-end) ;;
  rhythm-*) game=("$bin/iwr-rhythm" --autoplay --hold 9000 --song 1 --difficulty 1) ;;
esac
# shellcheck disable=SC2086
${IWR_E2E_WRAP:-} "${game[@]}" --size 1120x700 --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
# The window can map after its first log line: retry until sway has floated and sized it.
for _ in $(seq 20); do
  swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
  sleep 0.5
  read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" \
    '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
  [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
done
sleep 1
echo "game at $gx,$gy ${gw}x$gh"
check game_window_found test -n "${gw:-}"
park
shot "$part-00-game-only.png"

args=(run --window "$title" --translator "${IWR_E2E_TRANSLATOR:-echo}" --tm off --log "$plog" --overlay-log "$p-overlay.jsonl")
if [ "$part" = novel-subtitle ]; then
  # The dialogue box as a player would pick it: plate and text, window coordinates.
  args+=(--region "$(awk -v w="$gw" -v h="$gh" 'BEGIN { printf "%d,%d,%d,%d", 0.04 * w, 0.615 * h, 0.92 * w, 0.27 * h }')")
fi
pin=(); [ -n "${IWR_E2E_TASKSET:-}" ] && pin=(taskset -c "$IWR_E2E_TASKSET")
# shellcheck disable=SC2086
${IWR_E2E_WRAP:-} "${pin[@]}" "$bin/iwannaread" "${args[@]}" ${IWR_E2E_APP_ARGS:-} >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
wait_until 300 gt "$plog" capture_started 0 || echo "capture did not start"
check capture_started gt "$plog" capture_started 0

# The area, global logical: the game's text rects (fractions of its window,
# tools/minigames layout) padded by 8 px.
area_of() { # area_of x0 y0 x1 y1 (fractions)
  awk -v gx="$gx" -v gy="$gy" -v w="$gw" -v h="$gh" -v a="$1" -v b="$2" -v c="$3" -v d="$4" \
    'BEGIN { x = int(gx + a * w - 8); y = int(gy + b * h - 8); printf "%d %d %d %d", x, y, int(gx + c * w + 8) - x, int(gy + d * h + 8) - y }'
}
case $part in
  novel-area) read -r ax ay aw ah <<<"$(area_of 0.07 0.70 0.93 0.885)" ;;
  rhythm-area) read -r ax ay aw ah <<<"$(area_of 0.08 0.76 0.92 0.92)" ;;
esac
case $part in *-area)
  ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
  sleep 1
  check area_set_in_place test "$(ctl status | jq -r .display)" = in_place
;; esac
( while kill -0 "$app_pid" 2>/dev/null; do ctl status 2>/dev/null | jq -c . >>"$p-status.jsonl" 2>/dev/null; sleep 1; done ) &
poll_pid=$!

# Run the game through, taking pictures at the moments that matter.
n_shot=1
snap() { park; sleep 0.3; shot "$(printf '%s-%02d-%s.png' "$part" "$n_shot" "$1")"; n_shot=$((n_shot + 1)); }
lines() { # lines <kind>: distinct ids of that kind shown complete so far
  jq -r --arg k "$1" 'select((.event == "text_shown" or .event == "text_complete") and .kind == $k and .complete == true) | .id' "$game_log" 2>/dev/null | sort -u | wc -l
}
lines_ge() { [ "$(lines "$1")" -ge "$2" ]; } # lines_ge <kind> <n>: evaluated on every try
case $part in
  novel-subtitle | novel-default)
    wait_until 600 gt "$plog" translation 0 || echo "no first translation"
    sleep 1; snap first-line
    wait_until 900 has "$game_log" '"screen":"choice"' && { sleep 0.8; snap choice; }
    for want in 14 22; do
      wait_until 1500 lines_ge dialogue "$want"
      sleep 2.5; snap "line-$want"
    done
    wait_until 2400 has "$game_log" '"screen":"end_card"' && { sleep 1; snap end-card; }
    wait_until 100 has "$game_log" '"event":"quit"'
    ;;
  novel-area)
    for want in 2 6 12; do
      wait_until 1500 lines_ge dialogue "$want"
      sleep 2.5; snap "line-$want"
    done
    ;;
  rhythm-area)
    wait_until 300 has "$game_log" '"event":"song_start"'
    for t in 15 35 55; do
      sleep "$([ "$t" = 15 ] && echo 15 || echo 20)"; snap "play-${t}s"
    done
    wait_until 300 has "$game_log" '"event":"results"' && { sleep 1.5; snap results; }
    ;;
esac
check game_ran_through test "$(countlog "$game_log" text_shown)" -gt 5
kill "$poll_pid" 2>/dev/null; poll_pid=
check overlay_never_got_a_key test "$(ctl status | jq .key_presses)" -eq 0

case $part in
  novel-subtitle | novel-default) sargs=(subtitle --kinds dialogue) ;;
  novel-area) sargs=(area --kinds dialogue) ;;
  rhythm-area) sargs=(area --kinds lyric,lyric_next) ;;
esac
"$score" "${sargs[@]}" --game "$game_log" --pipeline "$plog" --status "$p-status.jsonl" \
  --origin "$gx,$gy" --out "$p-lines.json" | tee "$p-score.log"
score_ok=${PIPESTATUS[0]}
check score_checks test "$score_ok" = 0
la=$(cat /proc/loadavg)
{
  echo "{\"part\":\"$part\",\"display\":$disp,\"profile\":\"$profile\",\"game\":[$gx,$gy,$gw,$gh],\"loadavg\":\"$la\","
  echo "\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "],\"score\":"
  jq 'del(.lines)' "$p-lines.json" 2>/dev/null || echo null
  echo "}"
} | jq . >"$p-score.json"
echo "$part: fail=$fail ($p-score.json)"
exit $fail
