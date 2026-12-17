#!/usr/bin/env bash
# Local AI picks (December 2026 survey) on nested sway: Settings' recommended
# list, and a managed run on the model it recommends. Parts:
#
#   scripts/e2e/local-ai-picks.sh list|get|get-real|tiers <display> <out-dir>
#     list:  this machine's real graphics card (llama-server --list-devices): the recommended list in Settings,
#            plain names, the best marked, "Get" on each (nothing is on this PC yet);
#     get:   "Get" on Hy-MT3 1.8B (the pinned repo, commit and SHA-256 from models.toml) from a local mirror serving
#            the real file, the file's hash, the model starts and translates the mini novel (llama.cpp b13007);
#     get-real: the same against huggingface.co itself (a real 1.35 GB download; needs the network);
#     tiers: IWR_LOCAL_AI_DEVICES fakes: a 6 GB, a 12 GB and a 16 GB card change the list and the best pick.
#
# Build first: cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples && cargo build -p iwr-local-ai --examples
# Environment: IWR_MODELS_DIR is made per run (OCR models linked from .cache/models), IWR_LLAMA_SERVER (default: the survey's
# llama.cpp b13007), IWR_PICKS_FILE (the real Hy-MT3 1.8B file for the mirror).
# Displays 320-323; runtime dirs /tmp/claude-1000/iwr-rt320..323.
set -uo pipefail
# Big downloads (models, mirrors, Ollama) go under IWR_BIG_DIR: point it at a disk with room.
big=${IWR_BIG_DIR:-$(cd "$(dirname "$0")/../.." && pwd)/.cache/big}
part=${1:?part}; disp=${2:?display}; out=${3:?out dir}
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
bin=$root/target/debug
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1
want_lines=${IWR_LA_LINES:-6}
real_hy=${IWR_PICKS_FILE:-$big/models/tencent__Hy-MT3-1.8B-GGUF/Hy-MT3-1.8B-Q4_K_M.gguf}
hy_file=Hy-MT3-1.8B-Q4_K_M.gguf
hy_repo=tencent/Hy-MT3-1.8B-GGUF
hy_rev=02969629feae5b30a9c084179517a5de188f8862
hy_sha=bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942
mkdir -p "$out"
rm -f "$out/$part"-* 2>/dev/null
cat /proc/loadavg >"$out/$part-loadavg-start.txt"
pgrep -x iwannaread >/dev/null && echo "note: another iwannaread is running (loadavg $(cat /proc/loadavg))"

e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
: "${IWR_LLAMA_SERVER:=$big/model-survey/llama/b13007/llama-b13007/llama-server}"
export IWR_LLAMA_SERVER
[ -x "$IWR_LLAMA_SERVER" ] || { echo "no llama-server at $IWR_LLAMA_SERVER" >&2; exit 2; }

app_pid=; game_pid=; poll_pid=; fake_pid=
finish() {
  [ -n "$poll_pid" ] && kill "$poll_pid" 2>/dev/null
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  [ -n "$fake_pid" ] && kill "$fake_pid" 2>/dev/null
  e2e_cleanup
}
trap finish EXIT
trap 'exit 1' TERM INT
p=$out/$part
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
gt() { [ "$(countlog "$1" "$2")" -gt "$3" ]; }
has() { grep -q "$2" "$1" 2>/dev/null; }
park() { move 1275 6; }
n_shot=1
snap() { park; sleep 0.3; shot "$(printf '%s-%02d-%s.png' "$part" "$n_shot" "$1")"; n_shot=$((n_shot + 1)); }
lines_read() { jq -r 'select((.event == "text_shown" or .event == "text_complete") and .kind == "dialogue" and .complete == true) | .id' "$game_log" 2>/dev/null | sort -u | wc -l; }
lines_ge() { [ "$(lines_read)" -ge "$1" ]; }
game_log=$p-game.jsonl plog=$p-pipeline.jsonl

