#!/usr/bin/env bash
# End-to-end test: the mirror can always be closed. The overlay never has the
# keyboard (it stays click-through over a game), so Alt+F4 and Escape cannot
# reach it; on the real-card PC a mirror filling the screen left no visible way out.
# Run inside `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/close.sh <display-number> <out-dir>      (headless sway)
#
# Checks: the mirror shows a close mark at its top-right corner, which takes
# clicks while the rest stays click-through; a real click on it ends the app.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
e2e_start

"$bin/iwannaread" overlay --log "$out/overlay.jsonl" >"$out/overlay.stderr" 2>&1 &
app=$!
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1
ctl external 1920 1080 >/dev/null
ctl area 0 0 1920 1080 copy >/dev/null
sleep 1
s=$(status)
cb=$(jq -c .close_button <<<"$s")
check mirror_has_a_close_mark test "$cb" != null
panel=$(jq -c .panel <<<"$s")
check close_mark_in_the_top_right_corner test "$(jq -n --argjson c "$cb" --argjson p "$panel" \
  '$c.x + $c.width <= $p.x + $p.width and $c.x > $p.x + $p.width - 60 and $c.y >= $p.y and $c.y < $p.y + 30')" = true
check close_mark_takes_clicks test "$(jq '[.input_region[]] | length' <<<"$s")" -eq 2
shot 01-mirror-with-close-mark.png

# A double click on the grip fills the screen, and another brings the mirror
# back, as a window's title bar maximizes it; it stays in Reading.
dbl() { nudge "$1" "$2"; down; up; down; up; sleep 0.5; }
gx=$(jq '.x + .width / 2 | floor' <<<"$panel"); gy=$(jq '.y + 10 | floor' <<<"$panel")
dbl "$gx" "$gy"
s=$(status)
check double_click_on_grip_fills_the_screen test "$(jq -r '.filled' <<<"$s")" = true
# The whole 1280x800 monitor, as maximized: the 16:9 frame spans its width,
# centred, with no margin.
check filled_mirror_spans_the_whole_monitor \
  test "$(jq -c '.panel | [.x, .width, .y + .height / 2] | map(round)' <<<"$s")" = "[0,1280,400]"
check still_reading_after_the_double_click test "$(jq -r '.mode' <<<"$s")" = reading
shot 01b-filled-by-double-click.png
filled=$(jq -c .panel <<<"$s")
dbl "$(jq '.x + .width / 2 | floor' <<<"$filled")" "$(jq '.y + 10 | floor' <<<"$filled")"
s=$(status)
check another_double_click_brings_it_back test "$(jq -r '.filled' <<<"$s")" = false
check back_where_it_was test "$(jq -c '.panel | map_values(round)' <<<"$s")" = "$(jq -c 'map_values(round)' <<<"$panel")"
# The close mark moved with the panel.
cb=$(jq -c .close_button <<<"$s")

# A short label from a one-line original stays on one line, its box widened
# along the line but not over the next text: a backlog screen's "観客C" (frame
# pixels as read) became "Audience / C" in a box three kanji wide.
ctl json '{"cmd":"blocks","generation":1,"blocks":[
  {"rect":{"x":457,"y":400,"width":126,"height":56},"source":"観客C","text":"Audience C",
   "fill":[0.85,0.85,0.85,1],"color":[0.1,0.1,0.1,1],"uniform":true,
   "room":{"x":457,"y":377,"width":126,"height":79},"line_height":45},
  {"rect":{"x":900,"y":400,"width":300,"height":56},"source":"次の言葉","text":"Next words",
   "line_height":45}]}' >/dev/null
sleep 0.5
s=$(status)
label=$(jq -c '.blocks[] | select(.text == "Audience C")' <<<"$s")
next=$(jq -c '.blocks[] | select(.text == "Next words")' <<<"$s")
echo "label $label"
check short_label_keeps_one_line test "$(jq '.rect.height < 2 * .text_size + 12 and .text_size >= 0.75 * .line_height' <<<"$label")" = true
check short_label_widened_along_its_line test "$(jq '.rect.width > .original.width' <<<"$label")" = true
check widened_label_stops_before_the_next_text \
  test "$(jq -n --argjson a "$label" --argjson b "$next" '$a.rect.x + $a.rect.width <= $b.original.x')" = true
shot 01c-short-label-on-one-line.png

