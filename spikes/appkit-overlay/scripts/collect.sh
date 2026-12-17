#!/usr/bin/env bash
# Copy one S6 run back from the Mac into docs/verification/phase1/s6-appkit/<name>/,
# add the zoomed Retina crop and the labelled overview, and optimise the PNGs.
# Run on Linux from the repo root:
#   nix develop -c spikes/appkit-overlay/scripts/collect.sh <name> [dest-name]
set -euo pipefail
NAME=${1:?run name}
MAC=${IWR_MAC:?set IWR_MAC to the Mac as user@host}
DST=docs/verification/phase1/s6-appkit/${2:-$NAME}
FONT=$(fc-match -f '%{file}' 'DejaVu Sans')
rm -rf "$DST"
mkdir -p "$DST"
ssh -o BatchMode=yes "$MAC" "cd ~/iwannaread-phase0/spikes/appkit-overlay && bash scripts/mac.sh pack $NAME" | tar -xf - -C "$DST"
rm -f "$DST"/._*   # AppleDouble files, if a macOS tar adds them
# Every evidence file carries the spike's prefix.
for f in "$DST"/*; do
    b=$(basename "$f")
    [[ $b == s6-appkit-* ]] || mv "$f" "$DST/s6-appkit-$b"
done

# Window captures (00-04, 07) can show a few pixels of whatever is behind the
# test window's rounded corners, or beside it when the window sat short of the
# capture rectangle (attended1 showed text from another window there). Grey
# out everything outside the window, so nothing of the user's desktop is
# committed. The window is found by the test app's own blue.
blue_span() { # blue_span <file> <crop> <x|y>: first and last app-blue index
    magick "$1" -crop "$2" +repage -depth 8 txt:- | awk -F'[,:() ]+' -v ax="$3" '
        NR > 1 && $3 >= 70 && $3 <= 95 && $4 >= 105 && $4 <= 132 && $5 >= 160 && $5 <= 190 {
            i = (ax == "x") ? $1 : $2; if (first == "") first = i; last = i }
        END { print first, last }'
}
for f in "$DST"/s6-appkit-0[0-4]-*.png "$DST"/s6-appkit-07-*.png; do
    [[ -f $f ]] || continue
    read -r w h < <(magick identify -format '%w %h\n' "$f")
    read -r x0 x1 < <(blue_span "$f" "${w}x1+0+$((h / 4))" x)
    read -r y0 y1 < <(blue_span "$f" "1x${h}+$((w * 7 / 8))+0" y)
    if [[ -z ${x0:-} || -z ${y0:-} ]]; then echo "mask: no window in $f; removed" >&2; rm -f "$f"; continue; fi
    # Reset -compose before -flatten: left at CopyOpacity it greys the picture.
    magick "$f" \( -size "${w}x${h}" xc:black -fill white -draw "roundrectangle $x0,$y0 $((x1 + 2)),$((y1 + 2)) 48,48" \) \
        -alpha off -compose CopyOpacity -composite -compose Over -background '#808080' -flatten \
        -type TrueColor "PNG24:$f"
    [[ $(magick "$f" -format '%[pixel:p{0,0}]' info:) == "srgb(128,128,128)" ]] || {
        echo "mask: corner of $f not grey; removed" >&2; rm -f "$f"; }
    echo "masked $(basename "$f"): window $x0,$y0-$((x1 + 2)),$((y1 + 2))"
done

geo=$(jq -c 'select(.kind=="geometry").data' "$DST/s6-appkit-results.jsonl")
scale=$(jq .scale <<<"$geo")
read -r tx ty < <(jq -r '.target[0:2]|map(tostring)|join(" ")' <<<"$geo")
read -r px py < <(jq -r '.panel[0:2]|map(tostring)|join(" ")' <<<"$geo")

# Retina: both text lines at 2x, magnified 3x with nearest-neighbour so
# individual device pixels stay visible.
src=$DST/s6-appkit-01-reading-over-window.png
if [[ -f $src ]]; then
    cx=$(( (px - tx + 14) * scale )); cy=$(( (py - ty + 24) * scale ))
    magick "$src" -crop "$((270 * scale))x$((76 * scale))+$cx+$cy" +repage -filter point -resize 300% \
        "$DST/s6-appkit-08-retina-zoom.png"
fi

# Overview: the key frames, each labelled.
tiles=()
label() { # file label
    [[ -f $1 ]] || return 0
    local out
    out=$(mktemp --suffix=.png)
    magick "$1" -resize 640x -background '#202020' -fill white -font "$FONT" -pointsize 17 \
        -gravity north -splice 0x30 -annotate +0+6 "$2" "$out"
    tiles+=("$out")
}
label "$DST/s6-appkit-00-target-only.png" "00 test app alone (baseline)"
label "$DST/s6-appkit-01-reading-over-window.png" "01 Reading: click-through panel"
label "$DST/s6-appkit-02-arrange.png" "02 Arrange: takes the mouse, never key"
label "$DST/s6-appkit-03-after-drag.png" "03 after a drag of +150,-60 pt"
label "$DST/s6-appkit-05-reading-over-fullscreen.png" "05 Reading over a full-screen app"
label "$DST/s6-appkit-06-arrange-over-fullscreen.png" "06 Arrange over a full-screen app"
label "$DST/s6-appkit-07-metal-reading.png" "07 CAMetalLayer content, Reading"
label "$DST/s6-appkit-04-sharing-none.png" "04 sharingType = none, via screencapture"
if (( ${#tiles[@]} )); then
    magick montage "${tiles[@]}" -tile 4x -geometry +6+6 -background '#101010' "$DST/s6-appkit-overview.png"
    rm -f "${tiles[@]}"
fi
oxipng -q -o 3 --strip safe "$DST"/*.png 2>/dev/null || true
du -sh "$DST"
ls "$DST"
