#!/usr/bin/env bash
# Window geometry live on nested COSMIC (docs/phase2/geometry.md): one output
# at scale 1 (the nested winit backend has one), a game window windowed,
# dragged by its header, and fullscreen. For each phase the window's real
# rectangle is where its captured frame sits in a screenshot (NCC), and
# Frame::geometry comes from a fresh `iwr-capture-probe window` session; one
# long capture session logs every frame's geometry across the phases.
#
#   bash docs/verification/phase2/geometry/cosmic-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-live-cosmic-$disp
rm -rf "$state"
"$root/scripts/nested/session.sh" start cosmic "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
unset DISPLAY
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
cat /proc/loadavg >"$out/loadavg-start.txt"
xdo() { DISPLAY=$IWR_XVFB_DISPLAY xdotool "$@"; }
title="iwr geometry game"
game() {
  "$bin/iwr-stimulus" --title "$title" --size 800x500 --animate-fps 5 "$@" >>"$out/game.jsonl" 2>>"$out/game.stderr" &
  game_pid=$!; pids+=($game_pid)
  for _ in $(seq 100); do "$bin/iwr-capture-probe" list 2>/dev/null | grep -q "$title" && break; sleep 0.1; done
  sleep 2
}
n=0
sample() {
  local tag=$1 nn; n=$((n + 1)); nn=$(printf '%02d' "$n")
  sleep 1.5
  xdo mousemove 1279 799
  "$root/scripts/nested/shot.sh" "$state" "$out/$nn-$tag-screen.png"
  "$bin/iwr-capture-probe" window --title "$title" --frames 4 --idle-ms 100 --png-last "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-probe.json" 2>"$out/$nn-$tag-probe.stderr"
  "$bin/iwr-capture-probe" locate --screen "$out/$nn-$tag-screen.png" --window "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-locate.json" 2>/dev/null
  jq -n --arg tag "$tag" --slurpfile probe "$out/$nn-$tag-probe.json" --slurpfile loc "$out/$nn-$tag-locate.json" \
    --arg load "$(cat /proc/loadavg)" '
    {n: '"$n"', tag: $tag, frame_size: $probe[0].size_first, ncc: ($loc[0] // null),
     geometry: ($probe[0].geometry_last // null), loadavg: $load}' >"$out/$nn-$tag.phase.json"
  echo "$nn $tag: ncc $(jq -c '[.ncc.x, .ncc.y, .ncc.ncc]' "$out/$nn-$tag.phase.json") geometry $(jq -c '.geometry | [.content, .scale, .provider, .output, .fullscreen]' "$out/$nn-$tag.phase.json")"
}

game
"$bin/iwr-capture-probe" window --title "$title" --duration 45 --idle-ms 200 \
  --log "$out/long.jsonl" >"$out/long-summary.json" 2>"$out/long.stderr" &
long=$!
sleep 2
sample windowed
# Drag the window by its header (36 px tall, above the content).
read -r x y < <(jq -r '"\(.ncc.x) \(.ncc.y)"' "$out/01-windowed.phase.json")
xdo mousemove $((x + 300)) $((y - 18)) sleep 0.3 mousedown 1 sleep 0.3 \
  mousemove $((x + 340)) $((y + 20)) sleep 0.3 mousemove $((x + 420)) $((y + 100)) sleep 0.3 mouseup 1
sample dragged
kill "$game_pid"; sleep 1
game --fullscreen
sample fullscreen
"$bin/iwr-capture-probe" geometry --title "$title" --frame-size 1280x800 >"$out/fullscreen-chain.json" 2>&1
echo "waiting for the long session"; wait "$long"
cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
# Checks: content origin = NCC position, content size = frame size (scale 1).
jq '[.[] | {n, tag, pass: (.geometry != null and .ncc.ncc >= 0.9
      and ((.geometry.content[0] - .ncc.x) | fabs) < 0.51 and ((.geometry.content[1] - .ncc.y) | fabs) < 0.51
      and .geometry.content[2] == .frame_size[0] and .geometry.content[3] == .frame_size[1]
      and .geometry.scale == [1, 1] and .geometry.fullscreen == (.tag == "fullscreen")),
    ncc: [.ncc.x, .ncc.y, .ncc.ncc], frame_size, geometry}]' "$out/phases.json" >"$out/results.json"
jq -c '.[] | [.n, .tag, .pass, .geometry.provider]' "$out/results.json"
echo done
