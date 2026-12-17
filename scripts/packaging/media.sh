#!/usr/bin/env bash
# The README's and the guide's pictures (docs/media): iwannaread on the
# project's own mini novel (tools/minigames), nested headless sway at 1280x800,
# the game fullscreen. Nothing is staged or edited: the demo is the compositor's
# output recorded in real time (wf-recorder), the screenshots are grim frames.
#
#   scripts/packaging/media.sh demo|setup|local-ai|arrange <display> <out-dir>
#   scripts/packaging/media.sh gif <demo-raw.mkv> <demo.gif>      # the recording -> the GIF
#
#   demo       ~15 s of iwr-novel, each line translated by Local AI (iwannaread
#              runs llama-server on Gemma 4 12B, on the GPU), recorded; Enter
#              advances a line once its translation has been on screen for a while
#   setup      the first-run setup sheet on its engine step (Built in / Local AI / Online AI)
#   local-ai   Settings -> Local AI with "Recommended for this PC" (no model file in the folder)
#   arrange    Arrange mode with the bar held mid-drag (built-in engine)
#
# The screenshots at 1280x800 are `shot` PNGs (oxipng them after). The store shots in
# packaging/screenshots are scripts/packaging/screenshots.sh. Displays 336-339,
# runtime dirs /tmp/claude-1000/iwr-rt336..339.
#
# Needs: cargo build --release -p iwannaread -p iwr-minigames --bins and
# cargo build -p iwr-wl-input; the dev shell (sway, grim, ffmpeg); wf-recorder from
# nixpkgs (`nix build`, run directly); llama-server (IWR_LLAMA_SERVER, default the
# .#llm shell's). The models folder is a private one holding only what the shot
# needs (symlinks into $IWR_MEDIA_SRC, default $big/models), so a
# dev machine's other model files never show in a list.
set -uo pipefail
# Big downloads (models, mirrors, Ollama) go under IWR_BIG_DIR: point it at a disk with room.
big=${IWR_BIG_DIR:-$(cd "$(dirname "$0")/../.." && pwd)/.cache/big}
part=${1:?demo, setup, local-ai, arrange or gif}
if [ "$part" = gif ]; then
  # 960 px wide, 12.5 fps (8 cs a frame), one palette for the whole clip, error-diffused dither: smooth gradients, crisp text.
  in=${2:?raw recording}; outgif=${3:?out.gif}
  ffmpeg -y -v error -i "$in" -vf "fps=12.5,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=256:stats_mode=full[p];[b][p]paletteuse=dither=sierra2_4a:diff_mode=rectangle" -loop 0 "$outgif"
  ls -l "$outgif"; exit $?
