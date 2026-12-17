#!/usr/bin/env bash
# Second screenshot match for the phases the plain one can't place: on a
# scale-2 output the screenshot is in buffer pixels while the game (not
# HiDPI-aware) sends logical-size frames, and a window partly off its output
# is cut in the screenshot. Both are matched again in logical units: the
# screenshot scaled down by the output's scale, the frame cropped to the part
# on that output (sway's rectangle) and scaled to logical. Writes
# NN-tag-locate-logical.json and adds .ncc_logical_match to NN-tag.phase.json:
# {score, crop, origin}, origin being the content's global logical origin the
# match implies. Run inside `nix develop` after sway-live.sh:
#   bash docs/verification/phase2/geometry/locate-logical.sh <out-dir>
set -uo pipefail
out=${1:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
tmp=$root/.cache/tmp/locate-logical; mkdir -p "$tmp/iwr-rt-offline"
for f in "$out"/*.phase.json; do
  b=${f%.phase.json}
  read -r s ox oy ow oh cx cy cw ch fw fh < <(jq -r '[.output_scale, .output_rect.x, .output_rect.y,
      .output_rect.width, .output_rect.height, .sway_content[], .frame_size[]] | map(tostring) | join(" ")' "$f")
  # The visible part of the content on its output, global logical.
  read -r vx0 vy0 vx1 vy1 < <(awk -v ox="$ox" -v oy="$oy" -v ow="$ow" -v oh="$oh" -v cx="$cx" -v cy="$cy" \
    -v cw="$cw" -v ch="$ch" 'function mx(a,b){return a>b?a:b} function mn(a,b){return a<b?a:b}
    BEGIN{print mx(cx,ox), mx(cy,oy), mn(cx+cw,ox+ow), mn(cy+ch,oy+oh)}')
  crop=$(awk -v a="$vx0" -v b="$vy0" -v c="$vx1" -v d="$vy1" -v cx="$cx" -v cy="$cy" -v kx="$(awk -v f="$fw" -v c="$cw" 'BEGIN{print f/c}')" \
    -v ky="$(awk -v f="$fh" -v c="$ch" 'BEGIN{print f/c}')" 'BEGIN{printf "%dx%d+%d+%d", (c-a)*kx, (d-b)*ky, (a-cx)*kx, (b-cy)*ky}')
  pct=$(awk -v c="$cw" -v f="$fw" 'BEGIN{printf "%.4f", 100*c/f}')
  magick "$b-frame.png" -crop "$crop" +repage -resize "$pct%" "$tmp/frame.png"
  magick "$b-screen.png" -resize "$(awk -v s="$s" 'BEGIN{printf "%.4f", 100/s}')%" "$tmp/screen.png"
  # Offline image work: no compositor, no bus; the probe only wants a harness-like runtime dir.
  XDG_RUNTIME_DIR=$tmp/iwr-rt-offline WAYLAND_DISPLAY= DISPLAY= DBUS_SESSION_BUS_ADDRESS= \
    "$root/target/debug/iwr-capture-probe" locate --screen "$tmp/screen.png" --window "$tmp/frame.png" \
    >"$b-locate-logical.json" 2>/dev/null
  jq --slurpfile l "$b-locate-logical.json" --arg crop "$crop" \
    --argjson off "[$(awk -v a="$vx0" -v cx="$cx" 'BEGIN{print a-cx}'), $(awk -v b="$vy0" -v cy="$cy" 'BEGIN{print b-cy}')]" '
    .ncc_logical_match = (if $l[0].x == null then null else
      {score: $l[0].ncc, crop: $crop,
       origin: [.output_rect.x + $l[0].x - $off[0], .output_rect.y + $l[0].y - $off[1]]} end)' "$f" >"$tmp/p.json" \
    && mv "$tmp/p.json" "$f"
  echo "$(basename "$b"): crop $crop $(jq -c '.ncc_logical_match | [.score, .origin]' "$f") sway $(jq -c '.sway_content[0:2]' "$f")"
done
