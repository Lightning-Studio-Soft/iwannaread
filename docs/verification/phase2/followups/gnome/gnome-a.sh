#!/usr/bin/env bash
# Phase A: headless GNOME on 307, the portal stack, a fullscreen Wayland game, iwannaread on the portal; screenshot the picker.
set -u
cd /home/user/dev/iwannaread-wt/followups
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
st=$PWD/.cache/sessions/g307; out=$PWD/.cache/e2e/gnome; mkdir -p "$out" .cache/sessions
scripts/gnome/session.sh start 307 "$st" > "$out/session.log" 2>&1 || { echo "session failed"; tail -5 "$out/session.log"; exit 1; }
spikes/capture/portal-persist/scripts/portals.sh start gnome "$st" "$st/persist" > "$out/portals.log" 2>&1 || { echo "portals failed"; tail -5 "$out/portals.log"; exit 1; }
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing $XDG_RUNTIME_DIR"; exit 2;; esac
case "${DBUS_SESSION_BUS_ADDRESS:-}" in ""|*/run/user/*) echo "refusing bus"; exit 2;; esac
bin=$PWD/.cache/new-bin2
nohup "$bin/iwr-novel" --fullscreen --autoplay --hold 600000 --title "iwr-novel" --log "$out/game.jsonl" > "$out/game.stderr" 2>&1 &
echo $! > "$out/game.pid"
sleep 6
export IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_MODELS_DIR=/home/user/dev/iwannaread/.cache/models
nohup "$bin/iwannaread" run --capture portal --translator echo --tm off --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl" > "$out/app.stderr" 2>&1 &
echo $! > "$out/app.pid"
for _ in $(seq 40); do scripts/gnome/windows.sh "$st" 2>/dev/null | grep -q xdg-desktop-portal-gnome && break; sleep 0.5; done
sleep 1.5
scripts/gnome/windows.sh "$st" > "$out/windows-picker.json" 2>&1
scripts/gnome/shot.sh "$st" "$out/01-picker.png"
jq -c '.stack_bottom_to_top[] | {title, wm_class, rect}' "$out/windows-picker.json" 2>/dev/null
