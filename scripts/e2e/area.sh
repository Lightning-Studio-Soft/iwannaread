#!/usr/bin/env bash
# End-to-end test of area mode on one compositor: pick an area of a fullscreen
# rhythm game, show its text translated in place (same position and shape),
# and as a translated copy, on another monitor when there is one. Run inside
# `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/area.sh <cosmic|niri|kwin|sway|hyprland> <display-number> <out-dir>
#   IWR_SWAY_OUTPUTS=2 scripts/e2e/area.sh sway <display> <out-dir>   # two monitors
#
# Checks, with screenshots:
#   1. The picker opens on every output; keys still reach the game meanwhile.
#   2. Clicking a detected text box selects exactly that box.
#   3. Dragging selects a rectangle; a corner handle resizes it.
#   4. "Translate here" (a real click) makes it the area, shown in place; the
#      game still has the keyboard.
#   5. Each translated block is drawn exactly over its original (same rect),
#      the pixels there change, and pixels outside the blocks do not.
#   6. In place stays click-through and never takes the keyboard.
#   7. The grip enters Arrange; "Select again" reopens the picker; a right
#      click cancels it. The hint pill stays put while the pointer comes up
#      to it, and a real click on its Cancel closes the picker.
#   8. The translated copy opens on the other monitor (or the top-right corner
#      of a single one), keeps the area's aspect ratio, never covers the area,
#      shows the area's picture, and can be dragged.
#   9. Back to the subtitle bar, on the game's monitor.
set -uo pipefail

comp=${1:?compositor}; disp=${2:?display}; out=${3:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
two=0
if [ "$comp" = sway ] && [ "${IWR_SWAY_OUTPUTS:-1}" = 2 ]; then two=1; fi
# The phone view (section 11) listens on this PC only, on a free port.
export IWR_PHONE_BIND=127.0.0.1:0
if [ $two = 1 ]; then e2e_start 3200 1080; else e2e_start; fi

rmse() { # rmse <a.png> <b.png> X Y W H -> normalised RMSE (0..1) of that region
  local r
  r=$(magick compare -metric RMSE \
        <(magick "$1" -crop "$5x$6+$3+$4" +repage png:-) \
        <(magick "$2" -crop "$5x$6+$3+$4" +repage png:-) null: 2>&1)
  sed -E 's/.*\(([0-9.e+-]+)\).*/\1/' <<<"$r"
}

# --- the game: a fullscreen rhythm game with text all over the screen. With
# two monitors it goes on the first (sway focuses the newest output), so its
# window coordinates are global coordinates.
[ $two = 1 ] && swaymsg focus output HEADLESS-1 >/dev/null
"$bin/iwr-stimulus" --scene rhythm --fullscreen --log "$out/game.jsonl" --title "Stimulus rhythm" \
  >"$out/game.stderr" 2>&1 &
wait_for_event "$out/game.jsonl" blocks 100
sleep 1.5
click 640 200   # the game owns keyboard focus
blocks=$(grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c .blocks)
echo "$blocks" | jq . >"$out/game-blocks.json"
shot 00-game-only.png

"$bin/iwannaread" overlay --log "$out/overlay.jsonl" >"$out/overlay.stderr" 2>&1 &
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1.5
s=$(status)
outputs=$(jq '.outputs | length' <<<"$s")
echo "outputs: $outputs"
[ $two = 1 ] && check two_outputs_reported test "$outputs" = 2

# 1. the picker, on every output, without the keyboard
ctl select >/dev/null
for _ in $(seq 50); do [ "$(count "$out/overlay.jsonl" picker_surface)" -ge "$outputs" ] && break; sleep 0.1; done
check picker_opens_on_every_output test "$(count "$out/overlay.jsonl" picker_surface)" -ge "$outputs"
check status_says_picking test "$(jq -r .picking <<<"$(status)")" = true
k0=$(count "$out/game.jsonl" key_press)
type_keys abc
check keys_reach_game_while_picking test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))
check picker_gets_no_keys test "$(jq .key_presses <<<"$(status)")" -eq 0
move 640 300; move 642 302
shot 01-picker-open.png

