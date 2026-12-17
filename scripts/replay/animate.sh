#!/usr/bin/env bash
# Turn one screenshot into a moving, noisy capture-card clip for
# `cargo run -p iwr-pipeline --example replay`: a glow drifting across the
# screen (an animated menu background), bars that jump like an equalizer, and
# fresh noise in every frame, saved as JPEG the way an MJPEG card delivers it.
#
#   scripts/replay/animate.sh SCREENSHOT OUT_DIR [FRAMES] [EQ=x,y,w,h in 1920x1080]
#
# Game screenshots are the game's art: keep SCREENSHOT and OUT_DIR under
# .cache/ and never commit them.
set -euo pipefail
src=$1 out=$2 n=${3:-60} eq=${4:-205,515,570,100}
mkdir -p "$out"
IFS=, read -r ex ey ew eh <<<"$eq"
base=$out/.base.png
magick "$src" -resize '1920x1080!' "$base"
for ((i = 0; i < n; i++)); do
  # The glow: a soft white disc moving left to right and back.
  gx=$(( (i * 1920 * 2 / n) % 3840 )); [ "$gx" -gt 1920 ] && gx=$((3840 - gx))
  bars=""
  for ((b = 0; b < 24; b++)); do
    bh=$(( (RANDOM % eh) + 4 ))
    x0=$((ex + b * ew / 24)); x1=$((x0 + ew / 24 - 4))
    bars+=" rectangle $x0,$((ey + eh - bh)) $x1,$((ey + eh))"
  done
  magick "$base" \
    \( -size 1920x1080 xc:none -fill 'rgba(255,255,255,0.35)' -draw "circle $gx,540 $((gx + 360)),540" -blur 0x80 \) \
    -compose screen -composite \
    -fill 'rgba(80,255,120,0.9)' -draw "$bars" \
    -attenuate 0.6 +noise Gaussian -quality 80 \
    "$(printf '%s/frame-%03d.jpg' "$out" "$i")"
done
rm -f "$base"
echo "$n frames in $out"
