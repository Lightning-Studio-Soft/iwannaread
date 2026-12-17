#!/usr/bin/env bash
# Release QA, live AI in a target language (docs/phase2/release-qa.md "Live AI in every target language"):
# `iwannaread run --translator openrouter` reads iwr-novel on nested sway; the target language is set
# through Settings' own path (`ctl setting language`), then lines translate live. The key comes from the
# gitignored .env and is never printed.
#
#   scripts/qa/live-langs.sh <lang> <display> <out-dir> [model] [min-lines]
set -uo pipefail
lang=${1:?en|es|pt|fr|de|ru}; disp=${2:?display}; out=${3:?out dir}; model=${4:-}; want=${5:-6}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
source "$(dirname "$0")/../e2e/lib.sh"
set -a; . "$root/.env"; set +a
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_MODELS_DIR=$root/.cache/models
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data
tag=$lang${model:+-$(echo "$model" | tr '/' '_')}
p=$out/$tag
rm -f "$p"-* 2>/dev/null
app_pid=; game_pid=
finish() { ctl quit >/dev/null 2>&1; sleep 1; [ -n "$app_pid" ] && kill "$app_pid" 2>/dev/null; [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null; e2e_cleanup; }
trap finish EXIT
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
title=iwr-live-$lang
"$bin/iwr-novel" --autoplay --hold 25000 --auto-delay 5000 --quit-at-end --size 1120x700 --title "$title" --log "$p-game.jsonl" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$p-game.jsonl" screen 100 || { echo "game did not start"; exit 1; }
for _ in $(seq 20); do
  swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
  sleep 0.5
  read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
  [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
done
move 1275 6
region=$(awk -v w="$gw" -v h="$gh" 'BEGIN { printf "%d,%d,%d,%d", 0.04 * w, 0.615 * h, 0.92 * w, 0.27 * h }')
margs=(); [ -n "$model" ] && margs=(--model "$model")
"$bin/iwannaread" run --window "$title" --translator openrouter "${margs[@]}" --tm off --region "$region" \
  --log "$p-pipeline.jsonl" --overlay-log "$p-overlay.jsonl" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 200 ctl status >/dev/null 2>&1 || { echo "overlay did not start"; exit 1; }
ctl setting language "$lang" >/dev/null
sleep 3
check language_saved grep -q "target_language = \"$lang\"" "$XDG_CONFIG_HOME/iwannaread/config.toml"
tr_n() { grep -c '"event":"translation"' "$p-pipeline.jsonl" 2>/dev/null || true; }
enough() { [ "$(tr_n)" -ge "$want" ]; }
wait_until 1800 enough
sleep 3
move 1275 6; sleep 0.3
ctl status >"$p-status.json"
shot "$tag-overlay.png"
cp "$XDG_CONFIG_HOME/iwannaread/config.toml" "$p-config.toml" 2>/dev/null
check lines_translated enough
la=$(cat /proc/loadavg)
echo "{\"lang\":\"$lang\",\"model\":\"${model:-default}\",\"loadavg\":\"$la\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":[$(IFS=,; echo "${results[*]}")]}" | jq . >"$p-run.json"
exit $fail
