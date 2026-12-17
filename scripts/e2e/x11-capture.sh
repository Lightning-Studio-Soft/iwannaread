#!/usr/bin/env bash
# X11 capture, live (docs/phase2/x11-capture.md): iwr-capture's X11Capture on
# Xvfb with openbox, driven by iwr-capture-probe --backend x11.
#
#   nix develop -c cargo build -p iwr-capture-probe -p iwr-stimulus -p iwr-minigames --bins
#   nix develop -c cargo build -p iwr-pipeline --example live
#   nix develop -c scripts/e2e/x11-capture.sh [display=280] [out=docs/verification/phase2/x11-capture]
#
# Uses displays N and N+1 (the second at Xft.dpi 192). Never the live desktop:
# scripts/x11/session.sh refuses :0, and the probe refuses DISPLAY=:0.
# Writes the evidence PNGs (NN-*.png), the probe summaries and frame logs,
# and results.json (one line per check) to `out`.
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
n=${1:-280}
out=${2:-$root/docs/verification/phase2/x11-capture}
bin=$root/target/debug
state=$root/.cache/x11/capture-$n
rm -rf "$state"; mkdir -p "$out" "$state"
results=(); fail=0; pids=()

check() { # check <name> <condition-command...>
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  "$root/scripts/x11/session.sh" stop "$state/s1" 2>/dev/null
  "$root/scripts/x11/session.sh" stop "$state/s2" 2>/dev/null
}
trap cleanup EXIT
probe() { "$bin/iwr-capture-probe" "$@"; }
now_ms() { echo $(( $(date +%s%N) / 1000000 )); }
# A short window capture: its last frame as PNG, its summary as JSON.
snap() { # snap <name> <title> [probe args...]
  local name=$1 title=$2; shift 2
  probe window --backend x11 --title "$title" --duration 1.2 --png-last "$state/$name.png" "$@" \
    >"$state/$name.json" 2>>"$state/probe.err"
}
rootshot() { import -window root "$state/$1.png"; }
# The root screenshot cropped to a summary's last geometry (logical = root
# pixels at Xft.dpi 96).
rootcrop() { # rootcrop <root.png> <summary.json> <out.png>
  local g; g=$(jq -r '.geometry_last.logical | map(round) | "\(.[2])x\(.[3])+\(.[0])+\(.[1])"' "$2")
  magick "$1" -crop "$g" +repage "$3"
}
differing() { # differing <a.png> <b.png> [region]
  probe compare --a "$1" --b "$2" ${3:+--region "$3"} | jq -r '.differing // -1'
}
pixel() { magick "$1" -format "%[pixel:p{$2,$3}]" info:; }
colours() { magick "$1" -format '%k' info:; }
wait_window() { # wait_window <title>
  for _ in $(seq 100); do
    probe list --backend x11 2>/dev/null | jq -e --arg t "$1" 'any(.[]; .title == $t)' >/dev/null && return 0
    sleep 0.2
  done
  return 1
}
keep() { cp "$state/$1.png" "$out/$1.png"; }

# ---- session 1: Xvfb 1600x1000, openbox, scale 1
"$root/scripts/x11/session.sh" start "$n" "$state/s1" openbox 1600x1000
# shellcheck disable=SC1091
source "$state/s1/env"
cat /proc/loadavg >"$out/loadavg.txt"
"$bin/iwr-stimulus" --title "Game X11" --size 800x500 --animate-fps 5 --cjk-font \
  --log "$state/game.jsonl" >"$state/game.log" 2>&1 &
pids+=($!)
check stimulus-mapped wait_window "Game X11"
wid=$(xdotool search --name '^Game X11$' | head -1)
sleep 2
# The tick strip (top-left, 18 cells of 12 px) changes between captures:
# comparisons leave out its rows.
skip=16

# One long session follows the window through everything below.
probe window --backend x11 --title "Game X11" --duration 26 --max-fps 30 \
  --ticks "$state/game.jsonl" --log "$out/follow-frames.jsonl" \
  >"$out/follow-summary.json" 2>"$state/follow.err" &
follow=$!
sleep 2

# 01: the window as captured equals the screen at the reported geometry.
snap 01-window "Game X11"; rootshot 01-root
rootcrop "$state/01-root.png" "$state/01-window.json" "$state/01-root-crop.png"
read -r w h < <(jq -r '.size_first | "\(.[0]) \(.[1])"' "$state/01-window.json")
check 01-size-800x500 test "$w x $h" = "800 x 500"
check 01-kind-window jq -e '.source_kind == "window" and .excludes_overlays == true' "$state/01-window.json"
check 01-not-blank test "$(colours "$state/01-window.png")" -gt 1000
d=$(differing "$state/01-window.png" "$state/01-root-crop.png" "0,$skip,$w,$((h - skip))")
echo "01 differing from root crop: $d" | tee "$out/01-compare.txt"
check 01-equals-screen-at-geometry test "$d" = 0
keep 01-window; keep 01-root