fi
disp=${2:?display}; out=${3:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
rel=$root/target/release
bin=$rel
dbgbin=$root/target/debug
ctl() { "$rel/iwannaread" ctl "$@"; }
src=${IWR_MEDIA_SRC:-$big/models}
gguf_src=$src/google__gemma-4-12B-it-qat-q4_0-gguf/gemma-4-12b-it-qat-q4_0.gguf
models=$big/media-models-$disp
rm -rf "$models"; mkdir -p "$models"
for d in ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en; do ln -s "$src/$d" "$models/$d"; done
if [ "$part" = demo ] || [ "$part" = local-ai -a "${IWR_MEDIA_MODEL:-1}" = 1 ]; then ln -s "$gguf_src" "$models/gemma-4-12b-it-qat-q4_0.gguf"; fi
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
[ "$part" = setup ] || export IWR_NO_SETUP=1
export IWR_MODELS_DIR=$models
if [ -z "${IWR_LLAMA_SERVER:-}" ]; then
  IWR_LLAMA_SERVER=$(ls -d /nix/store/*-llama-cpp-0.6.0/bin/llama-server 2>/dev/null | head -n1)
fi
export IWR_LLAMA_SERVER
for b in "$rel/iwannaread" "$rel/iwr-novel" "$dbgbin/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 1; }
done
rm -f "$out/$part"-* 2>/dev/null
cat /proc/loadavg >"$out/$part-loadavg-start.txt"
bin=$dbgbin  # lib.sh's input tool is the debug build
e2e_start
bin=$rel
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
app_pid=; game_pid=; rec_pid=
finish() {
  [ -n "$rec_pid" ] && kill -INT "$rec_pid" 2>/dev/null
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  e2e_cleanup
}
trap finish EXIT
trap 'exit 1' TERM INT
p=$out/$part
game_log=$p-game.jsonl plog=$p-pipeline.jsonl
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
la() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
phase_is() { [ "$(la '.local_ai.phase')" = "$1" ]; }
park() { move 1279 799; }
enter() { vin key 28; sleep 0.2; }   # KEY_ENTER: the novel's next line
# The novel, fullscreen, waiting on its title card (no autoplay).
title=iwr-media-$part
"$rel/iwr-novel" --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
for _ in $(seq 20); do
  swaymsg "[title=\"^$title\$\"] fullscreen enable" >/dev/null 2>&1
  sleep 0.5
  fs=$(swaymsg -t get_tree | jq -r --arg t "$title" '.. | objects | select(.name? == $t) | .fullscreen_mode' | head -n1)
  [ "$fs" = 1 ] && break
done
sleep 1
park
lines_ge() { [ "$(jq -r 'select((.event == "text_shown" or .event == "text_complete") and .kind == "dialogue" and .complete == true) | .id' "$game_log" 2>/dev/null | sort -u | wc -l)" -ge "$1" ]; }
translations() { countlog "$plog" translation; }
more_than() { [ "$(translations)" -gt "$1" ]; }
start_app() { # extra `run` flags in "$@"
  "$rel/iwannaread" run --window "$title" --tm off --log "$plog" --overlay-log "$p-overlay.jsonl" "$@" \
    >"$p-app.stderr" 2>&1 &
  app_pid=$!
  wait_until 300 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
}
# The pipeline's own words for the lines that were translated: written next to the media.
save_translations() { jq -c 'select(.event == "translation") | {text, translator, raw}' "$plog" >"$p-translations.jsonl"; }

case $part in
demo)
  printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  start_app
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null
  ctl setting local-model "$models/gemma-4-12b-it-qat-q4_0.gguf" >/dev/null
  wait_until 3000 phase_is ready || { echo "Local AI not ready: $(la .local_ai)"; exit 1; }
  echo "local ai: $(la '.local_ai | {phase, model, speed}')"
  # Warm: the speed check already ran a line through the model. The title card first.
  sleep 3; park
  ctl status >"$p-status-before.json"
  cat /proc/loadavg >"$p-loadavg-record.txt"
  wfr=$(nix build nixpkgs#wf-recorder --no-link --print-out-paths | head -n1)/bin/wf-recorder   # run directly: a `nix shell` parent swallows the SIGINT that ends the file
  "$wfr" -r 25 -f "$p-raw.mkv" -c libx264 -p crf=10 -p preset=ultrafast -x yuv420p >"$p-recorder.log" 2>&1 &
  rec_pid=$!
  sleep 1.5
  t0=$(date +%s.%N)
  for n in 1 2 3; do
    before=$(translations)
    enter
    wait_until 300 more_than "$before" || echo "line $n: no translation in 30 s"
    echo "line $n translated at $(awk -v a="$t0" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }') s"
    sleep "${IWR_DEMO_READ:-1.8}"
  done
  sleep 1.2
  kill -INT "$rec_pid"; wait "$rec_pid" 2>/dev/null; rec_pid=
  save_translations
  ctl status >"$p-status-after.json"
  echo "recorded: $(ls -l "$p-raw.mkv")"
  ;;
setup)
  enter; lines_ge 1; sleep 2
  start_app
  wait_until 300 test "$(la '.setup_step // "none"')" = welcome || { echo "no setup"; exit 1; }
  sleep 1
  for s in preset source permission engine; do
    ctl setting setup next >/dev/null
    wait_until 50 test "$(la '.setup_step // "none"')" = "$s"
  done
  sleep 2; park
  echo "step: $(la '.setup_step')"
  shot setup-engine.png
  ;;
local-ai)
  enter; sleep 2
  printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  start_app
  sleep 3
  ctl settings >/dev/null; sleep 1.5
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; sleep 1.5
  if [ -e "$models/gemma-4-12b-it-qat-q4_0.gguf" ]; then
    ctl setting local-model "$models/gemma-4-12b-it-qat-q4_0.gguf" >/dev/null
    wait_until 3000 phase_is ready || { echo "Local AI not ready: $(la .local_ai)"; exit 1; }
    sleep 4
  fi
  move 1000 450; vin scroll -40; sleep 0.3; vin scroll "${IWR_SCROLL:-14}"; sleep 0.8
  park
  la '.local_ai' >"$p-local-ai.json"
  shot local-ai.png
  ;;
arrange)
  enter; sleep 1; lines_ge 1
  start_app --translator opus-mt
  wait_until 300 more_than 0 || { echo "no translation"; exit 1; }
  sleep 2
  ctl arrange >/dev/null; sleep 0.8
  read -r px py pw ph <<<"$(ctl status | jq -r '.panel | [.x, .y, .width, .height] | map(floor | tostring) | join(" ")')"
  echo "panel $px,$py ${pw}x$ph"
  sx=$((px + pw / 2)); sy=$((py + ph / 2))
  nudge "$sx" "$sy"; down
  for i in 1 2 3 4 5 6; do move $((sx - 30 * i)) $((sy - 40 * i)); done
  sleep 0.5
  [ "$(la .mode)" = arrange ] || echo "not in arrange: $(la .mode)"
  ctl status >"$p-status.json"
  shot arrange.png
  up
  ;;
*) echo "unknown part $part" >&2; exit 2 ;;
esac
cat /proc/loadavg >"$p-loadavg-end.txt"