# The novel, floated at 80,50 as minigames.sh does; sets gx gy gw gh.
start_game() {
  local title="iwr-$part"
  "$bin/iwr-novel" --autoplay --hold "${IWR_E2E_HOLD_MS:-4000}" --auto-delay 3000 --quit-at-end \
    --size 1120x700 --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
  game_pid=$!
  wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
  for _ in $(seq 20); do
    swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
    sleep 0.5
    read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" \
      '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
    [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
  done
  sleep 1
  echo "game at $gx,$gy ${gw}x$gh"
  check game_window_found test -n "${gw:-}"
}
# The app on the novel's dialogue box; extra `run` flags in "$@".
start_app() {
  local region
  region=$(awk -v w="$gw" -v h="$gh" 'BEGIN { printf "%d,%d,%d,%d", 0.04 * w, 0.615 * h, 0.92 * w, 0.27 * h }')
  "$bin/iwannaread" run --window "iwr-$part" --region "$region" --tm off --log "$plog" \
    --overlay-log "$p-overlay.jsonl" "$@" >"$p-app.stderr" 2>&1 &
  app_pid=$!
  wait_until 200 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
  ( while kill -0 "$app_pid" 2>/dev/null; do ctl status 2>/dev/null | jq -c . >>"$p-status.jsonl" 2>/dev/null; sleep 1; done ) &
  poll_pid=$!
}
translations() { countlog "$plog" translation; }
la() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
phase_is() { [ "$(la '.local_ai.phase')" = "$1" ]; }
alive() { [ -n "${1:-}" ] && [ "$1" != null ] && kill -0 "$1" 2>/dev/null; }
restarted_from() { [ "$(la '.local_ai.pid')" != "$1" ] && phase_is ready; }
fell_back() { [ "$(last_translator)" = opus-mt ]; }
is_down() { ! alive "$1"; }
translator_is() { tail -n 3 "$plog" 2>/dev/null | grep '"event":"translation"' | tail -n1 | grep -q "\"translator\":\"$1\""; }
last_translator() { grep '"event":"translation"' "$plog" 2>/dev/null | tail -n1 | jq -r .translator; }
# config.toml with the built-in engine, as a first start leaves it.
builtin_config() { printf 'version = 2\n[engine]\nkind = "online"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"; }
sheet() { ctl settings >/dev/null 2>&1; sleep 1.5; }
# The engine controls are below the sheet's fold: turn the wheel over it.
scroll_sheet() { move 1000 450; vin scroll -40; sleep 0.3; vin scroll "${1:-14}"; sleep 0.6; }

hj() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
hjeq() { [ "$(hj "$1")" = "$2" ]; }
hjgt() { [ "$(hj "$1")" -gt "$2" ] 2>/dev/null; }
names() { hj '[.hf.recommended[].name] | join(" | ")'; }
# A models dir of our own: the OCR models linked in, no model file anywhere (so the list offers "Get"),
# and a HOME with no Hugging Face or LM Studio cache either.
picks_prepare() {
  picks_models=$big/local-ai/picks-models-$part
  rm -rf "$picks_models"; mkdir -p "$picks_models" "$state/home"
  local d
  for d in "$root"/.cache/models/*; do
    case $(basename "$d") in tencent__*|google__*|unsloth__*|IndexTeam__*|fumetodev__*|mradermacher__*|rikai-*|*.tsv) continue ;; esac
    ln -sfn "$(readlink -f "$d")" "$picks_models/$(basename "$d")"
  done
  export IWR_MODELS_DIR=$picks_models IWR_HF_MEMORY_KEYRING=1 HOME=$state/home
  unset HF_HOME
}
# The Hub, mirrored: only the file Local AI asks for by its pinned commit (a link to the real one).
mirror_up() {
  local m=$big/local-ai/picks-mirror/serve
  rm -rf "$m"; mkdir -p "$m/files/$hy_repo"
  ln -s "$real_hy" "$m/files/$hy_repo/$hy_file"
  # The mirror serves a pinned commit only when its repo answer names it.
  mkdir -p "$m/api/models/tencent"
  printf '{"sha":"%s"}' "$hy_rev" >"$m/api/models/$hy_repo.json"
  printf '{"chunk_ms":%s}' "${IWR_PICKS_CHUNK_MS:-4}" >"$m/fake.json"
  "$bin/examples/fake-hf" --root "$m" >"$p-fake-hf.out" 2>&1 &
  fake_pid=$!
  wait_until 100 grep -q listening "$p-fake-hf.out"
  export IWR_HF_ENDPOINT=$(sed -n 's/^listening //p' "$p-fake-hf.out")
  echo "mirror at $IWR_HF_ENDPOINT"
  [ -n "$IWR_HF_ENDPOINT" ] || { echo "the mirror did not start" >&2; exit 2; }
}
open_local_ai() {
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; sleep 1
  wait_until 300 hjgt '.hf.recommended | length' 0
}
plain_words() { ! grep -qiE 'qat|q4_|moe|gguf|quantis|mixture' <<<"$1"; }

case $part in
list)
  picks_prepare; builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  open_local_ai
  echo "recommended here: $(names)"
  check four_models_fit_this_pc test "$(hj '.hf.recommended | length')" = 4
  check best_first_and_marked test "$(hj '.hf.recommended[0].best')" = true
  check only_one_best test "$(hj '[.hf.recommended[] | select(.best)] | length')" = 1
  check names_in_plain_words plain_words "$(names)"
  check the_names test "$(names)" = "Gemma 4 26B (best) | Gemma 4 12B (very good) | Gemma 4 E4B (good) | Hy-MT3 1.8B (small and fast)"
  check none_is_on_this_pc test "$(hj '[.hf.recommended[] | select(.on_pc)] | length')" = 0
  scroll_sheet 20; snap recommended-list
  scroll_sheet 10; snap recommended-list-with-engine
  ;;
get | get-real)
  picks_prepare; [ "$part" = get ] && mirror_up; builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  open_local_ai
  check hy_is_offered test "$(hj '[.hf.recommended[] | select(.id == "hy-mt3-1.8b")] | length')" = 1
  check hy_not_yet_on_this_pc test "$(hj '.hf.recommended[] | select(.id == "hy-mt3-1.8b") | .on_pc')" = false
  ctl setting local-get hy-mt3-1.8b >/dev/null
  wait_until 600 hjgt '.hf.download.done' 100000000
  check progress_reported test "$(hj '.hf.download.done')" -gt 0
  scroll_sheet 20; snap get-downloading
  wait_until 3000 hjeq '.hf.download.end.ok' true
  check download_finished test "$(hj '.hf.download.end.ok')" = true
  f=$picks_models/hf/${hy_repo/\//--}/$hy_rev/$hy_file
  check file_at_the_pinned_commit test -f "$f"
  check size_is_models_toml test "$(stat -c %s "$f")" = 1348432160
  check sha256_is_models_toml test "$(sha256sum "$f" | cut -d' ' -f1)" = "$hy_sha"
  check manifest_pins_the_commit grep -q "\"rev\":\"$hy_rev\"" "$picks_models/hf-downloads.jsonl"
  echo "manifest: $(jq -c 'del(.at)' "$picks_models/hf-downloads.jsonl")"
  wait_until 3000 phase_is ready || echo "not ready: $(la .local_ai)"
  check local_ai_ready phase_is ready
  pid=$(la '.local_ai.pid'); check server_is_our_child alive "$pid"
  check model_is_hy_mt3 test "$(la .local_ai.model)" = Hy-MT3-1.8B-Q4_K_M
  check recommended_row_says_in_use test "$(hj '.hf.recommended[] | select(.id == "hy-mt3-1.8b") | .in_use')" = true
  "$IWR_LLAMA_SERVER" --version >"$p-llama-version.txt" 2>&1
  check server_is_llama_cpp_b13007 grep -q "13007" "$p-llama-version.txt"
  wait_until 3000 lines_ge "$want_lines"; sleep 4
  scroll_sheet 20; snap get-in-use
  check translated_by_hy_mt3 test "$(last_translator)" = Hy-MT3-1.8B-Q4_K_M
  check translations_arrived test "$(translations)" -ge 3
  echo "speed: $(la '.local_ai.speed')"
  echo "sample: $(grep '"event":"translation"' "$plog" | tail -n 3 | jq -c '[.translator, .text // .translation]')"
  ctl quit >/dev/null 2>&1; wait "$app_pid" 2>/dev/null; app_pid=
  sleep 1
  check quit_leaves_no_llama_server test "$(alive "$pid" && echo up || echo down)" = down
  if [ "$part" = get ]; then
    echo "mirror saw: $(curl -s "$IWR_HF_ENDPOINT/__stats")"
    check mirror_served_the_pinned_file test "$(curl -s "$IWR_HF_ENDPOINT/__stats" | jq .resolve)" -ge 1
  fi
  ;;
tiers)
  picks_prepare; builtin_config
  dev() { printf 'Available devices:\n  Vulkan0: Test card (%s MiB, %s MiB free)\n' "$1" "$2" >"$state/devices.txt"; }
  export IWR_LOCAL_AI_DEVICES=$state/devices.txt
  dev 6144 5700
  start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  open_local_ai
  check six_gb_gets_hy_mt3_only test "$(names)" = "Hy-MT3 1.8B (small and fast)"
  scroll_sheet 20; snap card-6gb
  for t in "12288 11500|Gemma 4 12B (very good)|card-12gb" "16384 15600|Gemma 4 12B (very good)|card-16gb" "24576 23600|Gemma 4 26B (best)|card-24gb" "8192 8100|Gemma 4 E4B (good)|card-8gb"; do
    IFS='|' read -r mem best tag <<<"$t"
    dev $mem; ctl setting local-refresh x >/dev/null
    wait_until 300 test "$(hj '.hf.recommended[0].name')" = "$best"
    check "best_for_${tag}" test "$(hj '.hf.recommended[0].name')" = "$best"
    echo "$tag: $(names)"
    scroll_sheet 20; snap "$tag"
  done
  ;;
*) echo "unknown part $part" >&2; exit 2 ;;
esac
{ echo "{\"part\":\"$part\",\"display\":$disp,\"loadavg_end\":\"$(cat /proc/loadavg)\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false)}"; } | jq . >"$p-result.json"
echo "$part: fail=$fail"
exit "$fail"
