#!/usr/bin/env bash
set -u
cd /home/user/dev/iwannaread-wt/followups
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome; bin=$PWD/.cache/new-bin2
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing"; exit 2;; esac
game='global.get_window_actors().map(a => a.meta_window).filter(w => w.title == "iwr-novel")'
scripts/gnome/eval.sh "$st" "$game.map(w => { w.unmake_fullscreen(); w.move_resize_frame(true, 200, 150, 1120, 700); return 1; })" >/dev/null
sleep 5
g=900000000000000
"$bin/iwannaread" ctl line $g "灯台守の手紙" >/dev/null; "$bin/iwannaread" ctl delta $g "The lighthouse keeper's letter" >/dev/null; "$bin/iwannaread" ctl done $g >/dev/null
sleep 1.5
"$bin/iwannaread" ctl status > "$out/status-note.json" 2>&1
scripts/gnome/input.sh "$st" move 1914 1074 >/dev/null
scripts/gnome/shot.sh "$st" "$out/09-unplaced-note-after-a-line.png"
jq -c '{display, unplaced: (.unplaced != null), badge, panel}' "$out/status-note.json"
# Stop everything this run started.
kill "$(cat "$out/app.pid")" "$(cat "$out/game.pid")" 2>/dev/null
sleep 1
spikes/capture/portal-persist/scripts/portals.sh stop "$st" >/dev/null 2>&1
scripts/gnome/session.sh stop "$st" >/dev/null 2>&1
echo stopped
