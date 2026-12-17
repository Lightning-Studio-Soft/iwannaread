#!/usr/bin/env bash
set -u
cd /home/user/dev/iwannaread-wt/followups
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing"; exit 2;; esac
scripts/gnome/input.sh "$st" click 900 488 >/dev/null; sleep 1.2
scripts/gnome/shot.sh "$st" "$out/03-picker-window-tab.png"
magick "$out/03-picker-window-tab.png" -crop 660x500+630+306 +repage "$out/03-picker-window-crop.png"
