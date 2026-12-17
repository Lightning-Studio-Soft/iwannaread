#!/usr/bin/env bash
# The store listing's screenshots (Flathub's metainfo, packaging/screenshots):
# iwannaread translating the original mini games (tools/minigames) with the
# offline translator (OPUS-MT), on nested headless sway at 1280x800, the game
# fullscreen. Nothing is staged: each picture is the real overlay over the
# real game, taken once the shown line's translation has been drawn, and the
# pipeline's own translation for it is written next to the picture.
#
#   scripts/packaging/screenshots.sh [--engine built-in|local-ai] all <out-dir>    # the three, displays 312-314
#   scripts/packaging/screenshots.sh [--engine E] novel-bar|novel-inplace|rhythm-inplace <display> <out-dir>
#
#   --engine built-in   (default) the offline translator, OPUS-MT
#   --engine local-ai   Local AI run by iwannaread on Gemma 4 12B (the file from IWR_MODELS_DIR's
#                       gemma-4-12b-it-qat-q4_0.gguf, symlinked in); the game waits (--hold 45000)
#                       until the model is ready, so every shown line is translated by it
#
#   novel-bar       iwr-novel, run's default panel under the dialogue
#   novel-inplace   iwr-novel, an area in place over the dialogue text
#   rhythm-inplace  iwr-rhythm, an area in place over the lyric and the next lyric
#
# Build first (release): cargo build --release -p iwannaread -p iwr-minigames --bins
# and cargo build -p iwr-wl-input. IWR_MODELS_DIR defaults to .cache/models.
set -uo pipefail
engine=built-in
if [ "${1:-}" = --engine ]; then engine=${2:?built-in or local-ai}; shift 2; fi
case $engine in built-in | local-ai) ;; *) echo "--engine: built-in or local-ai" >&2; exit 2 ;; esac
part=${1:?all, novel-bar, novel-inplace or rhythm-inplace}
if [ "$part" = all ]; then
  out=${2:?out dir}
  rc=0
  bash "$0" --engine "$engine" novel-bar 312 "$out" || rc=1
  bash "$0" --engine "$engine" novel-inplace 313 "$out" || rc=1
  bash "$0" --engine "$engine" rhythm-inplace 314 "$out" || rc=1
  exit $rc
fi
disp=${2:?display}; out=${3:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
rel=$root/target/release
ctl() { "$rel/iwannaread" ctl "$@"; }
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
if [ "$engine" = local-ai ]; then
  export IWR_NO_MODEL_DOWNLOAD=1
  if [ -z "${IWR_LLAMA_SERVER:-}" ]; then
    IWR_LLAMA_SERVER=$(ls -d /nix/store/*-llama-cpp-0.6.0/bin/llama-server 2>/dev/null | head -n1)
  fi
  export IWR_LLAMA_SERVER
  gguf=$IWR_MODELS_DIR/gemma-4-12b-it-qat-q4_0.gguf
  [ -e "$gguf" ] || { echo "missing $gguf (link the Gemma 4 12B file into IWR_MODELS_DIR)" >&2; exit 1; }
fi
for b in "$rel/iwannaread" "$rel/iwr-novel" "$rel/iwr-rhythm" "$bin/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 1; }
done
rm -f "$out/$part"-* 2>/dev/null
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
if [ "$engine" = local-ai ]; then
  mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
  export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
  printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
fi
app_pid=; game_pid=
finish() {
  if [ -n "$app_pid" ]; then
    "$rel/iwannaread" ctl quit >/dev/null 2>&1
    for _ in $(seq 50); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  e2e_cleanup
}
trap finish EXIT
trap 'exit 1' TERM INT
p=$out/$part
game_log=$p-game.jsonl
plog=$p-pipeline.jsonl
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
count() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }

title=iwr-shot-$part
hold=6000; [ "$engine" = local-ai ] && hold=45000   # the model loads before the game's first line
case $part in
  novel-*) game=("$rel/iwr-novel" --autoplay --hold $hold --auto-delay 7000) ;;
  rhythm-*) game=("$rel/iwr-rhythm" --autoplay --hold $hold --song 1 --difficulty 1) ;;
  *) echo "unknown part $part" >&2; exit 2 ;;
esac
"${game[@]}" --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
for _ in $(seq 20); do
  swaymsg "[title=\"^$title\$\"] fullscreen enable" >/dev/null 2>&1
  sleep 0.5
  fs=$(swaymsg -t get_tree | jq -r --arg t "$title" '.. | objects | select(.name? == $t) | .fullscreen_mode' | head -n1)
  [ "$fs" = 1 ] && break
done
sleep 1
move 1279 799
tr=(--translator opus-mt); [ "$engine" = local-ai ] && tr=()
"$rel/iwannaread" run --window "$title" "${tr[@]}" --tm off --log "$plog" \
  --overlay-log "$p-overlay.jsonl" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
if [ "$engine" = local-ai ]; then
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null
  ctl setting local-model "$gguf" >/dev/null
  phase_ready() { [ "$(ctl status 2>/dev/null | jq -r '.local_ai.phase')" = ready ]; }
  wait_until 1800 phase_ready || { echo "Local AI not ready"; exit 1; }
  ctl status | jq -c '.local_ai | {phase, model, speed}' >"$p-local-ai.json"
fi
# In place: the area over the game's text (fractions of the 1280x800 window,
# tools/minigames layout), padded by 8 px.
area_of() { awk -v a="$1" -v b="$2" -v c="$3" -v d="$4" \
  'BEGIN { x = int(a * 1280 - 8); y = int(b * 800 - 8); printf "%d %d %d %d", x, y, int(c * 1280 + 8) - x, int(d * 800 + 8) - y }'; }
case $part in
  novel-inplace) read -r ax ay aw ah <<<"$(area_of 0.07 0.70 0.93 0.885)" ;;
  rhythm-inplace) read -r ax ay aw ah <<<"$(area_of 0.08 0.76 0.92 0.92)" ;;
esac
case $part in *-inplace) "$rel/iwannaread" ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null ;; esac

# One picture: after line WANT of KIND is complete and a newer translation was drawn.
lines_ge() { # lines_ge KIND N: N distinct lines of KIND shown complete
  [ "$(jq -r --arg k "$1" 'select((.event == "text_shown" or .event == "text_complete") and .kind == $k and .complete == true) | .id' "$game_log" 2>/dev/null | sort -u | wc -l)" -ge "$2" ]
}
drawn_gt() { [ "$(count "$plog" drawn)" -gt "$1" ]; }
snap() { # snap NAME KIND WANT
  local name=$1 kind=$2 want=$3 before
  wait_until 3000 lines_ge "$kind" "$want" || { echo "line $want never completed"; return 1; }
  before=$(count "$plog" drawn)
  wait_until 100 drawn_gt "$before" || true
  sleep 1.2
  move 1279 799
  shot "$part-$name.png"
  jq -c --arg k "$kind" 'select(.event == "text_complete" and .kind == $k) | {id, text, en}' "$game_log" | tail -n 2 >"$p-$name-game.jsonl"
  jq -c 'select(.event == "translation") | {text, translator, raw}' "$plog" | tail -n 2 >"$p-$name-translation.jsonl"
  echo "shot $p-$name.png"
}
case $part in
  novel-bar) snap line-04 dialogue 4 ;;
  novel-inplace) snap line-06 dialogue 6 ;;
  rhythm-inplace) wait_until 300 grep -q '"event":"song_start"' "$game_log"; snap lyric-05 lyric 5 ;;
esac
ctl status >"$p-status.json" 2>/dev/null
echo "load: $(cat /proc/loadavg)" >"$p-load.txt"
