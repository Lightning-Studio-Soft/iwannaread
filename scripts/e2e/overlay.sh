#!/usr/bin/env bash
# End-to-end overlay test (L2/L3) on one compositor. Run inside `nix develop`
# after `cargo build --workspace`.
#
#   scripts/e2e/overlay.sh <cosmic|niri|kwin|sway|hyprland> <display-number> <out-dir>
#
# Starts an isolated compositor, a fullscreen fake visual novel (iwr-stimulus)
# and the overlay, then drives real input and checks, with evidence:
#   1. Reading mode: the overlay is visible above the fullscreen game, and only
#      the grip pill takes input.
#   2. Reading mode: a click on the panel reaches the game, not the overlay.
#   3. Keys typed while the overlay is up reach the game (focus never moved).
#   4. Clicking the grip enters Arrange; the whole surface then takes input.
#   5. Arrange mode: the panel takes clicks; the game does not get them.
#   6. Dragging moves the panel; dragging a corner handle resizes it.
#   7. Keys still reach the game while arranging.
#   8. A click outside the panel leaves Arrange; so do 6 s without activity.
#   9. Streaming: a line's deltas append, and the panel says when it is complete;
#      the bar hugs its text and gets a blurred backdrop (compositor or frame).
#  10. Non-drag placement: the 3x3 grid, "over source" and nudges.
#  11. Cover: the panel can sit exactly on the game's dialogue box, and the
#      original text under it is smeared by blur, never shown through.
#  12. Back in Reading mode, clicks reach the game again.
#  13. The settings window opens (a normal window; it may take focus).
#  14. An area pushed back onto the screen by an output change keeps its place
#      in the game's window (sway only).
# Writes screenshots, both apps' input logs and results.json to <out-dir>.
set -uo pipefail

