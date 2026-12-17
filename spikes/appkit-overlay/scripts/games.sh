#!/bin/bash
# Mini games (iwr-novel, iwr-rhythm) autoplaying under the S6 AppKit overlay.
# Runs INSIDE the runner (TCC): bash scripts/mac.sh games <name>
#   games.sh <out-dir>   needs the games built at ~/iwannaread-phase0/current/target/debug
set -uo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?out dir}
R=${RUNNER:?run me through the runner app}
OVL=$HERE/target/release/s6-overlay
BIN=${GAMES_BIN:-$HOME/iwannaread-phase0/current/target/debug}
mkdir -p "$OUT/ctl"
exec >>"$OUT/run.log" 2>&1
say() { echo "[$(date +%H:%M:%S)] $*"; }
if [[ $("$R" session | jq .locked) == true ]]; then say locked; echo blocked-locked > "$OUT/status"; exit 4; fi
echo running > "$OUT/status"
"$R" preflight > "$OUT/preflight.json"
"$OVL" list-screens > "$OUT/screens.json"
PIDS=()
trap 'for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done; echo quit > "$OUT/ctl/ov/cmd" 2>/dev/null; pgrep -x s6-overlay >/dev/null && pkill -x s6-overlay' EXIT
for game in novel rhythm; do
    if [[ $("$R" session | jq .locked) == true ]]; then say "locked before $game"; echo blocked-locked > "$OUT/status"; exit 4; fi
    "$BIN/iwr-$game" --autoplay --seed 1 --hold 6000 --speed 1 --quit-at-end --log "$OUT/$game.jsonl" &
    GP=$!; PIDS+=("$GP")
    for _ in $(seq 100); do
        "$R" windows --pids "$GP" > "$OUT/$game-windows.json" 2>/dev/null
        [[ $(jq length "$OUT/$game-windows.json" 2>/dev/null) -ge 1 ]] && break; sleep 0.2
    done
    sleep 1.5
    "$R" windows --pids "$GP" > "$OUT/$game-windows.json"
    say "$game windows: $(jq -c . "$OUT/$game-windows.json")"
    read -r X Y W H < <(jq -r '.[0] | (.bounds // .frame) | if type=="array" then "\(.[0]) \(.[1]) \(.[2]) \(.[3])" else "\(.x) \(.y) \(.width // .w) \(.height // .h)" end' "$OUT/$game-windows.json" | sed 's/\.[0-9]*//g')
    say "$game rect $X $Y $W $H"
    PW=$((W * 3 / 4)); PH=110; PX=$((X + (W - PW) / 2)); PY=$((Y + H - PH - 30))
    OD=$OUT/ctl/ov; rm -rf "$OD"; mkdir -p "$OD"
    "$OVL" run --screen 0 --panel "$PX,$PY,$PW,$PH" --control "$OD" --log "$OUT/overlay-$game.jsonl" --tag "$game" --max-seconds 60 &
    OP=$!; PIDS+=("$OP"); sleep 2
    i=0
    for t in 0 7 7 7; do
        sleep "$t"; i=$((i + 1))
        [[ $("$R" session | jq .locked) == true ]] && { say "locked mid-run"; echo blocked-locked > "$OUT/status"; exit 4; }
        screencapture -x -R"$X,$Y,$W,$H" "$OUT/s6-games-$game-0$i.png"
        say "shot $game $i"
    done
    echo quit > "$OD/cmd"; sleep 1; kill "$OP" 2>/dev/null
    kill "$GP" 2>/dev/null; wait "$GP" 2>/dev/null
    sleep 1
done
echo done > "$OUT/status"