# 02: moved.
t_move=$(now_ms); xdotool windowmove "$wid" 120 140; sleep 1.2
snap 02-moved "Game X11"; rootshot 02-root
rootcrop "$state/02-root.png" "$state/02-moved.json" "$state/02-root-crop.png"
d=$(differing "$state/02-moved.png" "$state/02-root-crop.png" "0,$skip,$w,$((h - skip))")
echo "02 differing from root crop at the new geometry: $d" | tee "$out/02-compare.txt"
check 02-geometry-moved jq -e --slurpfile a "$state/01-window.json" \
  '.geometry_last.logical[0:2] != $a[0].geometry_last.logical[0:2]' "$state/02-moved.json"
check 02-equals-screen-at-new-geometry test "$d" = 0
keep 02-moved

# 03: resized.
t_resize=$(now_ms); xdotool windowsize "$wid" 640 400; sleep 2
snap 03-resized "Game X11"; rootshot 03-root
rootcrop "$state/03-root.png" "$state/03-resized.json" "$state/03-root-crop.png"
read -r w h < <(jq -r '.size_first | "\(.[0]) \(.[1])"' "$state/03-resized.json")
check 03-size-640x400 test "$w x $h" = "640 x 400"
d=$(differing "$state/03-resized.png" "$state/03-root-crop.png" "0,$skip,$w,$((h - skip))")
echo "03 differing from root crop: $d" | tee "$out/03-compare.txt"
check 03-equals-screen-at-geometry test "$d" = 0
keep 03-resized

# 04: covered by another window: the screen shows the cover, the window
# capture still shows the game.
"$bin/iwr-stimulus" --title "Cover" --size 900x600 --line "覆い隠すウィンドウです" --cjk-font \
  >"$state/cover.log" 2>&1 &
cover=$!; pids+=($cover)
check cover-mapped wait_window "Cover"
cid=$(xdotool search --name '^Cover$' | head -1)
read -r gx gy < <(jq -r '.geometry_last.logical | map(round) | "\(.[0]) \(.[1])"' "$state/03-resized.json")
xdotool windowmove "$cid" $((gx - 60)) $((gy - 60)); xdotool windowraise "$cid"
sleep 2; t_cover=$(now_ms)
rootshot 04-root-covered; snap 04-covered "Game X11"
rootcrop "$state/04-root-covered.png" "$state/04-covered.json" "$state/04-root-crop.png"
d_screen=$(differing "$state/04-covered.png" "$state/04-root-crop.png" "0,$skip,$w,$((h - skip))")
d_game=$(differing "$state/04-covered.png" "$state/03-resized.png" "0,$skip,$w,$((h - skip))")
total=$(( w * (h - skip) ))
printf '04 covered: capture vs screen at geometry differ in %s of %s px; capture vs the uncovered capture: %s\n' \
  "$d_screen" "$total" "$d_game" | tee "$out/04-compare.txt"
check 04-screen-shows-the-cover test "$d_screen" -gt $((total / 2))
check 04-capture-still-shows-the-game test "$d_game" = 0
keep 04-covered; keep 04-root-covered
sleep 1; t_uncover=$(now_ms); kill "$cover"; sleep 1

# 05: unmapped, then mapped again.
t_unmap=$(now_ms); xdotool windowunmap "$wid"; sleep 2.5
rootshot 05-root-unmapped; keep 05-root-unmapped
t_map=$(now_ms); xdotool windowmap "$wid"; sleep 2
snap 06-remapped "Game X11"; rootshot 06-root
rootcrop "$state/06-root.png" "$state/06-remapped.json" "$state/06-root-crop.png"
read -r w h < <(jq -r '.size_first | "\(.[0]) \(.[1])"' "$state/06-remapped.json")
d=$(differing "$state/06-remapped.png" "$state/06-root-crop.png" "0,$skip,$w,$((h - skip))")
echo "06 differing from root crop after the map: $d" | tee "$out/06-compare.txt"
check 06-equals-screen-after-map test "$d" = 0
keep 06-remapped

wait "$follow"
f=$out/follow-frames.jsonl s=$out/follow-summary.json
jq -n --argjson move "$t_move" --argjson resize "$t_resize" --argjson cover "$t_cover" \
  --argjson uncover "$t_uncover" --argjson unmap "$t_unmap" --argjson map "$t_map" \
  '{move: $move, resize: $resize, covered_from: $cover, covered_to: $uncover, unmap: $unmap, map: $map}' \
  >"$out/follow-times.json"