comp=${1:?compositor}; disp=${2:?display}; out=${3:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
e2e_start

# --- the game
"$bin/iwr-stimulus" --fullscreen --log "$out/game.jsonl" --title "Stimulus VN" \
  >"$out/game.stderr" 2>&1 &
for _ in $(seq 100); do grep -q resized "$out/game.jsonl" 2>/dev/null && break; sleep 0.1; done
sleep 1
game_w=$(grep resized "$out/game.jsonl" | tail -n1 | jq -r .width)
game_h=$(grep resized "$out/game.jsonl" | tail -n1 | jq -r .height)
echo "game size: ${game_w}x${game_h}"
# Click once so the game owns keyboard focus (compositors focus on click), then
# move away so the hover state is neutral.
click 640 200
move 5 795
shot 00-game-only.png

# --- the overlay: a subtitle bar that wraps at 760 px, above the dialogue box.
# The bar hugs its text, so read its real rect back from the status.
"$bin/iwannaread" overlay --panel "260,330,760,150" --log "$out/overlay.jsonl" \
  >"$out/overlay.stderr" 2>&1 &
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
# The pipeline always tells the overlay where the game's text is (here, the
# dialogue box at 5%..95% x 70%..95%), so toolbars and the bar keep off it.
cx=$(awk "BEGIN{printf \"%d\", $game_w*0.05}"); cy=$(awk "BEGIN{printf \"%d\", $game_h*0.70}")
cw=$(awk "BEGIN{printf \"%d\", $game_w*0.90}"); ch=$(awk "BEGIN{printf \"%d\", $game_h*0.25}")
ctl source-rect "$cx" "$cy" "$cw" "$ch" >/dev/null
sleep 1.5

s=$(status)
read -r px py pw ph < <(jq -r '.panel | [.x, .y, .width, .height] | map(floor) | @tsv' <<<"$s")
echo "panel: $px,$py ${pw}x$ph"
check backend_is_layer_shell test "$(jq -r .backend <<<"$s")" = wayland-layer-shell
check starts_in_reading_mode test "$(jq -r .mode <<<"$s")" = reading
check panel_hugs_within_wrap_width test "$pw" -le 760
check reading_input_region_is_only_the_grip \
  test "$(jq -c '[.input_region[] | [.x, .y, .width, .height] | map(floor)]' <<<"$s")" \
  = "$(jq -c '.panel | [[.x + (.width - 24) / 2, .y, 24, 24] | map(floor)]' <<<"$s")"
shot 01-reading-overlay-above-fullscreen-game.png

# Pixel probes on the screenshot: the game must show through the overlay's
# transparent area (a non-transparent overlay paints it black), and the panel's
# backplate must be visibly darker than the game right next to it.
shot01=$out/01-reading-overlay-above-fullscreen-game.png
bg=$(luma "$shot01" 40 300)
inside=$(luma "$shot01" $((px + pw - 12)) $((py + ph - 12)))
beside=$(luma "$shot01" $((px + pw + 12)) $((py + ph - 12)))
echo "luma: game=$bg panel=$inside beside-panel=$beside"
check game_visible_through_overlay test "$bg" -gt 60
check panel_backplate_drawn test $((beside - inside)) -gt 25

# 2. click-through
g0=$(count "$out/game.jsonl" pointer_press)
click $((px + pw / 2)) $((py + ph / 2))
sleep 0.5
g1=$(count "$out/game.jsonl" pointer_press)
s=$(status)
check reading_click_reaches_game test "$g1" -eq $((g0 + 1))
check reading_click_not_seen_by_overlay test "$(jq .pointer_presses <<<"$s")" -eq 0

# 3. keyboard focus stays with the game
k0=$(count "$out/game.jsonl" key_press)
type_keys abc
k1=$(count "$out/game.jsonl" key_press)
s=$(status)
check keys_reach_game_while_reading test "$k1" -ge $((k0 + 3))
check overlay_gets_no_keys_while_reading test "$(jq .key_presses <<<"$s")" -eq 0

# 4. the grip pill enters Arrange
g0=$(count "$out/game.jsonl" pointer_press)
click $((px + pw / 2)) $((py + 10))
sleep 0.6
s=$(status)
check grip_click_enters_arrange test "$(jq -r .mode <<<"$s")" = arrange
check grip_click_not_seen_by_game test "$(count "$out/game.jsonl" pointer_press)" -eq "$g0"
check arrange_input_region_is_the_whole_surface \
  test "$(jq -c '[.input_region[] | .width] == [.surface.width]' <<<"$s")" = true
move $((px + pw / 2)) $((py + ph + 200))
shot 02-arrange-mode-chrome.png

# 5. Arrange mode takes clicks on the panel
p0=$(jq .pointer_presses <<<"$s")
click $((px + pw / 2)) $((py + ph / 2))
sleep 0.5
s=$(status)
check arrange_click_taken_by_overlay test "$(jq .pointer_presses <<<"$s")" -eq $((p0 + 1))
check arrange_click_not_seen_by_game test "$(count "$out/game.jsonl" pointer_press)" -eq "$g0"

# 6. drag the panel by (+180, +120) in small steps, then widen it by 100 px
sx=$((px + pw / 2)); sy=$((py + ph / 2))
drag "$sx" "$sy" $((sx + 180)) $((sy + 120))
sleep 0.5
s=$(status)
nx=$(jq .panel.x <<<"$s"); ny=$(jq .panel.y <<<"$s")
echo "panel after drag: $nx,$ny (was $px,$py)"
check drag_moved_panel_x near "$nx" $((px + 180)) 10
check drag_moved_panel_y near "$ny" $((py + 120)) 10
check drag_not_seen_by_game test "$(count "$out/game.jsonl" pointer_press)" -eq "$g0"
shot 03-arrange-after-drag.png
w0=$(jq .panel.width <<<"$s")
hx=$(jq '.panel.x + .panel.width - 2 | floor' <<<"$s"); hy=$(jq '.panel.y + .panel.height - 2 | floor' <<<"$s")
drag "$hx" "$hy" $((hx - 100)) "$hy" 4
sleep 0.5
s=$(status)
# The wrap width shrinks by 100; the hugging panel is at most that wide.
check corner_handle_narrows_panel awk "BEGIN{exit !($(jq .panel.width <<<"$s") <= $w0 - 98)}"
shot 04-arrange-after-resize.png

# 7. keys still go to the game while arranging
k0=$(count "$out/game.jsonl" key_press)
type_keys xyz
k1=$(count "$out/game.jsonl" key_press)
s=$(status)
check keys_reach_game_while_arranging test "$k1" -ge $((k0 + 3))
check overlay_gets_no_keys_while_arranging test "$(jq .key_presses <<<"$s")" -eq 0

# 8. leaving Arrange: an outside click, then the idle timeout
click 30 30
sleep 0.5
check outside_click_leaves_arrange test "$(jq -r .mode <<<"$(status)")" = reading
ctl arrange >/dev/null
sleep 7
check six_idle_seconds_leave_arrange test "$(jq -r .mode <<<"$(status)")" = reading

# 9. streaming
ctl line 7 "雨がやっと止んだね。" "葵" >/dev/null
for w in "The " "rain " "has " "finally " "stopped."; do ctl delta 7 "$w" >/dev/null; done
s=$(status)
check streamed_deltas_append test "$(jq -r .text <<<"$s")" = "The rain has finally stopped."
check line_not_complete_before_done test "$(jq -r .complete <<<"$s")" = false
ctl done 7 >/dev/null
ctl delta 7 " IGNORED" >/dev/null
s=$(status)
check done_marks_complete test "$(jq -r .complete <<<"$s")" = true
check no_deltas_after_done test "$(jq -r .text <<<"$s")" = "The rain has finally stopped."
sleep 0.4
s=$(status)
check short_line_panel_hugs_text test "$(jq '.panel.width < 600' <<<"$s")" = true
shot 05-streamed-line.png

# 9b. Blur behind the bar. Without a captured frame: the compositor's blur
# where it has a protocol (the region is exactly the bar, never the monitor),
# else a solid tint. With a frame: our own blur of it, under a light tint.
if [ "$(jq -r .blur <<<"$s")" = compositor ]; then
  check compositor_blur_region_is_the_bar test "$(jq '(.blur_region | length) > 0 and ([.blur_region[] as $r | .panel as $p
    | ($r.x >= $p.x - 0.5 and $r.y >= $p.y - 0.5 and $r.x + $r.width <= $p.x + $p.width + 0.5
       and $r.y + $r.height <= $p.y + $p.height + 0.5)] | all)' <<<"$s")" = true
