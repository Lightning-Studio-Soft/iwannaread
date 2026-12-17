#!/usr/bin/env bash
# Frosted in-place fills in the KDE Plasma VM (docs/phase2/followups.md
# "Frosted in-place fills on KWin"). Runs inside the guest's Plasma session:
#   scripts/vm/kde/run.sh ssh 'IWR_FROST_EXPECT=compositor bash /repo/docs/verification/phase2/followups/frosted/frosted-kde.sh /tmp/frost-blur'
#   scripts/vm/kde/run.sh ssh 'IWR_FROST_EXPECT=frame bash /repo/docs/verification/phase2/followups/frosted/frosted-kde.sh /tmp/frost-frame'
# The first with KWin's blur effect loaded (the VM runs it off: llvmpipe), the
# second with it off, or with IWR_BLUR=frame.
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
root=$(cd "$here/../../../../.." && pwd)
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
state=/tmp/frost-state; rm -rf "$state" "$out"; mkdir -p "$state" "$out"
bin=$root/target/release
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1 IWR_MODELS_DIR=$root/.cache/models
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwr-frost-$$.sock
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
bd=compositor tint=0.85
[ "${IWR_FROST_EXPECT:-frame}" = frame ] && bd=frame tint=0.62
check "textured_blocks_over_the_$bd" jq -se --arg b "$bd" --argjson t "$tint" \
  '[.[] | .blocks[] | select(.backdrop != "solid")] | length > 0 and all(.[]; .backdrop == $b and .fill_alpha >= $t - 0.01 and .contrast >= 4.5)' "$out/status.jsonl"
if [ "$bd" = compositor ]; then
  check blur_region_has_the_textured_blocks jq -se \
    'any(.[]; ([.blocks[] | select(.backdrop == "compositor")] | length) > 0 and (.blur_region | length) > 0)' "$out/status.jsonl"
else
  check no_compositor_blur_region jq -se 'all(.[]; (.blur_region | length) == 0)' "$out/status.jsonl"
fi
printf '{"fail":%d,"checks":[%s]}\n' "$fail" "$(IFS=,; echo "${results[*]}")" >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
