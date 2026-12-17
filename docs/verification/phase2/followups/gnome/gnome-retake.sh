#!/usr/bin/env bash
# Retake of the GNOME "Translated copy" shot with the current wording; also logs the geometry events across fullscreen -> windowed (item 1, live).
set -u
cd /home/user/dev/iwannaread-wt/followups
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome2; mkdir -p "$out" .cache/sessions
bin=$PWD/target/release
scripts/gnome/session.sh start 307 "$st" > "$out/session.log" 2>&1 || { echo "session failed"; tail -5 "$out/session.log"; exit 1; }
spikes/capture/portal-persist/scripts/portals.sh start gnome "$st" "$st/persist" > "$out/portals.log" 2>&1 || { echo "portals failed"; tail -5 "$out/portals.log"; scripts/gnome/session.sh stop "$st"; exit 1; }
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt307) ;; *) echo "refusing $XDG_RUNTIME_DIR"; exit 2;; esac
case "${DBUS_SESSION_BUS_ADDRESS:-}" in ""|*/run/user/*) echo "refusing bus"; exit 2;; esac
stop() {
  kill "$(cat "$out/app.pid" 2>/dev/null)" "$(cat "$out/game.pid" 2>/dev/null)" 2>/dev/null
  sleep 1
  spikes/capture/portal-persist/scripts/portals.sh stop "$st" >/dev/null 2>&1
  scripts/gnome/session.sh stop "$st" >/dev/null 2>&1
  echo stopped
}
trap stop EXIT
nohup "$bin/iwr-novel" --fullscreen --autoplay --hold 600000 --title "iwr-novel" --log "$out/game.jsonl" > "$out/game.stderr" 2>&1 &
echo $! > "$out/game.pid"
sleep 6
export IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_MODELS_DIR=/home/user/dev/iwannaread/.cache/models
nohup "$bin/iwannaread" run --capture portal --translator echo --tm off --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl" > "$out/app.stderr" 2>&1 &
echo $! > "$out/app.pid"
for _ in $(seq 40); do scripts/gnome/windows.sh "$st" 2>/dev/null | grep -q xdg-desktop-portal-gnome && break; sleep 0.5; done
sleep 1.5
ev() { scripts/gnome/eval.sh "$st" "$1"; }
ev 'global.get_window_actors().map(a => a.meta_window).filter(w => w.get_wm_class() == "xdg-desktop-portal-gnome").map(w => { w.raise(); w.activate(global.get_current_time()); return w.title; })'
sleep 1
scripts/gnome/input.sh "$st" click 900 488 >/dev/null; sleep 1.2
scripts/gnome/shot.sh "$st" "$out/01-picker-window-tab.png"
scripts/gnome/input.sh "$st" click 760 604 >/dev/null; sleep 0.8
scripts/gnome/input.sh "$st" click 1245 329 >/dev/null
sleep 8
scripts/gnome/input.sh "$st" move 1914 1074 >/dev/null
"$bin/iwannaread" ctl status > "$out/status-fullscreen.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/02-fullscreen.png"
game='global.get_window_actors().map(a => a.meta_window).filter(w => w.title == "iwr-novel")'
ev "$game.map(w => { w.unmake_fullscreen(); w.move_resize_frame(true, 200, 150, 1120, 700); return w.get_frame_rect().width; })"
for _ in $(seq 40); do grep -q '"event":"game_unplaced"' "$out/pipeline.jsonl" && break; sleep 0.25; done
sleep 1
"$bin/iwannaread" ctl status > "$out/status-windowed.json" 2>&1
"$bin/iwannaread" ctl mirror-unplaced > "$out/ctl-mirror.txt" 2>&1
sleep 6
"$bin/iwannaread" ctl status > "$out/status-mirror.json" 2>&1
scripts/gnome/input.sh "$st" move 1914 1074 >/dev/null
scripts/gnome/shot.sh "$st" "$out/03-windowed-unplaced-mirror.png"
grep -E '"event":"(capture_started|geometry|game_unplaced|game_placed|mirror_unplaced|mirror_unplaced_ended|warning)"' "$out/pipeline.jsonl" > "$out/placement-events.jsonl"
cut -c1-300 "$out/placement-events.jsonl"
for f in fullscreen windowed mirror; do echo "$f: $(jq -c '{display, unplaced, external, badge, game_rect, blocks: (.blocks|length)}' "$out/status-$f.json" 2>/dev/null)"; done
cat "$out/ctl-mirror.txt"
