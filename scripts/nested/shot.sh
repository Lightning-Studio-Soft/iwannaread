#!/usr/bin/env bash
# Screenshot an isolated session started by session.sh.
#   scripts/nested/shot.sh <state-dir> <out.png>
# Xvfb-nested compositors are captured from the Xvfb framebuffer and cropped to
# the compositor window; headless sway is captured with grim, and Hyprland with
# grim through its own screencopy (not through the labwc host).
set -euo pipefail
state=${1:?state dir}; out=${2:?out.png}
# shellcheck disable=SC1091
source "$state/env"
case "$COMPOSITOR" in
sway | hyprland)
  grim "$out"
  ;;
cosmic | niri | kwin)
  # The nested compositor's window is the largest top-level on the Xvfb screen.
  geo=$(DISPLAY=$IWR_XVFB_DISPLAY xwininfo -root -children | awk '/^ +0x/ {
          for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+x[0-9]+\+/) { split($i, g, /[x+]/); a = g[1] * g[2];
          if (a > best) { best = a; geom = $i } } } END { print geom }')
  if [ -n "$geo" ]; then
    w=${geo%%x*}; rest=${geo#*x}; h=${rest%%+*}
    import -display "$IWR_XVFB_DISPLAY" -window root -crop "${w}x${h}+0+0" +repage "$out"
  else
    import -display "$IWR_XVFB_DISPLAY" -window root "$out"
  fi
  ;;
*) echo "no screenshot method for $COMPOSITOR" >&2; exit 2 ;;
esac