check follow-no-error jq -e '.error == null' "$s"
check follow-damage-covers-every-change jq -e '.damage_misses == 0' "$s"
check follow-pixmap-renamed-after-resize-and-map jq -e '.stats.pixmaps_named >= 3' "$s"
check follow-both-sizes jq -se 'map(.size) | (index([[800,500]]) != null) and (index([[640,400]]) != null)' "$f"
check follow-geometry-moved jq -se --argjson t "$t_move" \
  '(map(select(.wall_ms < $t)) | last.geometry.logical[0:2]) != (map(select(.wall_ms > $t + 1000)) | first.geometry.logical[0:2])' "$f"
# While covered, changed frames keep arriving and the tick strip advances.
check follow-live-while-covered jq -se --argjson a "$t_cover" --argjson b "$t_uncover" \
  '[.[] | select(.wall_ms > $a and .wall_ms < $b and .idle == false and .tick != null) | .tick] | unique | length >= 3' "$f"
# While unmapped, only idle repeats; after the map, a whole-window frame.
check follow-idle-while-unmapped jq -se --argjson a "$((t_unmap + 300))" --argjson b "$t_map" \
  '[.[] | select(.wall_ms > $a and .wall_ms < $b)] | (length >= 1) and all(.idle)' "$f"
check follow-full-frame-after-map jq -se --argjson t "$t_map" \
  '[.[] | select(.wall_ms > $t and .idle == false)] | first | .damage == [[0,0,.size[0],.size[1]]]' "$f"

# 07: root crop (the output) with a window of ours on top: masked.
"$bin/iwr-stimulus" --title "Overlay stand-in" --size 360x160 --line "別プロセスの窓" --cjk-font \
  >"$state/standin.log" 2>&1 &
standin=$!; pids+=($standin)
wait_window "Overlay stand-in"
sid=$(xdotool search --name '^Overlay stand-in$' | head -1)
xdotool windowmove "$sid" 1100 600; sleep 1.5
probe output --backend x11 --own-window 300,200,420,180,ff00ff --mask-pid "$standin" --duration 1.5 \
  --png-last "$state/07-output-masked.png" >"$state/07-output-masked.json" 2>>"$state/probe.err" &
op=$!
sleep 0.8; rootshot 07-root-unmasked; wait "$op"
probe output --backend x11 --duration 1.2 --png-last "$state/07-output-control.png" \
  >"$state/07-output-control.json" 2>>"$state/probe.err"
check 07-kind-output-not-excluding jq -e '.source_kind == "output" and .excludes_overlays == false' "$state/07-output-masked.json"
check 07-two-masks jq -e '.stats.masks_last == 2' "$state/07-output-masked.json"
check 07-geometry-is-the-output jq -e '.geometry_last.logical == [0,0,1600,1000] and .geometry_last.output == "screen"' "$state/07-output-masked.json"
echo "own window centre on screen: $(pixel "$state/07-root-unmasked.png" 510 290), in the capture: $(pixel "$state/07-output-masked.png" 510 290)" | tee "$out/07-probes.txt"
check 07-own-window-on-screen test "$(pixel "$state/07-root-unmasked.png" 510 290)" = "srgb(255,0,255)"
check 07-own-window-masked test "$(pixel "$state/07-output-masked.png" 510 290)" = "srgb(0,0,0)"
read -r sx sy < <(xwininfo -id "$sid" | awk '/Absolute upper-left X/ {x=$NF} /Absolute upper-left Y/ {y=$NF} END {print x, y}')
echo "stand-in centre ($((sx + 180)),$((sy + 80))): capture $(pixel "$state/07-output-masked.png" $((sx + 180)) $((sy + 80))), control capture $(pixel "$state/07-output-control.png" $((sx + 180)) $((sy + 80)))" | tee -a "$out/07-probes.txt"
check 07-other-process-masked test "$(pixel "$state/07-output-masked.png" $((sx + 180)) $((sy + 80)))" = "srgb(0,0,0)"
check 07-control-shows-it test "$(pixel "$state/07-output-control.png" $((sx + 180)) $((sy + 80)))" != "srgb(0,0,0)"
# Outside the masks the capture is the screen (the game's tick strip aside).
d=$(differing "$state/07-output-masked.png" "$state/07-root-unmasked.png" "0,600,1000,400")
echo "07 output vs screen in 0,600 1000x400 (no masks there): $d" | tee -a "$out/07-probes.txt"
check 07-output-equals-screen-outside-masks test "$d" = 0
keep 07-output-masked; keep 07-root-unmasked
kill "$standin"

# 08: a mini game (iwr-novel, autoplay) through window capture.
"$bin/iwr-novel" --title "Novel X11" --size 960x600 --autoplay --hold 4000 --seed 7 \
  --log "$state/novel.jsonl" >"$state/novel.log" 2>&1 &
