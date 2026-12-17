#!/usr/bin/env bash
# The A/B under load: 4 busy loops pinned to cores 0-3, where the game and the app run
# (taskset -c 0-3 via ab.sh), so they get about half of those cores. Usage: ab-stress.sh <rounds> <outroot>
cd /home/user/dev/iwannaread-wt/followups
pids=()
for i in 1 2 3 4; do taskset -c 0-3 bash -c 'while :; do :; done' & pids+=($!); done
echo "stress pids ${pids[*]}" > "$2.stress"
trap 'kill ${pids[*]} 2>/dev/null' EXIT
.cache/ab.sh "$1" "$2"