else
  check no_blur_region_without_protocol test "$(jq '.blur_region | length' <<<"$s")" = 0
fi
ctl frame "$out/00-game-only.png" 0 0 "$game_w" "$game_h" >/dev/null
sleep 0.5
s=$(status)
check frame_blur_under_the_bar test "$(jq -c '[.backdrops[] | [.x,.y,.width,.height] | map(round)] == [.panel | [.x,.y,.width,.height] | map(round)]' <<<"$s")" = true
# A bar over the known source text gets the hiding tint; elsewhere the light one.
over_text=$(jq "(.panel.x < $cx + $cw) and ($cx < .panel.x + .panel.width) and (.panel.y < $cy + $ch) and ($cy < .panel.y + .panel.height)" <<<"$s")
if [ "$over_text" = true ]; then want=0.62; else want=0.45; fi
check tint_over_blur_light_or_hiding near "$(jq .tint_alpha <<<"$s")" "$want" 0.001
# Auto-contrast may raise the drawn tint over a light game, never lower it.
check drawn_tint_at_least_the_tint ge "$(jq .backplate_alpha <<<"$s")" "$want"
check no_compositor_blur_under_frame_blur test "$(jq '.blur_region | length' <<<"$s")" = 0
shot 05b-bar-over-blurred-game.png

