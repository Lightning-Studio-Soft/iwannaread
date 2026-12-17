#!/usr/bin/env bash
# The showcase film's footage (docs/media/iwannaread-film.mp4 and the README
# loop): iwannaread on the project's own test games (tools/minigames) in a
# nested headless sway, recorded with wf-recorder. Nothing is staged: every
# translation on screen is what the app produced in that take (its pipeline
# log is saved beside the recording). The edit (music, captions, cuts) lives
# outside the repo, with the master;
# see docs/media/README.md.
#
#   scripts/packaging/film.sh <part> <display> <out-dir>
#
#   probe     a still of the novel with the bar (built-in engine): checks the size and sharpness
#   novel     the novel, bar under the dialogue, each line translated by Local AI
#   inplace   the novel, the dialogue box picked as an area and translated in place
#   rhythm    the rhythm game (autoplay), the lyric lines translated in place
#   arrange   Arrange: the bar dragged to a new place, then back to reading
#   settings  Settings -> Local AI, "Recommended for this PC"
#   spanish   the novel's bar in Spanish (Local AI, target language es)
#   mirror    a capture card's mirror: a folder of frames played as the card
#             (card:frames:DIR, FILM_FRAMES; FILM_MIRROR_AREA reads only part of it)
#   console   records that folder: a game alone at 1920x1080 (FILM_CONSOLE_GAME
#             novel|rhythm), no app, for `mirror`
#   phone     the novel with the phone view on: the page in headless Chromium
#             (film-phone.mjs, every screencast frame), beside the screen's recording
#
# The output is 2560x1440 at scale 2 (FILM_SCALE), so the games and the overlay
# draw at 1280x720 logical pixels with sharp text. Local AI: iwannaread runs
# llama-server on Gemma 4 12B (the models folder is a private one with symlinks,
# so no other model file shows in a list). Displays 340-343.
#
# Needs: cargo build --release -p iwannaread -p iwr-minigames --bins and
# cargo build -p iwr-wl-input; the dev shell (sway, grim, jq, ffmpeg); wf-recorder
# from nixpkgs; llama-server (IWR_LLAMA_SERVER, default the .#llm shell's).
set -uo pipefail
part=${1:?part}; disp=${2:?display}; out=${3:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
rel=$root/target/release
dbgbin=$root/target/debug
W=1280; H=720; S=${FILM_SCALE:-2}
[ "$part" = console ] && { W=1920; H=1080; S=1; }
src=${IWR_MEDIA_SRC:?IWR_MEDIA_SRC: the folder with the downloaded models (.cache/models)}
gguf_name=gemma-4-12b-it-qat-q4_0.gguf
models=${FILM_MODELS:-$PWD/.cache/film-models-$disp}
rm -rf "$models"; mkdir -p "$models"
for d in ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en; do ln -s "$src/$d" "$models/$d"; done
ln -s "$src/google__gemma-4-12B-it-qat-q4_0-gguf/$gguf_name" "$models/$gguf_name"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=$models IWR_PHONE_BIND=127.0.0.1:0
if [ -z "${IWR_LLAMA_SERVER:-}" ]; then
  IWR_LLAMA_SERVER=$(ls -d /nix/store/*-llama-cpp-0.6.0/bin/llama-server 2>/dev/null | head -n1)
fi
export IWR_LLAMA_SERVER
echo "llama-server: ${IWR_LLAMA_SERVER:-none}"
for b in "$rel/iwannaread" "$rel/iwr-novel" "$rel/iwr-rhythm" "$dbgbin/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 1; }
done
p=$out/$part
rm -f "$p"-* 2>/dev/null
cat /proc/loadavg >"$p-loadavg-start.txt"
bin=$dbgbin  # lib.sh's input tool is the debug build
e2e_start "$W" "$H"
bin=$rel
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
swaymsg output HEADLESS-1 resolution $((W * S))x$((H * S)) scale "$S" bg '#0f1117' solid_color >/dev/null
swaymsg seat seat0 hide_cursor "${FILM_HIDE_CURSOR:-1500}" >/dev/null
mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
app_pid=; game_pid=; rec_pid=; chrome_pid=
finish() {
  [ -n "$rec_pid" ] && kill -INT "$rec_pid" 2>/dev/null && sleep 1
  [ -n "$chrome_pid" ] && kill "$chrome_pid" 2>/dev/null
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
ctl() { "$rel/iwannaread" ctl "$@"; }
game_log=$p-game.jsonl plog=$p-pipeline.jsonl
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
la() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
phase_is() { [ "$(la '.local_ai.phase')" = "$1" ]; }
park() { move $((W - 1)) $((H - 1)); }
enter() { vin key 28; }   # KEY_ENTER: the novel's next line
now() { date +%s.%N; }
mark() { echo "{\"t\":$(now),\"mark\":\"$1\"}" >>"$p-marks.jsonl"; }   # wall-clock marks, for the edit
wfr=$(nix build nixpkgs#wf-recorder --no-link --print-out-paths | head -n1)/bin/wf-recorder
rec_start() { # run directly: a `nix shell` parent swallows the SIGINT that ends the file
  if [ "${FILM_ENC:-vaapi}" = vaapi ]; then
    "$wfr" -y -c h264_vaapi -d /dev/dri/renderD128 -p qp=14 -f "$p-raw.mkv" >"$p-recorder.log" 2>&1 &
  else
    "$wfr" -y -c libx264 -p crf=12 -p preset=ultrafast -x yuv420p -f "$p-raw.mkv" >"$p-recorder.log" 2>&1 &
  fi
  rec_pid=$!
  sleep 1.5; mark rec_start; cat /proc/loadavg >"$p-loadavg-record.txt"
}
rec_stop() { mark rec_stop; kill -INT "$rec_pid"; wait "$rec_pid" 2>/dev/null; rec_pid=; echo "recorded: $(ls -l "$p-raw.mkv")"; }
fullscreen() { # fullscreen TITLE
  local fs
  for _ in $(seq 20); do
    swaymsg "[title=\"^$1\$\"] fullscreen enable" >/dev/null 2>&1
    sleep 0.5
    fs=$(swaymsg -t get_tree | jq -r --arg t "$1" '.. | objects | select(.name? == $t) | .fullscreen_mode' | head -n1)
    [ "$fs" = 1 ] && return 0
  done
  return 1
}
title=iwr-film-$part
start_game() { # start_game novel|rhythm [flags]
  local g=$1; shift
  "$rel/iwr-$g" --title "$title" --log "$game_log" "$@" >"$p-game.stderr" 2>&1 &
  game_pid=$!
  wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
  fullscreen "$title" || { echo "no fullscreen"; exit 1; }
  sleep 1; park
}
translations() { countlog "$plog" translation; }
more_than() { [ "$(translations)" -gt "$1" ]; }
start_app() { # extra `run` flags in "$@"
  "$rel/iwannaread" run --tm off --log "$plog" --overlay-log "$p-overlay.jsonl" "$@" \
    >"$p-app.stderr" 2>&1 &
  app_pid=$!
  wait_until 300 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
}
local_ai() { # Local AI on Gemma 4 12B, ready (the speed check has run a line through it)
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null
  ctl setting local-model "$models/$gguf_name" >/dev/null
  wait_until 3000 phase_is ready || { echo "Local AI not ready: $(la .local_ai)"; exit 1; }
  la '.local_ai | {phase, model, speed}' >"$p-local-ai.json"
}
online_config() { printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"; }
save_translations() { jq -c 'select(.event == "translation") | {text, translator, raw}' "$plog" >"$p-translations.jsonl" 2>/dev/null; }
# Lines: Enter, wait for the translation, then let it be read.
lines() { # lines N READ_SECONDS
  local n before
  for n in $(seq "$1"); do
    before=$(translations)
    mark "enter$n"; enter
    wait_until 300 more_than "$before" || echo "line $n: no translation in 30 s"
    mark "translated$n"
    sleep "$2"
  done
}
area_of() { # fractions of the logical screen, padded by 8 px -> x y w h
  awk -v a="$1" -v b="$2" -v c="$3" -v d="$4" -v W="$W" -v H="$H" \
    'BEGIN { x = int(a * W - 8); y = int(b * H - 8); printf "%d %d %d %d", x, y, int(c * W + 8) - x, int(d * H + 8) - y }'
}

case $part in
probe)
  start_game novel
  enter; sleep 1
  start_app --window "$title" --translator opus-mt
  wait_until 300 more_than 0 || echo "no translation"
  enter; sleep 4; park
  shot probe.png
  ;;
novel | spanish | inplace)
  start_game novel ${FILM_GAME_ARGS:-}
  online_config
  start_app --window "$title"
  local_ai
  [ "$part" = spanish ] && ctl setting language es >/dev/null
  if [ "$part" = inplace ]; then
    read -r ax ay aw ah <<<"$(area_of 0.07 0.70 0.93 0.885)"
    ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
  fi
  sleep 2; park
  rec_start
  sleep 1
  # The title card first, then the lines.
  lines "${FILM_LINES:-6}" "${FILM_READ:-2.5}"
  sleep 1
  rec_stop
  ;;
rhythm)
  # --hold (game time) covers the model's start, so the song begins on camera.
  start_game rhythm --autoplay --hold "${FILM_HOLD:-90000}" --song "${FILM_SONG:-1}" --difficulty 1
  online_config
  start_app --window "$title"
  local_ai
  read -r ax ay aw ah <<<"$(area_of 0.08 0.76 0.92 0.92)"
  ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
  sleep 2; park
  rec_start
  wait_until 3000 grep -q '"event":"song_start"' "$game_log" || echo "no song_start"
  mark song_start
  sleep "${FILM_SECONDS:-45}"
  rec_stop
  ;;
arrange)
  start_game novel
  online_config
  start_app --window "$title"
  local_ai
  enter; wait_until 300 more_than 0; sleep 2
  rec_start
  sleep 1.5
  mark arrange; ctl arrange >/dev/null; sleep 1.2
  read -r px py pw ph <<<"$(ctl status | jq -r '.panel | [.x, .y, .width, .height] | map(floor | tostring) | join(" ")')"
  echo "panel $px,$py ${pw}x$ph"
  sx=$((px + pw / 2)); sy=$((py + ph / 2))
  nudge "$sx" "$sy"; sleep 0.5; mark down; down
  # An eased drag up to the top of the screen, in small steps.
  tx=$sx; ty=$((ph / 2 + 40))
  for i in $(seq 1 40); do
    f=$(awk -v i="$i" 'BEGIN { t = i / 40; print t * t * (3 - 2 * t) }')
    vin move "$(awk -v a="$sx" -v b="$tx" -v f="$f" 'BEGIN { printf "%d", a + (b - a) * f }')" \
      "$(awk -v a="$sy" -v b="$ty" -v f="$f" 'BEGIN { printf "%d", a + (b - a) * f }')"
    sleep 0.025
  done
  sleep 0.3; mark up; up
  ctl status >"$p-status.json"
  sleep 1; mark read; ctl read >/dev/null; sleep 1; park
  before=$(translations); mark enter; enter
  wait_until 300 more_than "$before"; mark translated
  sleep 3
  rec_stop
  ;;
settings)
  start_game novel
  enter; sleep 1
  online_config
  start_app --window "$title"
  local_ai
  sleep 3
  rec_start
  sleep 1; mark open; ctl settings >/dev/null; sleep 2.5
  mark engine; ctl setting engine local-ai >/dev/null; sleep 2
  move 1000 450; sleep 0.3
  for _ in $(seq 8); do vin scroll 2; sleep 0.12; done
  sleep 3; park; sleep 1
  la '.local_ai' >"$p-local-ai-status.json"
  shot settings.png
  rec_stop
  ;;
console)
  # The "console": a game alone at 1920x1080, no app (FILM_CONSOLE_GAME novel|rhythm). Its frames become the card.
  if [ "${FILM_CONSOLE_GAME:-novel}" = rhythm ]; then
    start_game rhythm --autoplay --hold 1500 --song "${FILM_SONG:-2}" --difficulty 1
    rec_start
    sleep "${FILM_SECONDS:-40}"
  else
    start_game novel ${FILM_GAME_ARGS:-}
    rec_start
    sleep 1
    for n in $(seq "${FILM_LINES:-5}"); do mark "enter$n"; enter; sleep "${FILM_READ:-4}"; done
  fi
  rec_stop
  ;;
mirror)
  frames=${FILM_FRAMES:?FILM_FRAMES: a folder of 1920x1080 JPEGs}
  online_config
  IWR_FRAMES_LOG=$p-frames.jsonl start_app --capture "card:frames:$frames"
  local_ai
  # FILM_MIRROR_AREA="x0 y0 x1 y1" (fractions of the card frame): read only that part, in place on the mirror.
  if [ -n "${FILM_MIRROR_AREA:-}" ]; then
    read -r ax ay aw ah <<<"$(W=1920 H=1080; area_of $FILM_MIRROR_AREA)"
    ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
  fi
  sleep 2; park
  rec_start
  sleep "${FILM_SECONDS:-30}"
  rec_stop
  ;;
phone)
  start_game novel
  online_config
  start_app --window "$title"
  local_ai
  ctl setting phone on >/dev/null
  wait_until 100 test -n "$(la '.phone_url // empty')"
  url=$(la .phone_url)
  sleep 1; park
  # The phone: headless Chromium at 390x844 (CSS px, DPR 3), its own profile,
  # every host name unresolvable, the page on 127.0.0.1 only.
  FILM_CHROMIUM=$(nix build nixpkgs#chromium --no-link --print-out-paths | head -n1)/bin/chromium \
    "$(nix build nixpkgs#nodejs --no-link --print-out-paths | head -n1)/bin/node" "$(dirname "$0")/film-phone.mjs" "$url" "$p-phone" >"$p-phone.log" 2>&1 &
  chrome_pid=$!
  wait_until 300 test -e "$p-phone/ready" || { echo "phone page not up"; exit 1; }
  rec_start
  sleep 1
  lines "${FILM_LINES:-4}" "${FILM_READ:-2.5}"
  sleep 1
  rec_stop
  touch "$p-phone/stop"; sleep 1
  ;;
*) echo "unknown part $part" >&2; exit 2 ;;
esac
save_translations
cat /proc/loadavg >"$p-loadavg-end.txt"
