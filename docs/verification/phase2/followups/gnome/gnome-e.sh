#!/usr/bin/env bash
set -u
cd /home/user/dev/iwannaread-wt/followups
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome; bin=$PWD/.cache/new-bin2
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing"; exit 2;; esac
ev() { scripts/gnome/eval.sh "$st" "$1"; }
game='global.get_window_actors().map(a => a.meta_window).filter(w => w.title == "iwr-novel")'
ev "$game.map(w => { w.unmake_fullscreen(); w.move_resize_frame(true, 200, 150, 1120, 700); return w.get_frame_rect().width; })"
sleep 5
"$bin/iwannaread" ctl status > "$out/status-windowed.json" 2>&1
scripts/gnome/input.sh "$st" move 1914 1074 >/dev/null
scripts/gnome/shot.sh "$st" "$out/05-windowed-unplaced-badge.png"
# Wait for the next translated line, which clears the badge: the note must stay.
n0=$(grep -c '"event":"translation"' "$out/pipeline.jsonl")
for _ in $(seq 60); do [ "$(grep -c '"event":"translation"' "$out/pipeline.jsonl")" -gt "$n0" ] && break; sleep 0.5; done
sleep 1.5
"$bin/iwannaread" ctl status > "$out/status-windowed-next-line.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/06-windowed-next-line-note.png"
"$bin/iwannaread" ctl mirror-unplaced > "$out/ctl-mirror.txt" 2>&1
sleep 6
"$bin/iwannaread" ctl status > "$out/status-mirror.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/07-mirror.png"
ev "$game.map(w => { w.make_fullscreen(); return 1; })"
sleep 6
"$bin/iwannaread" ctl status > "$out/status-fullscreen-again.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/08-fullscreen-again.png"
grep -E '"event":"(geometry|game_unplaced|game_placed|mirror_unplaced|mirror_unplaced_ended)"' "$out/pipeline.jsonl" | cut -c1-260
for f in windowed windowed-next-line mirror fullscreen-again; do echo "$f: $(jq -c '{display, unplaced: (.unplaced != null), external, badge, blocks: (.blocks|length)}' "$out/status-$f.json" 2>/dev/null)"; done
cat "$out/ctl-mirror.txt"