# 10. Non-drag placement: the 3x3 grid, "over source" and nudges
ctl grid 2 0 >/dev/null
sleep 0.4
s=$(status)
# Top-right cell: 4% of the shorter side from the top and right edges.
m=$(awk "BEGIN{print ($game_w < $game_h ? $game_w : $game_h) * 0.04}")
check grid_top_right_cell test "$(jq "(.panel.x + .panel.width - $game_w + $m | fabs) < 1 and (.panel.y - $m | fabs) < 1" <<<"$s")" = true
shot 07a-grid-top-right.png
ctl source-rect "$cx" "$cy" "$cw" "$ch" >/dev/null
# Back to the default placement: the bar moves just above the dialogue box
# instead of covering any of it.
ctl display subtitle >/dev/null
sleep 0.6
s=$(status)
check bar_sits_just_above_dialogue_box test "$(jq "(.panel.y + .panel.height) <= $cy - 11 and (.panel.y + .panel.height) >= $cy - 13" <<<"$s")" = true
shot 07b-bar-above-dialogue-box.png
ctl over-source >/dev/null
sleep 0.4
s=$(status)
check over_source_covers_dialogue_box test "$(jq -c '.panel | [.x,.y,.width] | map(round)' <<<"$s")" = "[$cx,$cy,$cw]"
check over_source_sets_cover_anchor test "$(jq -r .anchor <<<"$s")" = cover
x0=$(jq .panel.x <<<"$s")
ctl nudge 10 0 >/dev/null
check nudge_moves_panel near "$(jq .panel.x <<<"$(status)")" "$x0 + 10" 0.01
# Follow: the bar keeps its offset from the game window when the window moves.
ctl display subtitle >/dev/null
ctl game-rect 0 0 "$game_w" "$game_h" >/dev/null
ctl move 300 200 >/dev/null
ctl anchor follow >/dev/null
ctl game-rect 40 30 "$game_w" "$game_h" >/dev/null
sleep 0.3
s=$(status)
check follow_anchor_tracks_the_game_window test "$(jq -c '[.anchor, (.panel.x | round), (.panel.y | round)]' <<<"$s")" = '["follow",340,230]'
ctl game-rect 0 0 "$game_w" "$game_h" >/dev/null
ctl anchor stay >/dev/null

# 11. Cover: exactly on the game's dialogue box. The original must not show
# through (two texts on top of each other are unreadable): our blur of the
# frame smears it. Measured on the Japanese line, below the English one.
ctl over-source >/dev/null
sleep 0.8
move 5 5
shot 07-cover-dialogue-box.png
s=$(status)
check cover_has_frame_blur test "$(jq -c '[.backdrops[] | [.x,.y,.width] | map(round)]' <<<"$s")" = "[[$cx,$cy,$cw]]"
check cover_tint near "$(jq .tint_alpha <<<"$s")" 0.62 0.001
check cover_drawn_tint_at_least ge "$(jq .backplate_alpha <<<"$s")" 0.62
sd() { magick "$1" -crop "$2" +repage -colorspace gray -format "%[fx:standard_deviation*255]" info:; }
region=640x32+90+616
before=$(sd "$out/00-game-only.png" "$region"); after=$(sd "$out/07-cover-dialogue-box.png" "$region")
echo "japanese line stddev: game=$before cover=$after"
check japanese_line_has_text_to_hide awk "BEGIN{exit !($before > 25)}"
check cover_hides_original_text awk "BEGIN{exit !($after < $before * 0.35)}"

# 12. Reading again: clicks reach the game (away from the grip)
g0=$(count "$out/game.jsonl" pointer_press)
click 200 $((cy + ch - 30))
sleep 0.5
check reading_again_click_reaches_game test "$(count "$out/game.jsonl" pointer_press)" -eq $((g0 + 1))

