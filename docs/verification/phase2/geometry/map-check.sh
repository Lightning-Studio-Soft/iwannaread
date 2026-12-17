#!/usr/bin/env bash
# Frame::to_logical against the screenshot: for every phase, the box over the
# lower half of the captured frame (frame pixels, over the dialogue box) is
# cut out of the frame and
# found again (NCC) in the screenshot of its output, scaled to logical units.
# The place it is found must be where Frame::to_logical put it. Adds
# .map_match {score, found, expected} to NN-tag.phase.json. Run inside
# `nix develop` after a sway-*-live.sh that used sway-lib.sh's sample:
#   bash docs/verification/phase2/geometry/map-check.sh <out-dir>
set -uo pipefail
out=${1:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
tmp=$root/.cache/tmp/map-check; mkdir -p "$tmp/iwr-rt-offline"
for f in "$out"/*.phase.json; do
  b=${f%.phase.json}
  jq -e '.map_box_logical != null' "$f" >/dev/null || { echo "$(basename "$b"): no mapped box"; continue; }
  read -r s bx by bw bh < <(jq -r '[.output_scale, .map_box[]] | map(tostring) | join(" ")' "$f")
  magick "$b-frame.png" -crop "${bw}x${bh}+${bx}+${by}" +repage "$tmp/box.png"
  # The frame's own pixels per logical unit: the box is resized to logical.
  k=$(jq -r '(.frame_size[0] / .sway_content[2]) | tostring' "$f")
  magick "$tmp/box.png" -resize "$(awk -v k="$k" 'BEGIN{printf "%.4f", 100/k}')%" "$tmp/box-l.png"
  magick "$b-screen.png" -resize "$(awk -v s="$s" 'BEGIN{printf "%.4f", 100/s}')%" "$tmp/screen-l.png"
  XDG_RUNTIME_DIR=$tmp/iwr-rt-offline WAYLAND_DISPLAY= DISPLAY= DBUS_SESSION_BUS_ADDRESS= \
    "$root/target/debug/iwr-capture-probe" locate --screen "$tmp/screen-l.png" --window "$tmp/box-l.png" \
    >"$b-map-locate.json" 2>/dev/null
  jq --slurpfile l "$b-map-locate.json" '
    .map_match = (if $l[0].x == null then null else
      {score: $l[0].ncc,
       found: [.output_rect.x + $l[0].x, .output_rect.y + $l[0].y],
       expected: .map_box_logical[0:2]} end)' "$f" >"$tmp/p.json" && mv "$tmp/p.json" "$f"
  echo "$(basename "$b"): box $bx,$by,$bw,$bh $(jq -c '.map_match' "$f")"
done
