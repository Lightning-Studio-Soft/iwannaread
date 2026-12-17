#!/usr/bin/env bash
# Window geometry on nested Hyprland (docs/phase2/geometry.md "Live: nested
# Hyprland"): scripts/nested/session.sh hyprland (nested in headless labwc,
# devices hidden by bwrap) with its XWayland. A floating Wayland game
# (iwr-stimulus) and an X11 game (x11-game), windowed and fullscreen, with
# WAYLAND-1 unrotated and then turned 90 degrees (transform 1). Records
# `hyprctl -j monitors` for each transform: the recorded shape the unit test
# hyprland::tests uses. Per phase: hyprctl's rectangle (field sway_content,
# so check.sh reads it), a screenshot, a fresh capture session's
# Frame::geometry and Frame::to_logical of a box (map-check.sh).
#
#   bash docs/verification/phase2/geometry/hyprland-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
x11game=$root/spikes/geometry/target/release/x11-game
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-hyprland-$disp
rm -rf "$state"
IWR_HYPR_XWAYLAND=1 "$root/scripts/nested/session.sh" start hyprland "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; tail -30 "$state/log/compositor.log" >"$out/compositor-tail.log" 2>/dev/null; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "${IWR_XWAYLAND_DISPLAY:-}" in ""|:0) export DISPLAY= ;; *) export DISPLAY=$IWR_XWAYLAND_DISPLAY ;; esac
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
cat /proc/loadavg >"$out/loadavg-start.txt"
hyprctl version -j >"$out/hyprland-version.json" 2>&1
T="iwr hypr game"; X=iwr-game-x11
cat >>"$state/hyprland.lua" <<LUA
hl.window_rule({ name = "iwr-float-t", match = { title = "^$T\$" }, float = true })
hl.window_rule({ name = "iwr-float-x", match = { title = "^$X\$" }, float = true })
LUA
hyprctl reload >/dev/null; sleep 0.5
client() { hyprctl clients -j | jq --arg t "$1" '[.[] | select(.title == $t)][0]'; }
content() { client "$1" | jq -c '[.at[0], .at[1], .size[0], .size[1]]'; }
wait_client() { for _ in $(seq 150); do [ "$(client "$1")" != null ] && return 0; sleep 0.1; done; return 1; }
transform() {
  sed -i -E "s/^hl\.monitor\(\{ output = \"WAYLAND-1\".*$/hl.monitor({ output = \"WAYLAND-1\", mode = \"1280x800@60\", position = \"0x0\", scale = \"1\", transform = $1 })/" "$state/hyprland.lua"
  hyprctl reload >/dev/null; sleep 1
  hyprctl monitors -j >"$out/monitors-transform-$1.json"
}
place() { hyprctl dispatch "hl.dsp.window.move({ x = $2, y = $3, window = \"title:^$1\$\" })" >/dev/null; sleep 0.5; }
fullscreen() { hyprctl dispatch "hl.dsp.window.fullscreen({ window = \"title:^$1\$\" })" >>"$out/dispatch.log" 2>&1; sleep 0.8; }

n=0
sample() {
  local tag=$1 t=$2 nn; n=$((n + 1)); nn=$(printf '%02d' "$n")
  sleep 1.5
  local c box; c=$(content "$t")
  box=$(jq -r '[(.[2] / 16 | floor), (.[3] / 2 | floor), (.[2] * 7 / 8 | floor), (.[3] / 2 - 2 | floor)] | map(tostring) | join(",")' <<<"$c")
  "$root/scripts/nested/shot.sh" "$state" "$out/$nn-$tag-screen.png" >/dev/null 2>&1
  client "$t" >"$out/$nn-$tag-client.json"
  hyprctl monitors -j >"$out/$nn-$tag-monitors.json"
  "$bin/iwr-capture-probe" window --title "$t" --frames 4 --idle-ms 100 --png-last "$out/$nn-$tag-frame.png" \
    --map-box "$box" >"$out/$nn-$tag-probe.json" 2>"$out/$nn-$tag-probe.stderr"
  # The Hyprland provider alone: its output rectangle (transform-aware since 2026-12-02).
  "$bin/iwr-capture-probe" geometry --title "$t" --provider hyprland >"$out/$nn-$tag-hyprctl-alone.json" 2>&1
  "$bin/iwr-capture-probe" locate --screen "$out/$nn-$tag-screen.png" --window "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-locate.json" 2>/dev/null
  jq -n --arg tag "$tag" --argjson c "$c" --arg box "$box" \
    --slurpfile cl "$out/$nn-$tag-client.json" --slurpfile mons "$out/$nn-$tag-monitors.json" \
    --slurpfile probe "$out/$nn-$tag-probe.json" --slurpfile loc "$out/$nn-$tag-locate.json" \
    --slurpfile alone "$out/$nn-$tag-hyprctl-alone.json" \
    --arg load "$(cat /proc/loadavg)" '
    ($mons[0][] | select(.id == $cl[0].monitor)) as $m
    | (if ($m.transform % 2) == 1 then [$m.height, $m.width] else [$m.width, $m.height] end) as $wh
    | {x: $m.x, y: $m.y, width: ($wh[0] / $m.scale), height: ($wh[1] / $m.scale)} as $rect
    | {n: '"$n"', tag: $tag, long: false, reference: "hyprctl clients -j: at, size", output: $m.name,
       output_rect: $rect, output_scale: $m.scale, output_transform: $m.transform,
       sway_content: $c, sway_fullscreen: ($cl[0].fullscreen > 0),
       frame_size: $probe[0].size_first, ncc: ($loc[0] // null),
       ncc_logical: (if $loc[0].x == null then null else [$rect.x + ($loc[0].x / $m.scale), $rect.y + ($loc[0].y / $m.scale)] end),
       geometry: ($probe[0].geometry_last // {}),
       map_box: ($box | split(",") | map(tonumber)), map_box_logical: $probe[0].map_box_last,
       xwayland_alone: null, provider_output_rect: $alone[0].geometry.output_rect, loadavg: $load}' >"$out/$nn-$tag.phase.json"
  echo "$nn $tag: hyprctl $c fs $(jq -c '.sway_fullscreen' "$out/$nn-$tag.phase.json") geometry $(jq -c '.geometry | [.content, .scale, .provider, .output, .fullscreen]' "$out/$nn-$tag.phase.json")"
}

"$bin/iwr-stimulus" --title "$T" --size 600x400 --animate-fps 5 >"$out/game.jsonl" 2>"$out/game.stderr" & pids+=($!)
wait_client "$T" || { echo "the game never mapped" | tee "$out/failed.txt"; exit 1; }
xp=""
if [ -n "$DISPLAY" ] && [ -x "$x11game" ]; then
  "$x11game" --name "$X" --size 500x300 --pos 60,60 >"$out/x11-game.jsonl" 2>&1 & xp=$!; pids+=($xp)
  wait_client "$X" || { echo "the X11 game never mapped" | tee "$out/x11-skipped.txt"; xp=""; }
else
  echo "no XWayland ($DISPLAY) or x11-game" | tee "$out/x11-skipped.txt"
fi
for tr in 0 1; do
  transform "$tr"
  place "$T" 100 300; sample "t$tr-windowed" "$T"
  fullscreen "$T"; sample "t$tr-fullscreen" "$T"; fullscreen "$T"
  if [ -n "$xp" ]; then
    place "$X" 150 120; sample "t$tr-x11-windowed" "$X"
    fullscreen "$X"; sample "t$tr-x11-fullscreen" "$X"; fullscreen "$X"
  fi
done
cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
echo done
