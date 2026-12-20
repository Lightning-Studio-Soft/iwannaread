#!/usr/bin/env bash
# Run one e2e test on every harness compositor in parallel and collect the
# evidence. Run inside `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/all.sh <overlay|area> [out-dir]
#     default out-dir: docs/verification/phase1/<test>
#
# `area` also runs on "sway2": headless sway with two monitors.
# IWR_E2E_OVERVIEW_ONLY=1 only rebuilds summary.md and overview.png from an
# earlier run.
#
# Client rendering per compositor (a harness detail, not a product limit):
#   cosmic, kwin, sway  GPU (wgpu/Vulkan on the host GPU).
#   niri                software GL. Nested niri renders with llvmpipe and cannot
#                       import the GPU clients' dmabufs, so it stops responding.
#   hyprland            GPU, GPU mode only: nested Hyprland needs a host with
#                       dmabuf on a render node, so it cannot run without a GPU.
# Never use ICED_BACKEND=tiny-skia for the overlay: softbuffer presents an
# alpha-less XRGB buffer, so the transparent overlay paints the game black.
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
test=${1:?test: overlay or area}
out=${2:-$root/docs/verification/phase1/$test}
mkdir -p "$out"
case $test in
overlay) base=100 frames=(01 02 03 07)
  caption="1  Reading: click-through            2  Arrange: grip clicked            3  After a client-side drag            4  Cover: on the dialogue box" ;;
area) base=120 frames=(04 05 06 07)
  caption="1  Picker: area selected            2  In place: same position and shape            3  In place, Arrange            4  Translated copy" ;;
*) echo "unknown test $test" >&2; exit 2 ;;
esac
# IWR_E2E_BASE=N runs on displays N+1.. instead (parallel agents each have a range).
base=${IWR_E2E_BASE:-$base}

run() { # run <name> <compositor> <display> [env...]
  local name=$1 comp=$2 disp=$3; shift 3
  rm -rf "${out:?}/$name"
  env "$@" "$root/scripts/e2e/$test.sh" "$comp" "$disp" "$out/$name" >"$out/$name.log" 2>&1
  echo "$name: exit $?"
}

# IWR_E2E_SOFTWARE=1: no GPU at all (CI runners). Every client renders with
# software GL and sway uses its pixman renderer. All the rendering is then on the
# CPU, so only half as many sessions as there are cores run at once (two on a
# 4-core runner); more of them miss the overlay's own timeouts.
names="cosmic niri kwin sway"
max=99
[ "${IWR_E2E_SOFTWARE:-0}" = 1 ] && max=$((($(nproc) + 1) / 2))
start() { # run in the background once there is room
  while [ "$(jobs -rp | wc -l)" -ge "$max" ]; do wait -n; done
  run "$@" &
}
if [ "${IWR_E2E_OVERVIEW_ONLY:-0}" = 1 ]; then run() { :; }; fi
if [ "${IWR_E2E_SOFTWARE:-0}" = 1 ]; then
  sw=(WGPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1)
  start cosmic cosmic $((base + 1)) "${sw[@]}"
  start niri niri $((base + 2)) "${sw[@]}"
  start kwin kwin $((base + 3)) "${sw[@]}"
  start sway sway $((base + 4)) "${sw[@]}" WLR_RENDERER=pixman
else
  start cosmic cosmic $((base + 1))
  start niri niri $((base + 2)) WGPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1
  start kwin kwin $((base + 3))
  start sway sway $((base + 4))
  start hyprland hyprland $((base + 5))
  names="$names hyprland"
fi
if [ "$test" = area ]; then
  start sway2 sway $((base + 6)) IWR_SWAY_OUTPUTS=2
  names="$names sway2"
fi
wait

fail=0
{
  echo "| Compositor | Passed | Failed |"
  echo "|---|---|---|"
  for c in $names; do
    p=$(jq '[.checks[] | select(.pass)] | length' "$out/$c/results.json" 2>/dev/null || echo 0)
    f=$(jq '[.checks[] | select(.pass | not)] | length' "$out/$c/results.json" 2>/dev/null || echo "?")
    [ "$f" = 0 ] || fail=1
    echo "| $c | $p | $f |"
  done
} >"$out/summary.md"   # not a pipe: fail=1 must survive the group
cat "$out/summary.md"

# One labelled overview image: a row per compositor, a column per state.
font=$(fc-match -f '%{file}' "DejaVu Sans")
rows=()
for c in $names; do
  files=()
  for f in "${frames[@]}"; do
    m=$(ls "$out/$c/$f"-*.png 2>/dev/null | head -n1)
    [ -n "$m" ] && files+=("$m")
  done
  [ ${#files[@]} = ${#frames[@]} ] || continue
  # Two-monitor screenshots are wide; scale them into the same cell.
  montage "${files[@]}" -background "#20232a" -resize 400x250 -gravity center -extent 400x250 \
    -tile "${#frames[@]}x1" -geometry +3+3 "$out/.row.png"
  magick "$out/.row.png" -gravity west -background "#20232a" -splice 110x0 -font "$font" -fill white \
    -pointsize 22 -annotate +12+0 "$c" "$out/.row-$c.png"
  rows+=("$out/.row-$c.png")
done
if [ ${#rows[@]} -gt 0 ]; then
  magick "${rows[@]}" -background "#20232a" -append "$out/.body.png"
  w=$(magick identify -format %w "$out/.body.png")
  magick -size "${w}x44" xc:"#20232a" -font "$font" -fill white -pointsize 18 -gravity west \
    -annotate +125+0 "$caption" "$out/.title.png"
  magick "$out/.title.png" "$out/.body.png" -append -depth 8 "$out/overview.png"
  rm -f "$out"/.row*.png "$out/.body.png" "$out/.title.png"
fi
# Committed evidence: shrink the PNGs losslessly (about 30%).
if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q -r "$out"; fi
exit $fail