# 13. Settings, last: a sheet on the overlay layer, at the side away from the
# bar, over the fullscreen game. (A normal window opened behind the game on
# sway and niri, and took it out of fullscreen on Hyprland.)
ctl settings >/dev/null
sleep 2
s=$(status)
check settings_window_opens test "$(jq -r .settings_open <<<"$s")" = true
read -r sx sy sw sh <<<"$(jq -r '.settings_rect // {} | [.x, .y, .width, .height] | map(round // 0) | @tsv' <<<"$s")"
echo "settings sheet: ${sw}x${sh}+${sx}+${sy}"
check settings_sheet_is_full_height test "${sh:-0}" -ge $((${game_h%.*} - 1))
shot 08-settings-window.png
px=$((sx + sw / 2)); py=$((sy + sh / 2))
g=$(luma "$out/00-game-only.png" "$px" "$py"); m=$(luma "$out/08-settings-window.png" "$px" "$py")
echo "sheet probe at $px,$py: game=$g sheet=$m"
check settings_sheet_drawn_over_game awk "BEGIN{d=$m-$g; if (d<0) d=-d; exit !(d > 40)}"
check game_stays_fullscreen_under_settings test \
  "$(jq -sc '[.[] | select(.event=="resized")] | last | [.width, .height]' "$out/game.jsonl")" = "[$game_w,$game_h]"
# The theme recolours the sheet and the overlay's chrome at once.
ctl setting theme sakura >/dev/null
sleep 0.6
s=$(status)
check theme_switches test "$(jq -r .theme <<<"$s")" = sakura
check ten_builtin_themes_offered test "$(jq '.themes | length' <<<"$s")" -ge 10
shot 08b-settings-sakura.png
# The sheet's own background: its left margin, left of the cards (the
# centre lands on a theme swatch, dark in every theme).
bx=$((sx + 8))
b1=$(luma "$out/08-settings-window.png" "$bx" "$py")
m2=$(luma "$out/08b-settings-sakura.png" "$bx" "$py")
echo "sheet background probe at $bx,$py: default=$b1 sakura=$m2"
check sakura_sheet_is_light test "$m2" -gt 200
check default_sheet_is_dark test "$b1" -lt 100
check unknown_theme_refused refused "$bin/iwannaread" ctl setting theme no-such-theme
check theme_saved grep -q '^theme = "sakura"' "$XDG_CONFIG_HOME/iwannaread/config.toml"
# Escape closes it once it has keyboard focus, which it takes only when clicked.
click $((sx + 130)) $((sy + 62))
press_escape
sleep 0.5
check escape_closes_settings test "$(jq -r .settings_open <<<"$(status)")" = false

# 14. The outputs change while the game's window is off the screen: the area is
# pushed back inside, and goes back to its place when the window does.
if [ "$comp" = sway ]; then
  area() { jq -c '.area | [.x,.y,.width,.height] | map(round)' <<<"$(status)"; }
  ctl game-rect 100 60 800 500 >/dev/null
  ctl area 140 400 600 100 in-place >/dev/null
  check area_starts_at_its_place test "$(area)" = "[140,400,600,100]"
  ctl game-rect 1100 700 800 500 >/dev/null
  check area_follows_the_window_off_the_screen test "$(area)" = "[1140,1040,600,100]"
  l0=$(count "$out/overlay.jsonl" layout)
  swaymsg output HEADLESS-1 resolution "${game_w%.*}x$((${game_h%.*} - 20))" >/dev/null
  for _ in $(seq 50); do [ "$(count "$out/overlay.jsonl" layout)" -gt "$l0" ] && break; sleep 0.1; done
  sleep 0.3
  check an_output_change_pushes_the_area_inside test \
    "$(jq -c '.area | .x + .width <= '"$game_w"' and .y + .height <= '"$game_h" <<<"$(status)")" = true
  ctl game-rect 100 60 800 500 >/dev/null
  check the_area_is_back_at_its_place_in_the_window test "$(area)" = "[140,400,600,100]"
fi

e2e_finish "\"game_size\":[${game_w:-0},${game_h:-0}]"