# 2. one-click pick of a detected box (the stimulus's lyric line)
ctl json "{\"cmd\":\"candidates\",\"rects\":$(jq -c '[.[] | {x,y,width,height}]' <<<"$blocks")}" >/dev/null
lyric=$(jq -c '.[4] | {x,y,width,height}' <<<"$blocks")
lx=$(jq '.x + .width / 2 | floor' <<<"$lyric"); ly=$(jq '.y + .height / 2 | floor' <<<"$lyric")
move "$lx" "$ly"; move $((lx + 2)) $((ly + 1))
sleep 0.3
shot 02-picker-candidates-hover.png
click "$lx" "$ly"
sleep 0.4
s=$(status)
check click_selects_detected_box test "$(jq -c '.selection | [.x,.y,.width,.height] | map(round)' <<<"$s")" \
  = "$(jq -c '[.x,.y,.width,.height] | map(round)' <<<"$lyric")"
shot 03-picker-detected-box-selected.png

# 3. drag a box around both lyric lines, then widen it with its corner handle
x0=$(jq '[.[4].x, .[5].x] | min - 12 | floor' <<<"$blocks")
y0=$(jq '.[4].y - 10 | floor' <<<"$blocks")
x1=$(jq '[.[4].x + .[4].width, .[5].x + .[5].width] | max + 12 | floor' <<<"$blocks")
y1=$(jq '.[5].y + .[5].height + 10 | floor' <<<"$blocks")
drag "$x0" "$y0" "$x1" "$y1" 8
sleep 0.4
s=$(status)
check drag_selects_rectangle test "$(jq -c '.selection | [.x,.y,.width,.height] | map(round)' <<<"$s")" \
  = "[$x0,$y0,$((x1 - x0)),$((y1 - y0))]"
drag "$x1" "$y1" $((x1 + 10)) $((y1 + 6)) 3
sleep 0.4
s=$(status)
check corner_handle_resizes_selection test "$(jq -c '.selection | [.width,.height] | map(round)' <<<"$s")" \
  = "[$((x1 - x0 + 10)),$((y1 - y0 + 6))]"
shot 04-picker-selected-with-actions.png
sel=$(jq -c .selection <<<"$s")

# 4. "Translate here": the first button of the action bar, clicked for real
bx=$(jq '.picker_bar.x + 40 | floor' <<<"$s"); by=$(jq '.picker_bar.y + 23 | floor' <<<"$s")
click "$bx" "$by"
sleep 0.8
s=$(status)
check translate_here_shows_in_place test "$(jq -r .display <<<"$s")" = in_place
check picker_closed test "$(jq -r .picking <<<"$s")" = false
check area_is_the_selection test "$(jq -c .area <<<"$s")" = "$sel"
# The game still has the keyboard, with no click on it.
k0=$(count "$out/game.jsonl" key_press)
type_keys pq
check keys_reach_game_after_picking test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 2))

# 5. translated blocks drawn exactly over their originals
tr=("Shoot through the night with bullets of words" "Grab the mic and we are free")
json='{"cmd":"blocks","generation":1,"blocks":['
for i in 4 5; do
  [ $i = 5 ] && json+=','
  json+="{\"rect\":$(jq -c ".[$i] | {x,y,width,height}" <<<"$blocks"),\"text\":\"${tr[$((i - 4))]}\""
  json+=",\"fill\":[0.06,0.04,0.12,1],\"color\":[1,1,1,1],\"align\":\"center\"}"
done
json+=']}'
ctl json "$json" >/dev/null
sleep 0.6
move 5 5
s=$(status)
check two_blocks_drawn test "$(jq '.blocks | length' <<<"$s")" = 2
check blocks_keep_original_rects test \
  "$(jq -c '[.blocks[].rect | [.x,.y,.width,.height] | map(round)]' <<<"$s")" \
  = "$(jq -c '[.[4], .[5]] | map([.x,.y,.width,.height] | map(round))' <<<"$blocks")"
check translations_fit_their_boxes test "$(jq '[.blocks[].fits] | all' <<<"$s")" = true
shot 05-in-place.png
bx4=$(jq '.[4] | [.x,.y,.width,.height] | map(floor) | @sh' -r <<<"$blocks")
# shellcheck disable=SC2086
changed=$(rmse "$out/00-game-only.png" "$out/05-in-place.png" $bx4)
# The score (outside the area) must be untouched.
bx1=$(jq '.[1] | [.x,.y,.width,.height] | map(floor) | @sh' -r <<<"$blocks")
# shellcheck disable=SC2086
same=$(rmse "$out/00-game-only.png" "$out/05-in-place.png" $bx1)
echo "rmse lyric=$changed score=$same"
check block_pixels_replaced awk "BEGIN{exit !($changed > 0.05)}"
check pixels_outside_blocks_unchanged awk "BEGIN{exit !($same < 0.01)}"

