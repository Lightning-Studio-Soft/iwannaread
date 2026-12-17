#!/usr/bin/env bash
# ext-image-copy-capture of a rotated or flipped output on nested sway: the
# frame is read once out of the shm buffer with the output's transform undone
# (Transform::read_region), and a window region is read without the rest of
# the window. Run from the repo root inside `nix develop`, after
#   cargo build -p iwr-stimulus -p iwr-capture-probe
#
#   scripts/e2e/capture-rotated.sh <display-number> <out-dir>
#
# For each of the 8 wl_output transforms (`swaymsg output HEADLESS-1
# transform …`), with a static game window on the output:
#   - the output frame equals grim's screenshot pixel for pixel (grim undoes
#     the transform with its own code);
#   - the frame is upright without grim: the four transforms that keep the
#     output 1280x800 give the same frame as `normal`, and the four that turn
#     it give one 800x1280 frame, pixel for pixel;
#   - the compositor reported the transform (stats.last_transform). sway's
#     angles are clockwise, wl_output's counter-clockwise: sway "90" reaches
#     clients as WL_OUTPUT_TRANSFORM_270 (3), "flipped-90" as FLIPPED_270 (7).
#     Together the 8 runs cover all 8 wl_output transforms.
# Then a window region: `probe window --region` equals the same rectangle cut
# out of a whole-window frame.
# Writes <out>/rotated-* and <out>/rotated-results.json.
set -uo pipefail
disp=${1:?display number}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
bin=$root/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=rotated
state=$root/.cache/sessions/capture-rotated-$disp
rm -rf "$state"; rm -f "$out/$P"-*
"$root/scripts/nested/session.sh" start sway "$disp" "$state" >"$out/$P-session.txt" 2>&1 || {
  echo "session failed: $(cat "$out/$P-session.txt")"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  "$root/scripts/nested/session.sh" stop "$state"
}
trap cleanup EXIT

results=()
fail=0
check() { # check <name> <condition...> (its stdout is dropped)
  local name=$1; shift
  if "$@" >/dev/null; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
probe() { "$bin/iwr-capture-probe" "$@"; }
settle() { # wait until the game logs no resize for 1.5 s
  local n0 n1
  for _ in $(seq 8); do
    n0=$(grep -c resized "$state/game.jsonl"); sleep 1.5
    n1=$(grep -c resized "$state/game.jsonl"); [ "$n0" = "$n1" ] && break
  done
}

# A static game (no tick strip), so the screen does not change between the
# screenshot and the capture.
"$bin/iwr-stimulus" --title "Stimulus Rotated" --size 800x500 --line "ROTATED OUTPUT: 回転した出力 ABC 123" \
  --log "$state/game.jsonl" >"$state/game.stderr" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q resized "$state/game.jsonl" 2>/dev/null && break; sleep 0.1; done
settle

i=0
for t in normal 90 180 270 flipped flipped-90 flipped-180 flipped-270; do
  i=$((i + 1)); n=$(printf '%02d' "$i")
  swaymsg output HEADLESS-1 transform "$t" >/dev/null
  settle; sleep 0.5
  swaymsg -t get_outputs >"$state/outputs-$t.json"
  grim "$out/$P-$n-$t-screen.png"
  probe output --frames 1 --duration 3 --png-first "$out/$P-$n-$t-frame.png" >"$out/$P-$t.json" 2>"$state/probe-$t.stderr"
  probe compare --a "$out/$P-$n-$t-screen.png" --b "$out/$P-$n-$t-frame.png" >"$out/$P-$t-vs-grim.json" 2>&1
  echo "$t: $(jq -c '{size_first, transform: .stats.last_transform, error}' "$out/$P-$t.json") vs grim $(jq -c '{differing, total}' "$out/$P-$t-vs-grim.json")"
  case $t in
    normal) wl=0 ;; 90) wl=3 ;; 180) wl=2 ;; 270) wl=1 ;; flipped) wl=4 ;; flipped-90) wl=7 ;; flipped-180) wl=6 ;; flipped-270) wl=5 ;;
  esac
  case $t in 90 | 270 | flipped-90 | flipped-270) size='[800,1280]'; label=800x1280; same=90 ;; *) size='[1280,800]'; label=1280x800; same=normal ;; esac
  check "${t}_frame_delivered_at_$label" jq -e --argjson s "$size" '.frames == 1 and .error == null and .size_first == $s' "$out/$P-$t.json"
  check "${t}_transform_reported" jq -e --argjson w "$wl" '.stats.last_transform == $w' "$out/$P-$t.json"
  check "${t}_frame_equals_grim" jq -e '.differing == 0 and .total > 0' "$out/$P-$t-vs-grim.json"
  if [ "$t" != "$same" ]; then
    ref=$(ls "$out/$P"-*-"$same"-frame.png | head -n1)
    probe compare --a "$ref" --b "$out/$P-$n-$t-frame.png" >"$out/$P-$t-vs-$same.json" 2>&1
    check "${t}_frame_equals_${same}_frame" jq -e '.differing == 0 and .total > 0' "$out/$P-$t-vs-$same.json"
  fi
done

# A window region on the turned output: only the region is read out of the
# buffer, and it equals the same rectangle of a whole-window frame.
swaymsg output HEADLESS-1 transform 90 >/dev/null
settle; sleep 0.5
probe window --title "Stimulus Rotated" --frames 1 --duration 3 --png-first "$out/$P-20-window-whole.png" >"$out/$P-window-whole.json" 2>"$state/window-whole.stderr"
read -r ww wh <<<"$(jq -r '.size_first | map(tostring) | join(" ")' "$out/$P-window-whole.json")"
rx=$((ww / 10)); ry=$((wh * 6 / 10)); rw=$((ww * 7 / 10)); rh=$((wh / 4))
probe window --title "Stimulus Rotated" --frames 1 --duration 3 --region "$rx,$ry,$rw,$rh" \
  --png-first "$out/$P-21-window-region.png" >"$out/$P-window-region.json" 2>"$state/window-region.stderr"
magick "$out/$P-20-window-whole.png" -crop "${rw}x${rh}+${rx}+${ry}" +repage "$state/whole-cut.png" 2>/dev/null ||
  convert "$out/$P-20-window-whole.png" -crop "${rw}x${rh}+${rx}+${ry}" +repage "$state/whole-cut.png"
probe compare --a "$state/whole-cut.png" --b "$out/$P-21-window-region.png" >"$out/$P-window-region-vs-whole.json" 2>&1
echo "window ${ww}x$wh, region $rx,$ry,${rw}x$rh: $(jq -c '{size_first, error}' "$out/$P-window-region.json") vs cut $(jq -c '{differing, total}' "$out/$P-window-region-vs-whole.json")"
check window_region_size jq -e --argjson s "[$rw,$rh]" '.frames == 1 and .error == null and .size_first == $s' "$out/$P-window-region.json"
check window_region_equals_cut_of_whole jq -e '.differing == 0 and .total > 0' "$out/$P-window-region-vs-whole.json"

trap - EXIT; cleanup
{
  printf '{"compositor":"sway","display":%s,"pass":%s,"checks":[%s]}\n' "$disp" \
    "$([ $fail = 0 ] && echo true || echo false)" "$(IFS=,; echo "${results[*]}")"
} | jq . >"$out/$P-results.json"
echo "rotated: $([ $fail = 0 ] && echo ALL PASS || echo FAILURES)"
exit $fail