# A name on a textured plate (a game's story screen, frame pixels as read): the
# translation is centred on the plate, not where the original glyphs were.
ctl json '{"cmd":"blocks","generation":2,"blocks":[
  {"rect":{"x":391,"y":670,"width":236,"height":73},"source":"霧島蒼真","text":"Soma Kirishima",
   "fill":[0.91,0.91,0.91,1],"color":[0.02,0.02,0.02,1],"align":"center",
   "room":{"x":255,"y":668,"width":485,"height":77},"line_height":47}]}' >/dev/null
sleep 0.5
s=$(status)
name=$(jq -c '.blocks[0]' <<<"$s")
echo "name $name"
# The plate's centre where the panel draws it (frame 1920 wide in the view).
read -r vx vw < <(jq -r '.panel as $p | [$p.x, $p.width] | @tsv' <<<"$s")
check name_centred_on_its_plate test "$(jq --argjson vx "$vx" --argjson vw "$vw" \
  '((.rect.x + .rect.width / 2) - ($vx + (255 + 485 / 2) * $vw / 1920)) | fabs < 3' <<<"$name")" = true
check name_on_one_line_at_its_size test "$(jq '.rect.height < 2 * .text_size + 12 and .text_size >= 0.75 * .line_height' <<<"$name")" = true
check name_inside_its_plate test "$(jq --argjson vx "$vx" --argjson vw "$vw" \
  '.rect.x >= $vx + 255 * $vw / 1920 - 0.5 and .rect.x + .rect.width <= $vx + 740 * $vw / 1920 + 0.5' <<<"$name")" = true
# A longer name on the same plate shrinks to stay inside it.
ctl json '{"cmd":"blocks","generation":3,"blocks":[
  {"rect":{"x":391,"y":670,"width":236,"height":73},"source":"観客A","text":"Audience member A, the loud one",
   "fill":[0.91,0.91,0.91,1],"color":[0.02,0.02,0.02,1],"align":"center",
   "room":{"x":255,"y":668,"width":485,"height":77},"line_height":47}]}' >/dev/null
sleep 0.5
long=$(jq -c '.blocks[0]' <<<"$(status)")
echo "long $long"
check longer_name_stays_inside_its_plate test "$(jq --argjson vx "$vx" --argjson vw "$vw" \
  '.rect.x >= $vx + 255 * $vw / 1920 - 0.5 and .rect.x + .rect.width <= $vx + 740 * $vw / 1920 + 0.5' <<<"$long")" = true
shot 01d-name-centred-on-its-plate.png
# The same area again keeps its blocks: the pipeline reads the same region
# and sends nothing new (the real-card PC: the mirror stayed empty until the text
# changed).
ctl area 0 0 1920 1080 copy >/dev/null
sleep 0.4
check same_area_keeps_its_blocks test "$(jq '.blocks | length' <<<"$(status)")" -eq 1
ctl json '{"cmd":"blocks","generation":4,"blocks":[]}' >/dev/null

# From the subtitle bar back to the mirror: a card's picture is not on this
# screen, so "Over source" is its mirror (the user found no way back).
mirror=$(jq -c '.panel | map_values(round)' <<<"$(status)")
ctl display subtitle >/dev/null; sleep 0.5
check subtitle_bar_shown test "$(jq -r .display <<<"$(status)")" = subtitle
ctl arrange >/dev/null; sleep 0.5
shot 01e-subtitle-toolbar-with-over-source.png
ctl over-source >/dev/null; sleep 0.5
s=$(status)
check over_source_brings_back_the_mirror test "$(jq -r .display <<<"$s")" = copy
check mirror_back_where_it_was test "$(jq -c '.panel | map_values(round)' <<<"$s")" = "$mirror"
ctl read >/dev/null; sleep 0.5
cb=$(jq -c .close_button <<<"$(status)")

# A real click on the close mark ends the app.
cx=$(jq '.x + .width / 2 | floor' <<<"$cb"); cy=$(jq '.y + .height / 2 | floor' <<<"$cb")
click "$cx" "$cy"
for _ in $(seq 30); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
check click_on_close_mark_ends_the_app test "$(kill -0 "$app" 2>/dev/null && echo alive || echo gone)" = gone
check close_is_logged test "$(count "$out/overlay.jsonl" close_button)" -ge 1
check no_panic test -z "$(grep -l panicked "$out/overlay.stderr")"
shot 02-closed.png

e2e_finish