# 5b. Each block gets a blur of what it covers, so the original is a smear
# under the tint, never a second text: the compositor's own blur where it has
# one (COSMIC, niri), exactly under the blocks, else ours of the game's picture.
ctl frame "$out/00-game-only.png" 0 0 "$(jq '.outputs[0][1].width' <<<"$s")" "$(jq '.outputs[0][1].height' <<<"$s")" >/dev/null
sleep 0.5
s=$(status)
if [ "$(jq -r .blur <<<"$s")" = compositor ]; then
  # The region is a few strips per block (rounded corners): together they span
  # each block, none lies outside, and our own blur is not drawn as well.
  check blur_under_each_block test "$(jq '.blur_region as $strips | (.backdrops | length) == 0 and
    ([.blocks[].rect as $b | [$strips[] | select(.y >= $b.y - 0.5 and .y + .height <= $b.y + $b.height + 0.5
        and .x >= $b.x - 0.5 and .x + .width <= $b.x + $b.width + 0.5)]
      | {n: length, ok: (length > 0 and ([(map(.x) | min) - $b.x, (map(.y) | min) - $b.y,
          (map(.x + .width) | max) - $b.x - $b.width, (map(.y + .height) | max) - $b.y - $b.height]
          | map(fabs < 1) | all))}]
      | (map(.n) | add) == ($strips | length) and (map(.ok) | all))' <<<"$s")" = true
else
  check blur_under_each_block test "$(jq -c '[.backdrops[] | [.x,.y,.width,.height] | map(round)] == [.blocks[].rect | [.x,.y,.width,.height] | map(round)]' <<<"$s")" = true
fi
move 5 5
shot 05b-in-place-blurred.png

# 6. in place is click-through and keyboard-free
g0=$(count "$out/game.jsonl" pointer_press); p0=$(jq .pointer_presses <<<"$s")
click "$lx" "$ly"
sleep 0.5
check in_place_click_reaches_game test "$(count "$out/game.jsonl" pointer_press)" -eq $((g0 + 1))
check in_place_click_not_seen_by_overlay test "$(jq .pointer_presses <<<"$(status)")" -eq "$p0"
k0=$(count "$out/game.jsonl" key_press)
type_keys xyz
check keys_reach_game_in_place test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))

# 7. grip -> Arrange; "Select again" reopens the picker; right click cancels
gx=$(jq '.area.x + .area.width / 2 | floor' <<<"$s"); gy=$(jq '.area.y + 10 | floor' <<<"$s")
click "$gx" "$gy"
sleep 0.6
s=$(status)
check grip_enters_arrange_in_place test "$(jq -r .mode <<<"$s")" = arrange
move 900 300
shot 06-in-place-arrange.png
# Arrange ends by itself after 6 s without input, and on a slow machine the
# screenshot takes longer than that: enter it again for the button.
if [ "$(jq -r .mode <<<"$(status)")" != arrange ]; then ctl arrange >/dev/null; sleep 0.5; fi
s=$(status)
tx=$(jq '.toolbar.x + 40 | floor' <<<"$s"); ty=$(jq '.toolbar.y + 22 | floor' <<<"$s")
click "$tx" "$ty"
sleep 0.8
check select_again_reopens_picker test "$(jq -r .picking <<<"$(status)")" = true
rclick 600 300
sleep 0.6
s=$(status)
check right_click_cancels_picker test "$(jq -r .picking <<<"$s")" = false
check cancel_keeps_area test "$(jq -c .area <<<"$s")" = "$sel"

# 7b. The hint's Cancel can be reached. On the real-card PC the pill moved to the other
# edge whenever the pointer came near the top, so Cancel was never under it.
# Now it stays while the pointer comes up to it, and a real click closes the
# picker. (The pill's buttons sit at its right end, Cancel last.)
ctl select >/dev/null
sleep 0.8
hint=$(jq -c '.picker_hints | min_by(.x)' <<<"$(status)")
check picker_reports_its_hint test "$hint" != null
cx=$(jq '.x + .width - 48 | floor' <<<"$hint"); cy=$(jq '.y + 28 | floor' <<<"$hint")
for y in 400 250 130 80 "$cy"; do move "$cx" "$y"; done
sleep 0.3
check hint_stays_while_the_pointer_comes test \
  "$(jq -c '.picker_hints | min_by(.x) | map_values(round)' <<<"$(status)")" = "$(jq -c 'map_values(round)' <<<"$hint")"
