#!/usr/bin/env bash
set -u
cd /home/user/dev/iwannaread-wt/followups
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome; bin=$PWD/.cache/new-bin2
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing"; exit 2;; esac
scripts/gnome/input.sh "$st" click 760 604 >/dev/null; sleep 0.8
scripts/gnome/input.sh "$st" click 1245 329 >/dev/null
sleep 8
scripts/gnome/input.sh "$st" move 1914 1074 >/dev/null
"$bin/iwannaread" ctl status > "$out/status-fullscreen.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/04-fullscreen-shared.png"
grep -E '"event":"(capture_started|geometry|game_unplaced|warning|game_placed)"' "$out/pipeline.jsonl" | cut -c1-400
jq -c '{display, unplaced, game_rect, panel, badge}' "$out/status-fullscreen.json" 2>/dev/null || head -c 400 "$out/status-fullscreen.json"
