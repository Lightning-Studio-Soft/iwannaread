#!/usr/bin/env bash
set -u
cd /home/user/dev/iwannaread-wt/followups
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing"; exit 2;; esac
scripts/gnome/eval.sh "$st" 'global.get_window_actors().map(a => a.meta_window).filter(w => w.get_wm_class() == "xdg-desktop-portal-gnome").map(w => { w.raise(); w.activate(global.get_current_time()); return w.title; })'
sleep 1
scripts/gnome/shot.sh "$st" "$out/02-picker-raised.png"
magick "$out/02-picker-raised.png" -crop 660x500+630+306 +repage "$out/02-picker-crop.png"