shot 07b-pointer-on-the-hint-cancel.png
click "$cx" "$cy"
sleep 0.6
check hint_cancel_closes_the_picker test "$(jq -r .picking <<<"$(status)")" = false

# 8. the translated copy
ctl display copy >/dev/null
sleep 1.0
read -r ax ay aw ah < <(jq -r '.area | [.x,.y,.width,.height] | map(floor) | @tsv' <<<"$s")
magick "$out/00-game-only.png" -crop "${aw}x${ah}+${ax}+${ay}" +repage "$out/area-picture.png"
ctl frame "$out/area-picture.png" >/dev/null
sleep 0.6
s=$(status)
check copy_display test "$(jq -r .display <<<"$s")" = copy
check copy_keeps_area_aspect awk "BEGIN{exit !(($(jq '.panel.width / .panel.height' <<<"$s")) - ($aw / $ah) < 0.02 && ($aw / $ah) - ($(jq '.panel.width / .panel.height' <<<"$s")) < 0.02)}"
check copy_never_covers_area test "$(jq '(.panel.x >= .area.x + .area.width) or (.panel.x + .panel.width <= .area.x)
  or (.panel.y >= .area.y + .area.height) or (.panel.y + .panel.height <= .area.y)' <<<"$s")" = true
check copy_has_area_picture test "$(jq -c '.frame | [.width, .height] | map(round)' <<<"$s")" = "[$aw,$ah]"
check copy_draws_both_blocks test "$(jq '.blocks | length' <<<"$s")" = 2
check copy_blocks_inside_panel test "$(jq '[.blocks[].rect as $r | .panel as $p
  | ($r.x >= $p.x - 0.5 and $r.y >= $p.y - 0.5 and $r.x + $r.width <= $p.x + $p.width + 0.5)] | all' <<<"$s")" = true
if [ $two = 1 ]; then
  check copy_opens_on_other_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-2
else
  check copy_opens_inside_the_monitor test "$(jq '.outputs[0][1] as $o | .panel.x >= $o.x and .panel.y >= $o.y and .panel.x + .panel.width <= $o.x + $o.width and .panel.y + .panel.height <= $o.y + $o.height' <<<"$s")" = true
fi
move 5 5
shot 07-translated-copy.png
# Drag the copy by its grip: Arrange, then move it.
cx=$(jq '.panel.x + .panel.width / 2 | floor' <<<"$s"); cy=$(jq '.panel.y + 10 | floor' <<<"$s")
click "$cx" "$cy"
sleep 0.5
check grip_enters_arrange_on_copy test "$(jq -r .mode <<<"$(status)")" = arrange
px0=$(jq .panel.x <<<"$s"); py0=$(jq .panel.y <<<"$s")
drag "$cx" $((cy + 30)) $((cx - 60)) $((cy + 130)) 6
sleep 0.5
s=$(status)
check copy_drag_moves_panel test "$(jq "(.panel.x - ($px0) + 60 | fabs) < 12 and (.panel.y - ($py0) - 100 | fabs) < 12" <<<"$s")" = true
shot 08-translated-copy-moved.png
if [ $two = 1 ]; then
  # Unplug the copy's monitor: it moves to the remaining one and fits there.
  swaymsg output HEADLESS-2 disable >/dev/null
  sleep 1.5
  s=$(status)
  check unplug_moves_copy_to_remaining_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-1
  check copy_fits_remaining_monitor test "$(jq '.panel.x >= 0 and .panel.y >= 0
    and .panel.x + .panel.width <= 1280 and .panel.y + .panel.height <= 800' <<<"$s")" = true
  shot 08a-monitor-unplugged.png
  swaymsg output HEADLESS-2 enable >/dev/null
  sleep 1.5
  ctl display copy >/dev/null
  sleep 1.0
  s=$(status)
  check copy_reopens_on_replugged_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-2
  # Drag the copy across to the game's monitor: the surface follows it. Arrange
  # again first: it ends after 6 s without pointer activity, and under load the
  # unplug and replug take longer than that.
  ctl arrange >/dev/null
  sleep 0.4
  cx=$(jq '.panel.x + .panel.width / 2 | floor' <<<"$s"); cy=$(jq '.panel.y + 40 | floor' <<<"$s")
  drag "$cx" "$cy" $((cx - 1500)) "$cy" 10
  sleep 1.0
  s=$(status)
  check drag_hands_copy_to_other_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-1
  check handed_off_copy_is_on_that_monitor test "$(jq '.panel.x >= 0 and .panel.x + .panel.width <= 1280' <<<"$s")" = true
  check one_overlay_surface_after_handoff test "$(count "$out/overlay.jsonl" handoff)" -ge 1
  shot 08b-copy-dragged-to-game-monitor.png
