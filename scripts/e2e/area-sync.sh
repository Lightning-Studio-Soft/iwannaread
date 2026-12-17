#!/usr/bin/env bash
# The area the overlay shows is the area the pipeline reads, whatever moved
# it; and other settings changed while running take effect. Headless sway,
# `iwannaread run` with the echo translator (2026-12-01 review fixes). Run
# inside `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/area-sync.sh <display-number> <out-dir>
#
# Environment: IWR_MODELS_DIR (default <repo>/.cache/models), the OCR models.
#
# Checks, with screenshots:
#   A. A saved display ("copy") is the one in effect: the first area without a
#      display of its own (`ctl area X Y W H`) shows as a copy.
#   B. A windowed game, an area in place over its lyric line:
#      1. an Arrange drag moves the area; the pipeline hears it once, at the
#         end of the drag, and reads the new rectangle;
#      2. `ctl nudge` moves it; the pipeline hears that too;
#      3. the game window moves 200 px: the area follows, the pipeline reads
#         the moved rectangle, and the translations land on the moved text;
#      4. the game's text then changes, and the new text is read there.
#   C. A console (a folder of frames as the capture card), in its mirror:
#      1. cancelling the picker (Escape, then a right click) brings back the
#         area the user had, in the overlay and in the pipeline;
#      2. "Translate into" changed in Settings restarts translating into it.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
rm -f "$out"/*.png "$out"/*.jsonl "$out"/*.json "$out"/*.stderr "$out"/*.txt 2>/dev/null
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
for b in "$bin/iwannaread" "$bin/iwr-stimulus" "$bin/iwr-hdmi-sim" "$bin/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (cargo build --workspace)" >&2; exit 1; }
done

app_pid=
stop_app() {
  [ -n "$app_pid" ] || return 0
  ctl quit >/dev/null 2>&1
  for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
  kill "$app_pid" 2>/dev/null
  app_pid=
}
trap 'stop_app; e2e_cleanup' EXIT
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
gt() { [ "$(countlog "$2" "$3")" -gt "$4" ]; }   # gt countlog <log> <event> N
park() { move 1275 795; }
cfg=$XDG_CONFIG_HOME/iwannaread/config.toml
mkdir -p "$(dirname "$cfg")"
r4() { jq -c '[.x,.y,.width,.height] | map(round)'; }
# The pipeline's area reads, from its log: "Area { area: Rect { x: 1.0, ... } }".
areas() { # areas <pipeline-log> -> one "[x,y,w,h]" per area mode event
  grep '"event":"mode"' "$1" | jq -r '.mode' | grep -o 'Rect { [^}]*}' |
    sed -E 's/Rect \{ x: ([-0-9.e]+), y: ([-0-9.e]+), width: ([-0-9.e]+), height: ([-0-9.e]+) \}/\1 \2 \3 \4/' |
    awk '{printf "[%d,%d,%d,%d]\n", $1+($1<0?-0.5:0.5), $2+($2<0?-0.5:0.5), $3+0.5, $4+0.5}'
}
nareas() { areas "$1" | wc -l; }
last_area() { areas "$1" | tail -n1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }

# ---- A. the saved display is applied at start
printf 'version = 2\nmode = "copy"\n' >"$cfg"
"$bin/iwannaread" overlay --log "$out/a-overlay.jsonl" >"$out/a-overlay.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
sleep 1
s=$(status)
check a_no_area_shows_the_bar test "$(jq -r .display <<<"$s")" = subtitle
ctl area 200 300 480 120 >/dev/null
sleep 0.6
s=$(status)
check a_saved_copy_is_the_display_of_the_first_area test "$(jq -r .display <<<"$s")" = copy
park
shot 01-saved-copy-applied.png
stop_app
rm -f "$cfg"

# ---- B. a windowed game, an area in place
title="Stimulus rhythm"
# Two lyrics: the first is the scene's own (what A and B1–B3 read); a click
# on the game brings the second (B4).
printf '%s\n' "言葉の弾丸で夜を撃ち抜け" "止まらない鼓動を刻め" >"$state/lyrics.txt"
"$bin/iwr-stimulus" --cjk-font --scene rhythm --script "$state/lyrics.txt" --title "$title" --log "$out/game.jsonl" \
  >"$out/game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$out/game.jsonl" blocks 100 || { echo "the game did not start"; exit 1; }
swaymsg "[title=\"^$title\$\"] floating enable, resize set 960 600, move position 60 60" >/dev/null
sleep 2   # its layout settles after the resize
game_rect() { # the game's content rect, global logical: x y w h
  swaymsg -t get_tree | jq -r --arg t "$title" \
    '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1
}
read -r gx gy gw gh <<<"$(game_rect)"
echo "game at $gx,$gy ${gw}x$gh"
blocks=$(grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c .blocks)
echo "$blocks" | jq . >"$out/b-game-blocks.json"
# The lyric line (block 4), window coordinates, padded: the area.
read -r bx by bw bh <<<"$(jq -r '.[4] | [.x - 16, .y - 12, .width + 32, .height + 24] | map(floor) | map(tostring) | join(" ")' <<<"$blocks")"
plog=$out/b-pipeline.jsonl
olog=$out/b-overlay.jsonl
"$bin/iwannaread" run --window "$title" --translator echo --tm off --log "$plog" --overlay-log "$olog" \
  >"$out/b-app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
wait_until 300 gt countlog "$plog" capture_started 0 || echo "capture did not start"
check b_capture_started gt countlog "$plog" capture_started 0
ax=$((gx + bx)); ay=$((gy + by))
ctl area "$ax" "$ay" "$bw" "$bh" in-place >/dev/null
wait_until 100 test "$(last_area "$plog")" = "[$ax,$ay,$bw,$bh]"
check b_pipeline_reads_the_picked_area test "$(last_area "$plog")" = "[$ax,$ay,$bw,$bh]"
wait_until 300 gt countlog "$plog" blocks_done 0 || echo "no blocks"
sleep 1; park
shot 02-area-in-place.png
s=$(status); echo "$s" >"$out/b-status-1.json"
check b_blocks_drawn test "$(jq '.blocks | length' <<<"$s")" -gt 0

# 1. an Arrange drag of the area, 8 steps: one area for the pipeline, at the end
n0=$(nareas "$plog"); m0=$(countlog "$olog" area_moved); b0=$(countlog "$plog" blocks_done)
ctl arrange >/dev/null; sleep 0.4
cx=$((ax + bw / 2)); cy=$((ay + bh / 2))
drag "$cx" "$cy" $((cx + 40)) $((cy - 30)) 8
sleep 1
ctl read >/dev/null
s=$(status)
moved=$(jq -c '.area' <<<"$s" | r4)
check b1_drag_moved_the_area test "$moved" = "[$((ax + 40)),$((ay - 30)),$bw,$bh]"
wait_until 50 test "$(last_area "$plog")" = "$moved"
check b1_pipeline_reads_the_dragged_area test "$(last_area "$plog")" = "$moved"
check b1_pipeline_heard_it_once test "$(( $(nareas "$plog") - n0 ))" -eq 1
check b1_overlay_sent_it_once test "$(( $(countlog "$olog" area_moved) - m0 ))" -eq 1
wait_until 100 gt countlog "$plog" blocks_done "$b0" || echo "no read of the dragged area"
check b1_dragged_area_read gt countlog "$plog" blocks_done "$b0"
sleep 0.6; park
shot 03-after-drag.png

# 2. ctl nudge
read -r ax ay < <(jq -r '.area | [.x, .y] | map(round) | @tsv' <<<"$s")
ctl nudge 0 20 >/dev/null
sleep 0.4
check b2_nudge_moved_the_area test "$(status | jq -c .area | r4)" = "[$ax,$((ay + 20)),$bw,$bh]"
wait_until 50 test "$(last_area "$plog")" = "[$ax,$((ay + 20)),$bw,$bh]"
check b2_pipeline_reads_the_nudged_area test "$(last_area "$plog")" = "[$ax,$((ay + 20)),$bw,$bh]"
ay=$((ay + 20))
# Back over the lyric line, by `ctl panel`, before the window moves.
ax=$((gx + bx)); ay=$((gy + by))
ctl panel "$ax" "$ay" "$bw" "$bh" >/dev/null
wait_until 50 test "$(last_area "$plog")" = "[$ax,$ay,$bw,$bh]"
check b2_pipeline_reads_the_area_set_by_ctl_panel test "$(last_area "$plog")" = "[$ax,$ay,$bw,$bh]"
b0=$(countlog "$plog" blocks_done)
wait_until 100 gt countlog "$plog" blocks_done "$b0"
sleep 0.6

# 3. the game window moves 200 px right and 40 down. The text moved with
# the area, so the pipeline's read of the moved area ends on the same text
# (`ocr_skip`, or its blocks again with their translations reused), and the
# overlay's blocks moved along with the window.
o0=$(countlog "$plog" ocr)
texts() { grep '"event":"blocks_done"' "$plog" | tail -n1 | jq -c .texts; }
before=$(texts)
swaymsg "[title=\"^$title\$\"] move position 260 100" >/dev/null
sleep 0.5
read -r gx2 gy2 _ _ <<<"$(game_rect)"
dx=$((gx2 - gx)); dy=$((gy2 - gy))
echo "game moved by $dx,$dy"
check b3_window_moved test "$dx" -eq 200
want="[$((ax + dx)),$((ay + dy)),$bw,$bh]"
wait_until 100 test "$(status | jq -c .area | r4)" = "$want"
check b3_area_follows_the_window test "$(status | jq -c .area | r4)" = "$want"
wait_until 100 test "$(last_area "$plog")" = "$want"
check b3_pipeline_reads_the_moved_area test "$(last_area "$plog")" = "$want"
# The pipeline moved its own area with the window (`area_follows_game`), so
# the overlay's moved area arrives as the same region: no reset, and nothing
# new to read while the text stays (before 2026-12-02 it re-read, and once read
# a stale frame: `市`). Either way the text read must stay the lyric.
sleep 2
check b3_ends_on_the_same_text test "$(texts)" = "$before"
check b3_pipeline_followed_the_window_itself test "$(countlog "$plog" area_follows_game)" -ge 1
sleep 1; park
s=$(status); echo "$s" >"$out/b-status-moved.json"
# The lyric's text, where it is now on screen (game blocks are window-local).
lyric=$(jq -c --argjson x "$gx2" --argjson y "$gy2" '.[4] | [.x + $x, .y + $y, .width, .height] | map(round)' <<<"$blocks")
echo "lyric now at $lyric"
check b3_a_translation_sits_on_the_moved_lyric jq -e --argjson l "$lyric" \
  '[.blocks[] | select(.text != "") | .rect | select(.x < $l[0] + $l[2] and .x + .width > $l[0] and .y < $l[1] + $l[3] and .y + .height > $l[1])] | length > 0' <<<"$s"
shot 04-window-moved-area-followed.png
# 4. After the move the game's lyric changes (a click on the game advances it):
# the new text is read in the moved area, so translating goes on.
before=$(texts)
click $((gx2 + 60)) $((gy2 + 60))
wait_until 150 test "$(texts)" != "$before" || echo "no read of the new lyric after the move"
check b4_new_text_after_the_move_is_read test "$(texts)" != "$before"
echo "lyric texts: before $before, after $(texts)"
sleep 1; park
shot 05-new-lyric-after-the-move.png
cp "$XDG_CONFIG_HOME/iwannaread/profiles.toml" "$out/b-profiles.toml" 2>/dev/null
stop_app
kill "$game_pid" 2>/dev/null

# ---- C. a console in its mirror
frames=$state/frames
"$bin/iwr-hdmi-sim" --png-out "$state/rows" --scene vn >/dev/null || exit 1
mkdir -p "$frames"; cp "$state/rows/row-01.png" "$frames/00000.png"
plog=$out/c-pipeline.jsonl
olog=$out/c-overlay.jsonl
"$bin/iwannaread" run --capture "card:frames:$frames" --translator echo --tm off --log "$plog" --overlay-log "$olog" \
  >"$out/c-app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
wait_until 200 test "$(status | jq -c '.external')" = "[1920.0,1080.0]"
wait_until 100 test "$(last_area "$plog")" = "[0,0,1920,1080]"
check c_mirror_of_the_whole_frame test "$(last_area "$plog")" = "[0,0,1920,1080]"
mine="[100,780,1720,280]"
ctl area 100 780 1720 280 copy >/dev/null
wait_until 50 test "$(last_area "$plog")" = "$mine"
check c_pipeline_reads_my_area test "$(last_area "$plog")" = "$mine"
sleep 1.5; park
shot 10-mirror-my-area.png
panel0=$(status | jq -c .panel | r4)

cancel_check() { # cancel_check <how> <shot>
  ctl select >/dev/null
  wait_until 50 test "$(status | jq -r .picking)" = true
  sleep 0.6
  check "c1_${1}_picking_shows_the_whole_frame" test "$(status | jq -c .area | r4)" = "[0,0,1920,1080]"
  wait_until 50 test "$(last_area "$plog")" = "[0,0,1920,1080]"
  park
  [ "$1" = escape ] && shot 11-picking-whole-frame.png
  if [ "$1" = escape ]; then press_escape
  else
    p=$(status | jq -r '.panel | [(.x + .width / 2), (.y + .height / 2)] | map(floor) | @tsv')
    read -r px py <<<"$p"; rclick "$px" "$py"
  fi
  wait_until 50 test "$(status | jq -r .picking)" = false
  sleep 0.6
  s=$(status)
  check "c1_${1}_cancel_restores_my_area" test "$(jq -c .area <<<"$s" | r4)" = "$mine"
  check "c1_${1}_cancel_keeps_the_copy" test "$(jq -r .display <<<"$s")" = copy
  check "c1_${1}_cancel_restores_the_mirror_panel" test "$(jq -c .panel <<<"$s" | r4)" = "$panel0"
  wait_until 50 test "$(last_area "$plog")" = "$mine"
  check "c1_${1}_pipeline_reads_my_area_again" test "$(last_area "$plog")" = "$mine"
  park
  shot "$2"
}
cancel_check escape 12-escape-restores-my-area.png
cancel_check rightclick 13-right-click-restores-my-area.png

# 2. "Translate into": German, saved, and the pipeline restarts with it
starts0=$(countlog "$plog" start)
ctl setting language de >/dev/null
wait_until 100 gt countlog "$plog" start "$starts0"
check c2_translating_restarts gt countlog "$plog" start "$starts0"
check c2_saved_target_is_german grep -q '^target_language = "de"' "$cfg"
check c2_restart_translates_into_german grep -Eq 'translating.*target_language.*=.*de' "$out/c-app.stderr"
cp "$cfg" "$out/c-config.toml"
stop_app

e2e_finish
