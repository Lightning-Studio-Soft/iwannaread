#!/usr/bin/env bash
# Helpers shared by sway-x11-live.sh, sway-rotated-live.sh and
# sway-events-live.sh (docs/phase2/geometry.md). Source after the session's
# env, with $out, $bin and $root set. sway-live.sh predates it and keeps its
# own copies.

node() { swaymsg -t get_tree | jq --arg t "$1" '[recurse(.nodes[]?, .floating_nodes[]?) | select(.name == $t)][0]'; }
# content <title>: the window's content rectangle, global logical, per sway.
content() { node "$1" | jq -c '[.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height]'; }
# size_content <title> <w> <h>: resize until the content (not the container) is w x h.
size_content() {
  swaymsg -q "[title=\"^$1\$\"] resize set $2 $3"; sleep 0.4
  local c dw dh; c=$(content "$1")
  dw=$(( $2 - $(jq '.[2]' <<<"$c") )); dh=$(( $3 - $(jq '.[3]' <<<"$c") ))
  if [ "$dw" != 0 ] || [ "$dh" != 0 ]; then
    swaymsg -q "[title=\"^$1\$\"] resize set $(( $2 + dw )) $(( $3 + dh ))"; sleep 0.4
  fi
}
output_of() { swaymsg -t get_tree | jq -r --arg t "$1" '[recurse(.nodes[]?, .floating_nodes[]?) | select(.type == "output") | select([recurse(.nodes[]?, .floating_nodes[]?) | .name] | index($t))][0].name'; }
wait_window() { for _ in $(seq 150); do swaymsg -t get_tree | grep -q "\"$1\"" && return 0; sleep 0.1; done; return 1; }

n=${n:-0}
# sample <tag> <title> [x11]: the evidence for one phase, as in sway-live.sh,
# plus Frame::to_logical of a box over the lower half of the last frame, where
# the games draw their dialogue box (a smooth gradient alone matches anywhere
# along it)
# (map-check.sh checks it lands on the same pixels in the screenshot) and,
# for an X11 window, the XWayland provider's answer alone.
sample() {
  local tag=$1 t=$2 x11=${3:-} nn; n=$((n + 1)); nn=$(printf '%02d' "$n")
  sleep 1.5
  local o c box; o=$(output_of "$t"); c=$(content "$t")
  box=$(jq -r '[(.[2] / 16 | floor), (.[3] / 2 | floor), (.[2] * 7 / 8 | floor), (.[3] / 2 - 2 | floor)] | map(tostring) | join(",")' <<<"$c")
  grim -o "$o" "$out/$nn-$tag-screen.png"
  node "$t" >"$out/$nn-$tag-node.json"
  swaymsg -t get_outputs | jq -c '[.[] | {name, rect, scale, transform, mode: .current_mode}]' >"$out/$nn-$tag-outputs.json"
  "$bin/iwr-capture-probe" window --title "$t" --frames 4 --idle-ms 100 --png-last "$out/$nn-$tag-frame.png" \
    --map-box "$box" >"$out/$nn-$tag-probe.json" 2>"$out/$nn-$tag-probe.stderr"
  "$bin/iwr-capture-probe" locate --screen "$out/$nn-$tag-screen.png" --window "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-locate.json" 2>/dev/null
  local xw=null
  if [ -n "$x11" ]; then
    "$bin/iwr-capture-probe" geometry --title "$t" --provider xwayland >"$out/$nn-$tag-xwayland-alone.json" 2>&1
    xw=$(jq -c '.' "$out/$nn-$tag-xwayland-alone.json" 2>/dev/null || echo null)
  fi
  jq -n --arg tag "$tag" --arg output "$o" --argjson sway "$c" --argjson long false --argjson xw "$xw" \
    --arg box "$box" \
    --slurpfile node "$out/$nn-$tag-node.json" --slurpfile outs "$out/$nn-$tag-outputs.json" \
    --slurpfile probe "$out/$nn-$tag-probe.json" --slurpfile loc "$out/$nn-$tag-locate.json" \
    --arg load "$(cat /proc/loadavg)" '
    ($outs[0][] | select(.name == $output)) as $o
    | ($probe[0].geometry_last // {}) as $g
    | {n: '"$n"', tag: $tag, long: $long, output: $output, output_rect: $o.rect, output_scale: $o.scale,
       output_transform: $o.transform, output_mode: $o.mode,
       sway_content: $sway, sway_fullscreen: ($node[0].fullscreen_mode > 0),
       frame_size: $probe[0].size_first,
       ncc: ($loc[0] // null),
       ncc_logical: (if $loc[0].x == null then null else
         [$o.rect.x + ($loc[0].x / $o.scale), $o.rect.y + ($loc[0].y / $o.scale)] end),
       geometry: $g,
       map_box: ($box | split(",") | map(tonumber)), map_box_logical: $probe[0].map_box_last,
       xwayland_alone: $xw, loadavg: $load}' >"$out/$nn-$tag.phase.json"
  echo "$nn $tag: sway $c geometry $(jq -c '.geometry | [.content, .scale, .provider, .output, .fullscreen]' "$out/$nn-$tag.phase.json")"
}

# xwayland_ready: sway starts XWayland at the first X connection, and a
# window mapped before its window manager is up is never managed (seen
# 2026-12-02: the X11 game exposed, sway never listed it). Hold one
# connection open (pid in $xhold) and wait for the WM's EWMH check window.
xwayland_ready() {
  xdotool sleep 600 & xhold=$!; pids+=("$xhold")
  for _ in $(seq 200); do
    xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id' && return 0
    sleep 0.1
  done
  return 1
}