fi

# 9. back to the subtitle bar, on the game's monitor
ctl display subtitle >/dev/null
sleep 1.0
s=$(status)
check subtitle_display test "$(jq -r .display <<<"$s")" = subtitle
if [ $two = 1 ]; then
  check subtitle_back_on_game_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-1
fi
shot 09-back-to-subtitle.png

# 10. The game's window on the second monitor. On the live two-monitor COSMIC
# the bar stayed on the first monitor, and once it covered the game's
# dialogue box (on the second) it vanished: the surface never followed.
if [ $two = 1 ]; then
  ctl game-rect 1280 0 1920 1080 >/dev/null
  sleep 1.0
  s=$(status)
  check bar_follows_game_to_second_monitor test "$(jq -r .output <<<"$s")" = HEADLESS-2
  check bar_inside_the_games_monitor test "$(jq '.panel.x >= 1280 and .panel.x + .panel.width <= 3200' <<<"$s")" = true
  ctl source-rect 1380 800 1720 240 >/dev/null
  ctl anchor cover >/dev/null
  sleep 1.0
  s=$(status)
  check cover_on_second_monitor_keeps_the_surface_there test "$(jq -r .output <<<"$s")" = HEADLESS-2
  check cover_panel_is_the_source_rect test "$(jq -c '.panel | [.x,.y,.width,.height] | map(round)' <<<"$s")" = "[1380,800,1720,240]"
  shot 10-cover-on-second-monitor.png
  ctl anchor stay >/dev/null
  ctl game-rect 0 0 1280 800 >/dev/null
fi

# 11. An external source (a console through a capture card): its picture is
# not on this screen, so the area is in frame pixels and the translated copy
# is a mirror of the whole frame on the overlay's monitor. The game's own
# screenshot plays the captured frame here.
magick "$out/00-game-only.png" -crop 1280x800+0+0 +repage "$out/external-frame.png"
# The phone view is on, so the phone beside the TV gets what the mirror shows.
ctl setting phone on >/dev/null
ctl external 1280 800 >/dev/null
ctl area 0 0 1280 800 in-place >/dev/null
sleep 0.6
ctl frame "$out/external-frame.png" 0 0 1280 800 >/dev/null
ctl json "$json" >/dev/null
sleep 0.8
s=$(status)
check external_mode_reported test "$(jq -c '.external | map(round)' <<<"$s")" = "[1280,800]"
check external_in_place_is_the_mirror test "$(jq -r .display <<<"$s")" = copy
# The 16:10 frame fitted into 80% of the overlay's monitor, centred (by height
# on the 16:9 second monitor).
check mirror_fits_its_monitor test "$(jq -c '.output as $o | (.outputs[] | select(.[0] == $o) | .[1]) as $m
  | ([$m.width * 0.8, $m.height * 0.8 * 1.6] | min) as $w
  | [.panel.x - $m.x - ($m.width - $w) / 2, .panel.width - $w, .panel.width / .panel.height * 10]
  | map(round)' <<<"$s")" = "[0,0,16]"
check mirror_blocks_inside_the_mirror test "$(jq '.panel as $p | [.blocks[].rect | .x >= $p.x - 0.5 and .y >= $p.y - 0.5
  and .x + .width <= $p.x + $p.width + 0.5 and .y + .height <= $p.y + $p.height + 0.5] | (length == 2 and all)' <<<"$s")" = true