pids+=($!)
check novel-mapped wait_window "Novel X11"
sleep 3
snap 08-novel "Novel X11"; rootshot 08-root
rootcrop "$state/08-root.png" "$state/08-novel.json" "$state/08-root-crop.png"
read -r w h < <(jq -r '.size_first | "\(.[0]) \(.[1])"' "$state/08-novel.json")
d=$(differing "$state/08-novel.png" "$state/08-root-crop.png")
echo "08 novel: ${w}x${h}, differing from root crop: $d" | tee "$out/08-compare.txt"
check 08-novel-not-blank test "$(colours "$state/08-novel.png")" -gt 500
# The game animates (typewriter, held title card): allow a few changed pixels.
check 08-novel-equals-screen test "$d" -lt $(( w * h / 100 ))
keep 08-novel

# 10: the pipeline (capture auto, window any, dialogue region, real OCR, echo
# translator) through crates/pipeline/examples/live.rs, acting as the overlay.
# The newest window is the topmost, so `Any` picks it.
"$bin/iwr-stimulus" --title "Pipeline X11" --size 800x500 --line "今日は雨が降っています" --cjk-font \
  >"$state/pipeline-stim.log" 2>&1 &
pids+=($!)
check pipeline-stimulus-mapped wait_window "Pipeline X11"
sleep 2
snap 10-pipeline-window "Pipeline X11"
IWR_NO_HOTKEYS=1 IWR_NO_SETUP=1 IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models} \
  timeout 120 "$bin/examples/live" --out "$state/10-pipeline" --capture auto --seconds 20 \
  >"$state/10-live.log" 2>&1
pl=$state/10-pipeline.pipeline.jsonl; ov=$state/10-pipeline.overlay.jsonl
check 10-capture-is-x11-window jq -se 'any(.[]; .event == "capture_started" and .backend == "x11"
  and .source == "window" and .window.title == "Pipeline X11")' "$pl"
check 10-geometry-from-x11 jq -se --slurpfile s "$state/10-pipeline-window.json" \
  'any(.[]; .event == "geometry" and .provider == "x11"
   and ([.logical.x, .logical.y, .logical.width, .logical.height] == $s[0].geometry_last.logical))' "$pl"
check 10-line-read jq -se 'any(.[]; .command.cmd == "line" and .command.source == "今日は雨が降っています")' "$ov"
check 10-translated jq -se 'any(.[]; .command.cmd == "done")' "$ov"
cp "$pl" "$out/10-pipeline.pipeline.jsonl"; cp "$ov" "$out/10-pipeline.overlay.jsonl"
keep 10-pipeline-window

"$root/scripts/x11/session.sh" stop "$state/s1"

# ---- session 2: Xft.dpi 192 (scale 2)
m=$((n + 1))
"$root/scripts/x11/session.sh" start "$m" "$state/s2" openbox 2400x1600 192
# shellcheck disable=SC1091
source "$state/s2/env"
"$bin/iwr-stimulus" --title "Game HiDPI" --size 800x500 --cjk-font >"$state/hidpi.log" 2>&1 &
pids+=($!)
check hidpi-mapped wait_window "Game HiDPI"
sleep 2
hid=$(xdotool search --name '^Game HiDPI$' | head -1)
snap 09-hidpi "Game HiDPI"
read -r ax ay < <(xwininfo -id "$hid" | awk '/Absolute upper-left X/ {x=$NF} /Absolute upper-left Y/ {y=$NF} END {print x, y}')
read -r ww wh < <(xwininfo -id "$hid" | awk '/Width:/ {w=$NF} /Height:/ {h=$NF} END {print w, h}')
jq --argjson x "$ax" --argjson y "$ay" --argjson w "$ww" --argjson h "$wh" \
  '{root_pixels: [$x, $y, $w, $h], frame: .size_first, geometry: .geometry_last}' "$state/09-hidpi.json" \
  | tee "$out/09-hidpi.json"
check 09-scale-2 jq -e '.geometry_last.scale == [2,2]' "$state/09-hidpi.json"
check 09-logical-is-pixels-over-2 jq -e --argjson x "$ax" --argjson y "$ay" --argjson w "$ww" --argjson h "$wh" \
  '.geometry_last.logical == [$x / 2, $y / 2, $w / 2, $h / 2]' "$state/09-hidpi.json"
check 09-output-logical jq -e '.geometry_last.output == "screen"' "$state/09-hidpi.json"
keep 09-hidpi

for j in 01-window 02-moved 03-resized 04-covered 06-remapped 07-output-masked 07-output-control 08-novel 09-hidpi 10-pipeline-window; do
  cp "$state/$j.json" "$out/$j.json"
done
printf '%s\n' "${results[@]}" >"$out/results.json"
echo "$(grep -c '"pass":true' "$out/results.json") passed, $(grep -c '"pass":false' "$out/results.json") failed"
exit $fail
