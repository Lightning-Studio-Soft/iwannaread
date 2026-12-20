#!/usr/bin/env bash
# The overlay's desktop shell, for real: the tray item in a real tray host
# (waybar's tray on headless sway, private bus), pause, and settings that
# survive a restart. Run inside `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/shell.sh <display-number> <out-dir>
#
# Checks:
#   1. The overlay registers a tray item and the icon is drawn in the bar.
#   2. A left click on the icon toggles Arrange (and again, back to Reading).
#   3. Menu: Arrange enters Arrange; Settings opens the settings window;
#      Pause pauses (badge on the panel), `ctl resume` resumes; `ctl pause`
#      greys the icon and ticks Pause, so the first menu click resumes.
#   4. `ctl setting background solid` turns blur off and is saved to
#      $XDG_CONFIG_HOME/iwannaread/config.toml; menu Quit exits the overlay;
#      a new overlay starts with blur still off.
#   5. A per-game profile (area, display, panel, relative to the game window)
#      is saved, and restored in the next run for the same game, following
#      its window to a new position.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
e2e_start

waybar=$(nix build --builders "" --no-link --print-out-paths --inputs-from "$root" nixpkgs#waybar 2>/dev/null | head -n1)/bin/waybar
mkdir -p "$state/waybar"
cat >"$state/waybar/config.jsonc" <<'JSON'
{ "layer": "top", "position": "top", "height": 32, "modules-left": [], "modules-center": [],
  "modules-right": ["tray"], "tray": { "icon-size": 24, "spacing": 8 } }
JSON
cat >"$state/waybar/style.css" <<'CSS'
* { font-family: "DejaVu Sans"; font-size: 13px; }
window#waybar { background: #f0f0f0; }
#tray { padding: 0 8px; }
CSS
# GTK must not reach for the accessibility bus or dconf; logs stay in files.
NO_AT_BRIDGE=1 GSETTINGS_BACKEND=memory GDK_BACKEND=wayland \
  "$waybar" -c "$state/waybar/config.jsonc" -s "$state/waybar/style.css" \
  >"$out/waybar.log" 2>&1 </dev/null &
waybar_pid=$!
has_name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus \
  org.freedesktop.DBus.NameHasOwner "string:$1" 2>/dev/null | grep -q 'boolean true'; }
for _ in $(seq 100); do has_name org.kde.StatusNotifierWatcher && break; sleep 0.1; done
check waybar_tray_host_running has_name org.kde.StatusNotifierWatcher

blue_px() { # pixels of the icon's blue tile in the bar strip
  magick "$1" -crop 1280x32+0+0 +repage -fuzz 6% -fill black +opaque 'rgb(37,99,235)' \
    -fill white -opaque 'rgb(37,99,235)' -format '%[fx:mean*w*h]' info: | awk '{print int($1)}'
}
blue_box() {
  magick "$1" -crop 1280x32+0+0 +repage -fuzz 6% -fill black +opaque 'rgb(37,99,235)' \
    -fill white -opaque 'rgb(37,99,235)' -bordercolor black -border 1 -format '%@' info: \
    | awk -F'[x+]' '{print $3-1, $4-1, $1, $2}'
}
start_overlay() { # start_overlay <log-name>
  IWR_NO_HOTKEYS=1 "$bin/iwannaread" overlay --log "$out/$1.jsonl" >"$out/$1.stderr" 2>&1 &
  overlay_pid=$!
  for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
  sleep 1.5
}

# 1. the tray item
start_overlay overlay-1
sleep 1
move 640 600
shot 01-tray-icon.png
items=$(dbus-send --session --print-reply --dest=org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
  org.freedesktop.DBus.Properties.Get string:org.kde.StatusNotifierWatcher \
  string:RegisteredStatusNotifierItems 2>&1)
echo "$items" >"$out/registered-items.txt"
check tray_item_registered grep -q 'org.kde.StatusNotifierItem-' "$out/registered-items.txt"
check tray_icon_drawn test "$(blue_px "$out/01-tray-icon.png")" -gt 200
read -r ix iy iw ih <<<"$(blue_box "$out/01-tray-icon.png")"
cx=$((ix + iw / 2)); cy=$((iy + ih / 2))
echo "icon at $cx,$cy"

# 2. a left click toggles Arrange
click "$cx" "$cy"; sleep 0.6
check icon_click_enters_arrange test "$(jq -r .mode <<<"$(status)")" = arrange
shot 02-arrange-from-tray.png
click "$cx" "$cy"; sleep 0.6
check second_icon_click_leaves_arrange test "$(jq -r .mode <<<"$(status)")" = reading