ctl game-rect 300 200 640 400 >/dev/null
check game_rect_ignored_for_an_external_source test "$(jq -c '.panel | [.x,.y] | map(round)' <<<"$(status)")" = "$(jq -c '.panel | [.x,.y] | map(round)' <<<"$s")"
move 5 5
shot 11-external-mirror.png
# The phone view, opened as a phone would (headless Chromium): the mirror's
# translated blocks, from the overlay's own server.
url=$(jq -r '.phone_url // ""' <<<"$s")
check phone_view_runs_on_this_pc_only test "${url#http://127.0.0.1:}" != "$url"
check phone_page_needs_the_token test "$(curl -s -o /dev/null -w '%{http_code}' "${url%%\?*}")" = 403
check phone_page_opens_with_the_token test "$(curl -s -o /dev/null -w '%{http_code}' "$url")" = 200
# Chromium dumps the page after 4 s of virtual time, and on a busy machine the
# WebSocket is still connecting by then: such a page is opened again.
for _ in 1 2 3; do
  "$(dirname "$0")/phone-shot.sh" "$url" "$out/11d-phone-view" || true
  grep -q 'data-conn="connecting"' "$out/11d-phone-view.html" || break
done
check phone_shows_the_mirror_translations test "$(for t in "${tr[@]}"; do
  grep -qF "$t" "$out/11d-phone-view.html" && echo y; done | wc -l)" = "${#tr[@]}"
# Picking on the mirror: the detector's boxes (frame pixels) appear where the
# mirror shows them; a click on the first lyric line and "Translate here"
# make that line, in frame pixels, the area.
ctl json "{\"cmd\":\"candidates\",\"rects\":$(jq -c '[.[4], .[5]] | map({x,y,width,height})' <<<"$blocks")}" >/dev/null
ctl select >/dev/null
sleep 1.0
s=$(status)
check mirror_picker_opens test "$(jq -r .picking <<<"$s")" = true
read -r lx ly < <(jq -r --argjson b "$(jq -c '.[4]' <<<"$blocks")" \
  '.panel as $p | [($p.x + ($b.x + $b.width / 2) * $p.width / 1280), ($p.y + ($b.y + $b.height / 2) * $p.height / 800)] | map(floor) | @tsv' <<<"$s")
nudge "$lx" "$ly"; sleep 0.3
shot 11b-picking-on-the-mirror.png
click "$lx" "$ly"
sleep 0.5
s=$(status)
bx=$(jq '.picker_bar.x + 40 | floor' <<<"$s"); by=$(jq '.picker_bar.y + 23 | floor' <<<"$s")
click "$bx" "$by"
sleep 0.8
s=$(status)
check mirror_pick_sets_the_frame_area test "$(jq -c '.area | [.x,.y,.width,.height] | map(round)' <<<"$s")" \
  = "$(jq -c '.[4] | [.x,.y,.width,.height] | map(round)' <<<"$blocks")"
check mirror_pick_keeps_external_and_the_mirror test "$(jq -r '(.external != null | tostring) + " " + .display' <<<"$s")" = "true copy"
move 5 5
shot 11c-mirror-of-the-picked-line.png
# Over the mirror the console's picture is not on this screen, so the picker
# takes the keyboard: Esc cancels it, and the keyboard goes back. The game gets
# the keyboard first (a click through the mirror, or on its own monitor):
# sway's focus follows the mouse, and picking on the other monitor gave it to
# that monitor's empty workspace.
click 600 400
ctl select >/dev/null
sleep 1.0
check mirror_picker_reopens test "$(jq -r .picking <<<"$(status)")" = true
move 600 400
shot 11e-mirror-picker-says-esc.png
press_escape
check escape_cancels_the_mirror_picker test "$(jq -r .picking <<<"$(status)")" = false
check escape_is_logged grep -q '"by":"escape"' "$out/overlay.jsonl"
# The game says when it has the keyboard again (software rendering on a busy
# machine can take a second to take the picker's surface down).
for _ in $(seq 50); do
  [ "$(grep '"event":"focus"' "$out/game.jsonl" | tail -n1 | jq -r .focused)" = false ] || break
  sleep 0.1
done
k0=$(count "$out/game.jsonl" key_press)
type_keys rs
check keys_return_to_the_game_after_escape test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 2))
ctl external off >/dev/null
sleep 0.6
s=$(status)
check external_off_returns_to_the_subtitle_bar test "$(jq -r '.display + " " + (.external | tostring)' <<<"$s")" = "subtitle null"
ctl setting phone off >/dev/null
# Stopping joins the server thread in the background (up to about 2 s).
for _ in 1 2 3 4 5 6; do
  code=$(curl -s -o /dev/null -w '%{http_code}' "$url" || true)
  [ "$code" = 000 ] && break; sleep 0.5
done
check phone_view_off_stops_serving test "$(jq -r '.phone_url // "none"' <<<"$(status)") $code" = "none 000"

e2e_finish "\"outputs\":$outputs"
