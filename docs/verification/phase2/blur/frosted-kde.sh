#!/usr/bin/env bash
# Compositor blur, honest, and frosted in-place fills in the KDE Plasma VM
# (docs/phase2/blur.md; from docs/verification/phase2/followups/frosted/).
# Runs inside the guest's Plasma session:
#   scripts/vm/kde/run.sh ssh 'IWR_FROST_EXPECT=compositor bash /repo/docs/verification/phase2/blur/frosted-kde.sh /tmp/blur-on'
#   scripts/vm/kde/run.sh ssh 'IWR_FROST_EXPECT=frame bash /repo/docs/verification/phase2/blur/frosted-kde.sh /tmp/blur-off'
# The first with KWin's blur effect loaded (org.kde.kwin.Effects.loadEffect
# blur; the VM runs it off), the second with it unloaded.
# Part 1, in place (below). Part 2, the subtitle bar with no captured frame
# behind it (`iwannaread overlay --panel`, over the game's text at
# IWR_BAR_RECT=x,y,w,h or the first textured block): its backdrop is the
# compositor's blur when it blurs, else the solid tint. Part 3 (effect on
# only): the blur effect unloaded and loaded again while the bar is up; the
# overlay follows the capabilities event both ways.
# iwr-rhythm (1120x700) left on its song menu, which holds still: its key
# hints sit on the stage's lights (textured), its titles on flat panels.
# Shared through the ScreenCast portal (its dialog clicked with KWin's fake
# input), `iwannaread run` with the built-in engine (OPUS-MT: English drawn over the
# Japanese, so the hidden glyphs show between its letters unless blurred), the whole window as an
# in-place area (`ctl area`). Every second: `ctl status`. Once a textured
# (not solid) block is up and the blocks hold for 3 s, a spectacle shot of
# the whole 1280x800 output, with the status right before and after it.
set -u
comp=kde disp=0 out=${1:?out dir}
appid=<old-app-id>
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck disable=SC1091
source "$root/.cache/vm/kde/devenv.sh"
apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
mkdir -p "$apps"
printf '[Desktop Entry]\nType=Application\nName=iwannaread test input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
  "$root/target/debug/iwr-wl-input" >"$apps/iwr-wl-input.desktop"
printf '[Desktop Entry]\nType=Application\nName=iwannaread\nExec=iwannaread\nNoDisplay=true\n' >"$apps/$appid.desktop"
kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
# shellcheck source=/dev/null
source "$root/scripts/e2e/lib.sh" 2>/dev/null
state=/tmp/blur-state; rm -rf "$state" "$out"; mkdir -p "$state" "$out"
bin=$root/target/release
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1 IWR_MODELS_DIR=$root/.cache/models
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwr-blur-$$.sock
pids=()
cleanup() { ctl quit >/dev/null 2>&1; sleep 1; kill "${pids[@]}" 2>/dev/null; exec 3>&- 2>/dev/null; rm -f "$IWR_CONTROL_SOCKET"; }
trap cleanup EXIT
use_wl_input=1; fifo=$state/input.fifo; mkfifo "$fifo"
"$root/target/debug/iwr-wl-input" 1280 800 <"$fifo" >"$out/wl-input.log" 2>&1 &
pids+=($!)
exec 3>"$fifo"
sleep 0.5
grep -q kwin_fake_input "$out/wl-input.log" || { echo "no fake input"; exit 1; }
shot() {
  local d=$state/shots; rm -rf "$d"; mkdir -p "$d"
  spectacle --background --nonotify --fullscreen --output "$d/full.png" >/dev/null 2>&1
  for _ in $(seq 50); do [ -s "$d/full.png" ] && break; sleep 0.1; done
  [ -s "$d/full.png" ] && mv "$d/full.png" "$out/$1"
}
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
park() { move 1275 6; }
echo "load $(cat /proc/loadavg)" >"$out/loadavg.txt"
plog=$out/pipeline.jsonl
"$bin/iwr-rhythm" --size 1120x700 --title iwr-rhythm --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
pids+=($!)
wait_for_event "$out/game.jsonl" screen 100 || { echo "the game did not start"; exit 1; }
sleep 2
park; shot 00-game-before.png
"$bin/iwannaread" run --capture portal --portal-app-id "$appid" --translator "${IWR_FROST_TRANSLATOR:-opus-mt}" --tm off \
  --log "$plog" --overlay-log "$out/overlay.jsonl" >"$out/app.stderr" 2>&1 &