# 3. the menu. Rows below the menu's top edge (ksni menu, as the bus test
# measured): Arrange 18, Settings 42, Pause 67, Quit 93.
open_menu() { rclick "$cx" "$cy"; sleep 1; }
menu_top() { # the menu's top edge: where the screen changed under the icon
  shot "$1"
  magick "$out/01-tray-icon.png" "$out/$1" -compose difference -composite -threshold 5% \
    -format '%@' info: 2>/dev/null
}
pick() { # pick <row-offset>
  local x=$((mx + mw / 2)) y=$((my + $1))
  move "$x" $((y + 2)); move "$x" "$y"; sleep 0.2; down; up; sleep 0.5
}
open_menu
box=$(menu_top 03-menu.png); mw=${box%%x*}; rest=${box#*x}; mx=$(cut -d+ -f2 <<<"$box"); my=$(cut -d+ -f3 <<<"$box")
echo "menu box: $box"
check menu_opens test "${mw:-0}" -ge 80
pick 18
check menu_arrange test "$(jq -r .mode <<<"$(status)")" = arrange
ctl read >/dev/null
open_menu; pick 42; sleep 1.5
check menu_settings_opens_window test "$(jq -r .settings_open <<<"$(status)")" = true
shot 04-settings-from-tray.png
# Close it (a click gives it the keyboard): while the sheet is open it has moved
# the bar aside, and the overlay saves no per-game profile (section 5).
read -r sx sy < <(jq -r '.settings_rect | [.x, .y] | map(floor) | @tsv' <<<"$(status)")
click $((sx + 130)) $((sy + 62))
press_escape
sleep 0.5
check escape_closes_settings test "$(jq -r .settings_open <<<"$(status)")" = false
open_menu; pick 67; sleep 0.5
s=$(status)
check menu_pause test "$(jq -r .paused <<<"$s")" = true
check pause_badge test "$(jq -r .badge <<<"$s")" = Paused
move 640 600
shot 05-paused.png
ctl resume >/dev/null
s=$(status)
check ctl_resume test "$(jq -r '.paused == false and .badge == null' <<<"$s")" = true
# A pause from elsewhere (`ctl pause`) shows in the tray: the icon goes grey,
# and the menu's Pause is ticked, so its first click resumes.
ctl pause >/dev/null
sleep 1
move 640 600
shot 05b-ctl-pause-greys-tray.png
check ctl_pause_greys_tray_icon test "$(blue_px "$out/05b-ctl-pause-greys-tray.png")" -lt 50
open_menu; pick 67; sleep 0.5
check first_menu_pause_click_after_ctl_pause_resumes test "$(jq -r .paused <<<"$(status)")" = false
sleep 1
move 640 600
shot 05c-tray-blue-again.png
check tray_icon_blue_again test "$(blue_px "$out/05c-tray-blue-again.png")" -gt 200
s=$(status)

# 4. settings persist
cfg=$XDG_CONFIG_HOME/iwannaread/config.toml
check blur_on_by_default test "$(jq -r .blur <<<"$s")" != off
ctl setting background solid >/dev/null
ctl setting opacity 0.7 >/dev/null
s=$(status)
check setting_turns_blur_off test "$(jq -r .blur <<<"$s")" = off
check settings_file_in_scratch_config test "$(jq -r .settings_file <<<"$s")" = "$cfg"
cp "$cfg" "$out/config-after-change.toml" 2>/dev/null
check saved_background_solid grep -q '^background = "solid"' "$cfg"
check saved_opacity grep -q '^background_opacity = 0.7' "$cfg"
# 5. per-game profile: an in-place area for this game, relative to its window
ctl game iwr-stimulus >/dev/null
ctl game-rect 100 50 1000 700 >/dev/null
ctl area 200 600 600 100 in-place >/dev/null
sleep 0.3
s=$(status)
check game_identified test "$(jq -r .game <<<"$s")" = app:iwr-stimulus
check no_profile_yet test "$(jq -r .profile_applied <<<"$s")" = false
check profile_saved grep -q '"event":"profile_saved"' "$out/overlay-1.jsonl"
cp "$XDG_CONFIG_HOME/iwannaread/profiles.toml" "$out/profiles-after-run-1.toml" 2>/dev/null
check profile_file_written test -s "$XDG_CONFIG_HOME/iwannaread/profiles.toml"

open_menu; pick 93
for _ in $(seq 50); do kill -0 "$overlay_pid" 2>/dev/null || break; sleep 0.1; done
check menu_quit_exits_overlay sh -c "! kill -0 $overlay_pid 2>/dev/null"
start_overlay overlay-2
s=$(status)
check blur_still_off_after_restart test "$(jq -r .blur <<<"$s")" = off
# The saved opacity is the tint; auto-contrast may only raise what is drawn.
check opacity_still_saved near "$(jq .tint_alpha <<<"$s")" 0.7 0.001
check drawn_tint_at_least_saved ge "$(jq .backplate_alpha <<<"$s")" 0.7
shot 06-after-restart.png
# The same game, its window moved by (+200, +30): the area comes back in place,
# at the same spot relative to the window.
ctl game iwr-stimulus >/dev/null
ctl game-rect 300 80 1000 700 >/dev/null
sleep 0.3
s=$(status)
check profile_restored test "$(jq -r .profile_applied <<<"$s")" = true
check profile_display_in_place test "$(jq -r .display <<<"$s")" = in_place
check profile_area_follows_window test "$(jq -c '.area | [.x,.y,.width,.height] | map(round)' <<<"$s")" = "[400,630,600,100]"

kill "$waybar_pid" 2>/dev/null
e2e_finish