pids+=($!)
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
# The dialog: KWin's window list (as first-run.sh's kde_windows).
kwin_list() {
  local tag="IWR-FROST-$$-$RANDOM" since js name id
  since=$(date '+%Y-%m-%d %H:%M:%S'); js=$state/k-$RANDOM.js; name=iwrf$RANDOM
  printf '%s\n' "console.log(\"$tag \" + JSON.stringify(workspace.windowList().map(w => ({caption: w.caption, resourceClass: String(w.resourceClass), geometry: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height], client: [w.clientGeometry.x, w.clientGeometry.y, w.clientGeometry.width, w.clientGeometry.height]}))));" >"$js"
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "string:$js" "string:$name" | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null
  sleep 0.3
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "string:$name" >/dev/null
  for _ in $(seq 30); do
    journalctl --user --since "$since" -o cat 2>/dev/null | grep -o "$tag .*" | tail -n1 | cut -d' ' -f2- | grep . && return 0
    sleep 0.1
  done
  return 1
}
r=
for _ in $(seq 60); do
  r=$(kwin_list | jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(floor | tostring) | join(" ")' 2>/dev/null | head -n1)
  [ -n "$r" ] && break
  sleep 0.3
done
check portal_dialog_shown test -n "$r"
sleep 1.5
read -r px py pw _ <<<"$r"
click $((px + pw / 2)) $((py + 504))
park
wait_until 300 test "$(count "$plog" capture_started)" -gt 0
check capture_started test "$(count "$plog" capture_started)" -gt 0
kwin_list >"$out/windows.json"
read -r gx gy gw gh <<<"$(jq -r '.[] | select(.caption == "iwr-rhythm") | .client | map(floor | tostring) | join(" ")' "$out/windows.json" | head -n1)"
echo "game at $gx,$gy ${gw}x$gh"
check game_found test -n "${gw:-}"
ctl area "$gx" "$gy" "$gw" "$gh" in-place >/dev/null
sleep 1
check area_in_place test "$(ctl status | jq -r .display)" = in_place
( while :; do ctl status 2>/dev/null | jq -c '{t: now, display, blur, blur_region, blocks}' >>"$out/status.jsonl" 2>/dev/null; sleep 1; done ) &
pids+=($!)
snap() { # snap <name>: a shot, and the status right after it
  park; shot "$1.png"
  ctl status | jq -c '{display, blur, blur_region, blocks, game_rect}' >"$out/$1-status.json"
}
textured() { ctl status | jq -e 'any(.blocks[]; .backdrop != "solid")' >/dev/null 2>&1; }
blockset() { ctl status | jq -c '[.blocks[] | {text, backdrop, rect}]'; }
wait_until 900 textured || echo "no textured block came"
for _ in $(seq 20); do a=$(blockset); sleep 3; [ "$(blockset)" = "$a" ] && break; done
ctl status | jq -c '{display, blur, blur_region, blocks, game_rect}' >"$out/01-textured-before.json"
snap 01-textured
check blocks_held_over_the_shot test "$(jq -c '[.blocks[] | {text, backdrop, rect}]' "$out/01-textured-before.json")" = "$(jq -c '[.blocks[] | {text, backdrop, rect}]' "$out/01-textured-status.json")"
bd=compositor tint=0.85 blur=compositor
[ "${IWR_FROST_EXPECT:-frame}" = frame ] && bd=frame tint=0.62 blur=frame
check "status_blur_is_$blur" test "$(jq -r .blur "$out/01-textured-status.json")" = "$blur"
check "textured_blocks_over_the_$bd" jq -se --arg b "$bd" --argjson t "$tint" \
  '[.[] | .blocks[] | select(.backdrop != "solid")] | length > 0 and all(.[]; .backdrop == $b and .fill_alpha >= $t - 0.01 and .contrast >= 4.5)' "$out/status.jsonl"
if [ "$bd" = compositor ]; then
  check blur_region_has_the_textured_blocks jq -se \
    'any(.[]; ([.blocks[] | select(.backdrop == "compositor")] | length) > 0 and (.blur_region | length) > 0)' "$out/status.jsonl"
else
  check no_compositor_blur_region jq -se 'all(.[]; (.blur_region | length) == 0)' "$out/status.jsonl"
fi

# Part 2: the bar with no frame behind it.
ctl quit >/dev/null 2>&1
for _ in $(seq 50); do kill -0 "${pids[2]}" 2>/dev/null || break; sleep 0.2; done
kill "${pids[3]}" 2>/dev/null
rect=${IWR_BAR_RECT:-$(jq -r '[.blocks[] | select(.backdrop != "solid")][0].rect | [.x - 8, .y - 8, .width + 16, .height + 16] | map(floor | tostring) | join(",")' "$out/01-textured-status.json")}
echo "bar at $rect"
blog=$out/bar-overlay.jsonl
"$bin/iwannaread" overlay --panel "$rect" --text "The rain has stopped. Shall we walk home?" --log "$blog" >"$out/bar.stderr" 2>&1 &
pids+=($!)
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the bar overlay did not start"; exit 1; }
sleep 3
pb=compositor; [ "$bd" = frame ] && pb=solid
bar_snap() { # bar_snap <name>
  park; shot "$1.png"
  ctl status | jq -c '{blur, blur_region, panel, panel_backdrop, backplate, backplate_alpha, tint_alpha, panel_contrast, panel_colors}' >"$out/$1-status.json"
}
bar_snap 03-bar
check "bar_backdrop_is_$pb" test "$(jq -r .panel_backdrop "$out/03-bar-status.json")" = "$pb"
check bar_contrast_at_least_4_5 jq -e '.panel_contrast >= 4.5' "$out/03-bar-status.json"
if [ "$pb" = compositor ]; then
  check bar_blur_region_sent jq -e '(.blur_region | length) > 0' "$out/03-bar-status.json"
else
  check bar_no_blur_region jq -e '(.blur_region | length) == 0 and .backplate_alpha >= .tint_alpha' "$out/03-bar-status.json"
fi
# Part 3: the effect goes and comes back while the bar is up.
if [ "$bd" = compositor ]; then
  effect() { dbus-send --session --print-reply --dest=org.kde.KWin /Effects "org.kde.kwin.Effects.$1" string:blur >/dev/null; }
  backdrop_is() { [ "$(ctl status | jq -r .panel_backdrop)" = "$1" ]; }
  effect unloadEffect
  wait_until 50 backdrop_is solid
  sleep 1
  bar_snap 04-bar-effect-unloaded
  check followed_the_unload jq -e '.panel_backdrop == "solid" and (.blur_region | length) == 0 and .blur == "frame"' "$out/04-bar-effect-unloaded-status.json"
  effect loadEffect
  wait_until 50 backdrop_is compositor
  sleep 1
  bar_snap 05-bar-effect-loaded-again
  check followed_the_load jq -e '.panel_backdrop == "compositor" and (.blur_region | length) > 0' "$out/05-bar-effect-loaded-again-status.json"
  check capability_events_logged test "$(grep -c '"event":"compositor_blur"' "$blog")" -ge 2
fi
printf '{"fail":%d,"checks":[%s]}\n' "$fail" "$(IFS=,; echo "${results[*]}")" >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
