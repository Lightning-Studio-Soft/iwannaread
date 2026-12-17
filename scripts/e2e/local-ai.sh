#!/usr/bin/env bash
# Local AI on nested sway: the mini novel (tools/minigames) read by
# `iwannaread run`, translated by a local model. Parts:
#
#   scripts/e2e/local-ai.sh baseline|managed|packaged|killed|nogpu|smallgpu|ollama|ollama-tags|server|setup|hf|hf-oauth|hf-real|hf-signin-real <display> <out-dir>
#     hf: Hugging Face against a local mirror (crates/local-ai/examples/fake-hf serving the recorded answers and the real file): token, search,
#     files, download, the model runs, Remove, sign out; hf-oauth: OAuth with PKCE and the device-code flow against its fake authorization server;
#     hf-real: one real fetch from huggingface.co (search, files, download of a 397 MB model, hash check, Remove);
#     hf-signin-real: a real sign-in with the built-in OAuth app; a person opens $out/hf-signin-real-authorize-url.txt and presses Authorize
#     baseline: the old "Local model" engine at d2d9263f (a llama-server the test starts on 18473, engine = local);
#     managed: iwannaread runs llama-server on a model file (+ switching back and forth, quit leaves nothing);
#     packaged: the same with a package's own iwannaread (IWR_LA_APP) and no IWR_LLAMA_SERVER: it must find the packaged llama-server (IWR_LA_EXPECT: regexp of its path);
#     killed: the server is killed twice (restart once, then the built-in fallback); nogpu, smallgpu: a faked PC;
#     ollama: a private Ollama (port 19411, models under .cache/ollama-models); server: a running llama-server (19412);
#     nogpu: also Hy-MT3 1.8B running for real on the processor; ollama-tags: the suggested official tag pulled, used, clean answers
#                                                          the test starts (port 18473), config engine = local
#
# Build first: cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
# Environment: IWR_MODELS_DIR (OCR, default .cache/models), IWR_LLAMA_SERVER (default: the .#llm shell's),
# IWR_LA_GGUF (the model file), IWR_LA_LINES (dialogue lines to wait for, default 6).
# Displays 316-319 and 324-327; runtime dirs /tmp/claude-1000/iwr-rt316..319 and iwr-rt324..327.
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
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
gguf=${IWR_LA_GGUF:-$root/.cache/models/unsloth__Qwen3-0.6B-GGUF/Qwen3-0.6B-Q4_K_M.gguf}
want_lines=${IWR_LA_LINES:-6}
mkdir -p "$out"
rm -f "$out/$part"-* 2>/dev/null
cat /proc/loadavg >"$out/$part-loadavg-start.txt"
pgrep -x iwannaread >/dev/null && echo "note: another iwannaread is running (loadavg $(cat /proc/loadavg))"

e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
mkdir -p "$state/config/iwannaread" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
if [ "$part" = packaged ]; then
  # The app finds the package's own llama-server: no override (server.rs find_server).
  unset IWR_LLAMA_SERVER
else
  if [ -z "${IWR_LLAMA_SERVER:-}" ]; then
    IWR_LLAMA_SERVER=$(ls -d /nix/store/*-llama-cpp-0.6.0/bin/llama-server 2>/dev/null | head -n1)
  fi
  export IWR_LLAMA_SERVER
fi

app_pid=; game_pid=; poll_pid=; srv_pid=; fake_pid=
finish() {
  [ -n "$poll_pid" ] && kill "$poll_pid" 2>/dev/null
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  [ -n "$srv_pid" ] && kill "$srv_pid" 2>/dev/null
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
  # IWR_LA_APP: a package's iwannaread, run without the dev shell's libraries and fonts.
  local app=(env -u LD_LIBRARY_PATH -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u ORT_LIB_LOCATION -u ORT_PREFER_DYNAMIC_LINK "${IWR_LA_APP:-/nonexistent}")
  [ -z "${IWR_LA_APP:-}" ] && app=("$bin/iwannaread")
  "${app[@]}" run --window "iwr-$part" --region "$region" --tm off --log "$plog" \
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

# --- Hugging Face parts (part 2): a local mirror of the Hub, started from the recorded answers ---
hf_models_dir=$big/local-ai/e2e-models
hf_rev=50968a4468ef4233ed78cd7c3de230dd1d61a56b
hf_file=Qwen3-0.6B-Q4_K_M.gguf
hf_token=hf_e2e_fake_token_do_not_use
fake_pid=
hj() { ctl status 2>/dev/null | jq -r "$1" 2>/dev/null; }
hjeq() { [ "$(hj "$1")" = "$2" ]; }
hjgt() { [ "$(hj "$1")" -gt "$2" ] 2>/dev/null; }
hjne() { [ -n "$(hj "$1")" ]; }
# A models dir of our own (OCR models linked in), so downloads never touch the shared one.
hf_prepare() {
  mkdir -p "$hf_models_dir"
  rm -rf "$hf_models_dir/hf" "$hf_models_dir/hf-downloads.jsonl"
  local d
  for d in "$root"/.cache/models/*; do ln -sfn "$(readlink -f "$d")" "$hf_models_dir/$(basename "$d")"; done
  export IWR_MODELS_DIR=$hf_models_dir IWR_HF_MEMORY_KEYRING=1
}
# The mirror: the repo and search answers recorded from huggingface.co (crates/local-ai/tests/data) and
# the real file, behind fake-hf. $1 is its fake.json.
hf_mirror_up() {
  local m=$big/local-ai/hf-mirror/serve
  rm -rf "$m"; mkdir -p "$m/api/models/unsloth" "$m/files/unsloth/Qwen3-0.6B-GGUF"
  cp "$root/crates/local-ai/tests/data/hf-repo-qwen3-0.6b.json" "$m/api/models/unsloth/Qwen3-0.6B-GGUF.json"
  cp "$root/crates/local-ai/tests/data/hf-search-qwen3-0.6b.json" "$m/api/search.json"
  ln -s "$gguf" "$m/files/unsloth/Qwen3-0.6B-GGUF/$hf_file"
  printf '%s' "$1" >"$m/fake.json"; hf_mirror=$m
  "$bin/examples/fake-hf" --root "$m" >"$p-fake-hf.out" 2>&1 &
  fake_pid=$!
  wait_until 100 grep -q listening "$p-fake-hf.out"
  export IWR_HF_ENDPOINT=$(sed -n 's/^listening //p' "$p-fake-hf.out")
  echo "mirror at $IWR_HF_ENDPOINT"
}
fake_stats() { curl -s "$IWR_HF_ENDPOINT/__stats"; }
# Nothing the user typed or was given may be on disk or in a log.
no_token_anywhere() { ! grep -rIl "$1" "$state" "$out" "$hf_models_dir/hf-downloads.jsonl" 2>/dev/null | grep -v "/fake.json$" | grep -q .; }
hf_sheet() { # engine local-ai, managed, the Hugging Face part open
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; sleep 1
  ctl setting hf-open x >/dev/null; sleep 1
}

case $part in
baseline)
  # What the real-card PC runs: llama-server by hand on 18473 (scripts/remote/local-model.sh's flags), the saved engine "local".
  "$IWR_LLAMA_SERVER" -m "$gguf" --alias baseline --host 127.0.0.1 --port 18473 -ngl 999 -c 8192 -np 2 -fa auto --jinja \
    --swa-full --ctx-checkpoints 0 >"$p-llama.log" 2>&1 &
  srv_pid=$!
  wait_until 1800 curl -sf http://127.0.0.1:18473/health >/dev/null || { echo "llama-server did not come up"; exit 1; }
  printf 'version = 2\n[engine]\nkind = "local"\nmodel = "baseline"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  wait_until 3000 lines_ge "$want_lines"
  sleep 4; snap lines
  check translations_arrived test "$(translations)" -ge 3
  check engine_is_llama grep -q '"translator":"llama"\|llama' "$p-app.stderr" "$plog"
  ;;
managed)
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; sleep 0.5
  # The red notice over the bar with the sheet closed: it wraps inside the bar.
  click 1242 47; sleep 1; snap notice-sheet-closed; sheet; ctl setting local-way managed >/dev/null; sleep 1
  scroll_sheet 14; snap sheet-local-ai-chosen
  ctl setting local-model "$gguf" >/dev/null
  wait_until 1800 phase_is ready || { echo "not ready: $(la .local_ai)"; }
  check local_ai_ready phase_is ready
  pid=$(la '.local_ai.pid'); echo "llama-server pid $pid"
  check server_is_our_child alive "$pid"
  check speed_check_ran test "$(la '.local_ai.speed.line_p50_ms')" != null
  echo "speed: $(la '.local_ai.speed')"
  wait_until 600 translator_is "$(basename "$gguf" .gguf)" || true
  wait_until 3000 lines_ge "$want_lines"; sleep 4; snap translated
  check translated_by_the_model test "$(last_translator)" = "$(basename "$gguf" .gguf)"
  # Back to the built-in engine: the server goes; again: a new one comes.
  ctl setting engine built-in >/dev/null
  wait_until 100 phase_is off; wait_until 100 is_down "$pid"
  check server_stopped_with_the_engine test "$(alive "$pid" && echo up || echo down)" = down
  ctl setting engine local-ai >/dev/null
  wait_until 1800 phase_is ready
  pid2=$(la '.local_ai.pid'); check back_and_forth_ready alive "$pid2"
  scroll_sheet 14; snap sheet-back-and-forth
  ctl quit >/dev/null 2>&1; wait "$app_pid" 2>/dev/null; app_pid=
  sleep 1
  check quit_leaves_no_llama_server test "$(alive "$pid2" && echo up || echo down)" = down
  ;;
packaged)
  # A package's own iwannaread (IWR_LA_APP) with no IWR_LLAMA_SERVER: "Run by iwannaread" must find and start the
  # llama-server the package ships (IWR_LA_EXPECT: a regexp for that server's real path), and translate the novel.
  : "${IWR_LA_APP:?set IWR_LA_APP to a package iwannaread}" "${IWR_LA_EXPECT:?set IWR_LA_EXPECT to a regexp for the packaged llama-server path}"
  builtin_config; start_game; start_app
  check no_server_override_in_the_apps_environment test "$(tr '\0' '\n' <"/proc/$app_pid/environ" | grep -c '^IWR_LLAMA_SERVER=')" = 0
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; sleep 1
  scroll_sheet 14; snap sheet-run-by-iwannaread
  ctl setting local-model "$gguf" >/dev/null
  wait_until 1800 phase_is ready || { echo "not ready: $(la .local_ai)"; }
  check local_ai_ready phase_is ready
  pid=$(la '.local_ai.pid'); echo "llama-server pid $pid"
  check server_is_our_child alive "$pid"
  exe=$(readlink "/proc/$pid/exe"); echo "llama-server exe $exe"
  echo "$exe" >"$p-server-exe.txt"
  check server_is_the_packages_own grep -Eq "$IWR_LA_EXPECT" <<<"$exe"
  check server_parent_is_the_app test "$(awk '{print $4}' "/proc/$pid/stat")" = "$app_pid"
  { echo "== command line"; tr '\0' ' ' <"/proc/$pid/cmdline"; echo; echo "== libraries it loaded (from the package)"; grep -E 'libggml|libllama|libvulkan|libmtmd' "/proc/$pid/maps" | awk '{print $6}' | sort -u; } >"$p-server-maps.txt"
  check vulkan_backend_loaded grep -q 'libggml-vulkan' "$p-server-maps.txt"
  echo "devices: $(la '.local_ai')" >"$p-local-ai-status.txt"
  check speed_check_ran test "$(la '.local_ai.speed.line_p50_ms')" != null
  wait_until 600 translator_is "$(basename "$gguf" .gguf)" || true
  wait_until 3000 lines_ge "$want_lines"; sleep 4; snap translated
  check translated_by_the_model test "$(last_translator)" = "$(basename "$gguf" .gguf)"
  ctl setting engine built-in >/dev/null
  wait_until 100 phase_is off; wait_until 100 is_down "$pid"
  check server_stopped_with_the_engine test "$(alive "$pid" && echo up || echo down)" = down
  ctl setting engine local-ai >/dev/null
  wait_until 1800 phase_is ready
  pid2=$(la '.local_ai.pid'); check back_and_forth_ready alive "$pid2"
  ctl quit >/dev/null 2>&1; wait "$app_pid" 2>/dev/null; app_pid=
  sleep 1
  check quit_leaves_no_llama_server test "$(alive "$pid2" && echo up || echo down)" = down
  ;;
killed)
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; ctl setting local-model "$gguf" >/dev/null
  wait_until 1800 phase_is ready; pid=$(la '.local_ai.pid'); check ready_first alive "$pid"
  wait_until 600 gt "$plog" translation 1
  kill -9 "$pid"
  wait_until 1800 restarted_from "$pid"
  pid2=$(la '.local_ai.pid'); check restarted_once alive "$pid2"; check new_server test "$pid2" != "$pid"
  kill -9 "$pid2"; snap after-second-kill
  :
  wait_until 600 phase_is failed
  check gave_up_after_second_death phase_is failed
  snap fallback-notice
  check reason_has_no_server_log test "$(la '.local_ai.reason' | grep -c 'slot\|print_timing\|n_tokens')" = 0
  check reason_is_plain grep -q 'the model server stopped working' <<<"$(la '.local_ai.reason')"
  echo "reason: $(la '.local_ai.reason')"
  wait_until 900 fell_back
  check fell_back_to_built_in test "$(last_translator)" = opus-mt
  wait_until 600 lines_ge "$((want_lines + 2))"; sleep 3
  ;;
nogpu | smallgpu)
  # nogpu: a PC with no usable card (ADR 0004, amended 2026-12-05). Qwen3 0.6B is refused with a reason that names
  # Hy-MT3 1.8B; Hy-MT3 1.8B then really runs on the processor (`--device none -ngl 0 -t N`, no card is faked
  # beyond the empty list) and translates. smallgpu: a card too small for the model is refused as before.
  builtin_config
  hygguf=${IWR_LA_HY_GGUF:-$root/.cache/models/tencent__Hy-MT3-1.8B-GGUF/Hy-MT3-1.8B-Q4_K_M.gguf}
  if [ "$part" = nogpu ]; then printf 'Available devices:\n  (none)\n' >"$state/devices.txt"
  else printf 'Available devices:\n  Vulkan0: Small Card (RADV FAKE) (1024 MiB, 900 MiB free)\n' >"$state/devices.txt"; fi
  export IWR_LOCAL_AI_DEVICES=$state/devices.txt
  start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; ctl setting local-model "$gguf" >/dev/null
  wait_until 300 phase_is failed
  check cannot_run_here phase_is failed
  echo "reason: $(la '.local_ai.reason')"
  check reason_in_plain_words grep -q "Local AI is not available" <<<"$(la '.local_ai.reason')"
  check no_log_lines_in_the_reason test "$(la ".local_ai.reason" | grep -c "slot\|print_timing\|n_tokens")" = 0
  check no_retry_offered test "$(la '.local_ai.retry_helps')" = "$([ "$part" = nogpu ] && echo false || echo true)"
  if [ "$part" = nogpu ]; then
    check reason_names_the_model_that_works grep -q "only Hy-MT3 1.8B runs without one" <<<"$(la '.local_ai.reason')"
    check not_on_the_processor test "$(la '.local_ai.on_processor')" = false
    check recommended_is_the_small_model_only test "$(hj '[.hf.recommended[].id] | join(",")')" = hy-mt3-1.8b
    check recommended_says_processor test "$(hj '.hf.recommended[0].on_processor')" = true
  fi
  wait_until 600 lines_ge "$want_lines"; sleep 3; scroll_sheet 24; snap refused-with-reason
  check built_in_still_translates test "$(last_translator)" = opus-mt
  if [ "$part" = nogpu ]; then
    # Hy-MT3 1.8B on the processor, for real.
    [ -f "$hygguf" ] || { echo "no $hygguf"; exit 1; }
    ctl setting local-model "$hygguf" >/dev/null
    wait_until 3000 phase_is ready; check runs_on_the_processor phase_is ready
    check status_says_processor test "$(la '.local_ai.on_processor')" = true
    pid=$(la '.local_ai.pid'); check server_running alive "$pid"
    tr '\0' ' ' <"/proc/$pid/cmdline" >"$p-llama-cmdline.txt"; echo "llama-server: $(cat "$p-llama-cmdline.txt")"
    check server_has_no_device grep -q -- '--device none -ngl 0 -t [234] ' "$p-llama-cmdline.txt"
    check server_not_offloaded test "$(grep -c -- '-ngl 999' "$p-llama-cmdline.txt")" = 0
    echo "speed: $(la '.local_ai.speed')"; echo "summary: $(la '.local_ai.speed.summary')"
    cat /proc/loadavg >"$p-loadavg-speed.txt"; taskset -pc "$pid" >"$p-server-affinity.txt" 2>&1
    check speed_line_reads_plainly grep -q "^A line takes .* on this PC (the first text in " <<<"$(la '.local_ai.speed.summary')"
    check no_zero_seconds test "$(la '.local_ai.speed.summary' | grep -c '0\.0 s')" = 0
    sleep 5; scroll_sheet 24; snap hy-mt3-ready-on-the-processor
    wait_until 3000 lines_ge "$((want_lines + 2))"; wait_until 3000 translator_is Hy-MT3-1.8B-Q4_K_M; sleep 1
    check translated_by_hy_mt3 test "$(last_translator)" = Hy-MT3-1.8B-Q4_K_M
    snap translated-by-hy-mt3-on-the-processor
    grep '"event":"translation"' "$plog" | tail -n 4 | jq -c '{translator, text}' >"$p-last-translations.jsonl" 2>/dev/null
    cat "$p-last-translations.jsonl"
    ctl setting engine online >/dev/null; sleep 2
    check server_stopped_when_switched_away test "$(alive "$pid" && echo up || echo down)" = down
  fi
  ;;
ollama)
  ob=$(ls -d /nix/store/*-ollama-0.40.0/bin/ollama 2>/dev/null | head -n1)
  oport=19411; export OLLAMA_HOST=127.0.0.1:$oport
  mkdir -p "$big/local-ai/ollama-models" "$state/ohome"
  OLLAMA_MODELS="$big/local-ai/ollama-models" HOME="$state/ohome" OLLAMA_NOPRUNE=1 "$ob" serve >"$p-ollama.log" 2>&1 &
  srv_pid=$!
  wait_until 300 curl -sf "http://127.0.0.1:$oport/api/tags" >/dev/null || { echo "ollama did not start"; exit 1; }
  printf 'FROM %s\n' "$gguf" >"$state/Modelfile"
  OLLAMA_MODELS="$big/local-ai/ollama-models" HOME="$state/ohome" "$ob" create iwr-test-small -f "$state/Modelfile" >"$p-ollama-create.log" 2>&1
  tail -n2 "$p-ollama-create.log"
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way ollama >/dev/null; sleep 2
  scroll_sheet 14; snap sheet-ollama-found
  ctl setting local-model iwr-test-small >/dev/null
  wait_until 1800 phase_is ready; check ollama_ready phase_is ready
  echo "speed: $(la '.local_ai.speed')"
  wait_until 3000 lines_ge "$want_lines"; sleep 4; snap translated-by-ollama
  check translated_by_ollama test "$(last_translator)" = iwr-test-small
  # Ollama stops mid-run.
  kill "$srv_pid"; wait "$srv_pid" 2>/dev/null; srv_pid=
  wait_until 900 phase_is failed
  check ollama_stop_noticed phase_is failed
  echo "reason: $(la '.local_ai.reason')"
  wait_until 900 fell_back
  check fell_back_after_ollama_stopped test "$(last_translator)" = opus-mt
  sleep 3; snap ollama-stopped
  ;;
ollama-tags)
  # The Ollama way suggests the library's own tags for this PC's memory (a faked 8 GB card: gemma4:e4b-it-qat), and
  # that tag really works: pulled into a private Ollama (19411, models under $big/ollama; never the
  # user's own 11434), used, translating with thinking off and a clean answer. The pull takes longer than the novel, so
  # the app and the game are started twice: before the pull (the suggestion), and after it (the tag in use).
  ob=$(ls -d /nix/store/*-ollama-0.40.0/bin/ollama 2>/dev/null | head -n1)
  oport=19411; export OLLAMA_HOST=127.0.0.1:$oport
  omodels=$big/ollama; tag=gemma4:e4b-it-qat
  mkdir -p "$omodels" "$state/ohome"
  printf 'Available devices:\n  Vulkan0: Fake Card (8192 MiB, 8100 MiB free)\n' >"$state/devices.txt"
  export IWR_LOCAL_AI_DEVICES=$state/devices.txt
  # OLLAMA_IGPU_ENABLE: Ollama drops an integrated GPU by default, and E4B on this machine's loaded cores
  # timed out the speed check (120 s a line); the Radeon 8060S gives it a GPU.
  OLLAMA_IGPU_ENABLE=1 OLLAMA_MODELS="$omodels" HOME="$state/ohome" OLLAMA_NOPRUNE=1 "$ob" serve >"$p-ollama.log" 2>&1 &
  srv_pid=$!
  wait_until 300 curl -sf "http://127.0.0.1:$oport/api/tags" >/dev/null || { echo "ollama did not start"; exit 1; }
  ollama_has() { curl -s "http://127.0.0.1:$oport/api/tags" | jq -e --arg t "$tag" '.models[] | select(.name == $t)' >/dev/null; }
  ocli() { OLLAMA_HOST="127.0.0.1:$oport" OLLAMA_MODELS="$omodels" HOME="$state/ohome" "$ob" "$@"; }
  ollama_has && { ocli rm "$tag" >/dev/null 2>&1; echo "removed $tag so that the pull is a real one"; }
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way ollama >/dev/null; sleep 2
  scroll_sheet 14; snap suggested-before-the-pull
  check not_installed_yet test "$(ollama_has && echo yes || echo no)" = no
  ctl quit >/dev/null 2>&1; wait_until 300 test "$(kill -0 "$app_pid" 2>/dev/null && echo up || echo down)" = down
  kill "$game_pid" 2>/dev/null; game_pid=
  # The pull: Ollama's own CLI against the private server.
  begin=$(date +%s)
  ocli pull "$tag" >"$p-ollama-pull.log" 2>&1
  echo "pull took $(( $(date +%s) - begin )) s"; tr '\r' '\n' <"$p-ollama-pull.log" | tail -n 3
  check tag_pulled ollama_has
  curl -s "http://127.0.0.1:$oport/api/tags" | jq '.models' >"$p-ollama-tags.json"
  # Thinking off, straight to Ollama's /v1 as the app asks (reasoning_effort none): no reasoning comes back.
  curl -s "http://127.0.0.1:$oport/v1/chat/completions" -d "{\"model\":\"$tag\",\"reasoning_effort\":\"none\",\"temperature\":0.1,\"messages\":[{\"role\":\"system\",\"content\":\"Translate the Japanese to English. Reply with the translation only.\"},{\"role\":\"user\",\"content\":\"おはよう、今日はいい天気だね。\"}]}" >"$p-ollama-probe.json"
  jq -c '{content: .choices[0].message.content, reasoning: (.choices[0].message.reasoning // .choices[0].message.reasoning_content // null)}' "$p-ollama-probe.json"
  check probe_has_no_reasoning test "$(jq -r '(.choices[0].message.reasoning // .choices[0].message.reasoning_content // "") | length' "$p-ollama-probe.json")" = 0
  start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way ollama >/dev/null; sleep 2
  scroll_sheet 14; snap suggested-after-the-pull
  ctl setting local-model "$tag" >/dev/null
  wait_until 6000 phase_is ready; check ollama_tag_ready phase_is ready
  echo "speed: $(la '.local_ai.speed')"
  cat /proc/loadavg >"$p-loadavg-speed.txt"
  wait_until 6000 lines_ge "$want_lines"; wait_until 3000 translator_is "$tag"; sleep 1; scroll_sheet 14; snap translated-by-the-official-tag
  check translated_by_the_tag test "$(last_translator)" = "$tag"
  grep '"event":"translation"' "$plog" | jq -c 'select(.translator == "'"$tag"'") | {translator, text}' >"$p-translations.jsonl"
  cat "$p-translations.jsonl"
  check some_answers test "$(wc -l <"$p-translations.jsonl")" -ge 3
  check answers_are_clean test "$(jq -r .text "$p-translations.jsonl" | LC_ALL=C.UTF-8 grep -c -i -E '<think|thinking|^["“]|[ぁ-んァ-ヶ一-龯]|^$')" = 0
  kill "$srv_pid"; wait "$srv_pid" 2>/dev/null; srv_pid=
  ;;
server)
  sport=19412
  "$IWR_LLAMA_SERVER" -m "$gguf" --alias ext-model --host 127.0.0.1 --port $sport -ngl 999 -c 8192 -np 2 -fa auto --jinja >"$p-llama.log" 2>&1 &
  srv_pid=$!
  wait_until 1800 curl -sf "http://127.0.0.1:$sport/health" >/dev/null || { echo "server did not come up"; exit 1; }
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet
  ctl setting engine local-ai >/dev/null; ctl setting local-way server >/dev/null
  ctl setting local-url "http://127.0.0.1:1/v1" >/dev/null   # a wrong address first
  wait_until 300 phase_is failed; check wrong_url_fails phase_is failed; echo "reason: $(la '.local_ai.reason')"
  scroll_sheet 14; snap wrong-url
  ctl setting local-url "http://127.0.0.1:$sport/v1" >/dev/null
  wait_until 1800 phase_is ready; check running_server_ready phase_is ready
  echo "speed: $(la '.local_ai.speed')"
  wait_until 3000 lines_ge "$want_lines"; sleep 4; snap translated-by-running-server
  check translated_by_running_server test "$(last_translator)" = ext-model
  check app_started_no_server_of_its_own test "$(la '.local_ai.pid')" = null
  ;;
edges)
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  sheet; ctl setting engine local-ai >/dev/null
  # A model file that is not one: llama-server refuses it; the app says so and keeps translating.
  head -c 4096 /dev/urandom >"$state/corrupt.gguf"
  ctl setting local-way managed >/dev/null; ctl setting local-model "$state/corrupt.gguf" >/dev/null
  wait_until 1800 phase_is failed
  check corrupt_gguf_fails phase_is failed; echo "reason: $(la '.local_ai.reason')"
  scroll_sheet 14; snap corrupt-gguf
  # A server that answers but lists no models.
  printf 'no_models=1\nanswer=Hello there.\n' >"$state/nomodels.txt"
  "$root/target/debug/examples/fake-llama" -m "$state/nomodels.txt" --port 19413 >"$p-fake.log" 2>&1 &
  srv_pid=$!
  wait_until 100 curl -sf http://127.0.0.1:19413/health >/dev/null
  ctl setting local-way server >/dev/null; ctl setting local-url http://127.0.0.1:19413/v1 >/dev/null
  wait_until 900 phase_is failed
  check empty_server_says_so phase_is failed; echo "reason: $(la '.local_ai.reason')"
  scroll_sheet 14; snap server-without-models
  # Back to the built-in engine at any time.
  ctl setting engine built-in >/dev/null
  wait_until 100 phase_is off; check back_to_built_in phase_is off
  wait_until 600 lines_ge "$want_lines"; check built_in_translates test "$(last_translator)" = opus-mt
  ;;
setup)
  # The setup's engine step offers Local AI, and a pick there is the same as in Settings.
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  step_is() { [ "$(ctl status 2>/dev/null | jq -r '.setup_step // "none"')" = "$1" ]; }
  ctl setup >/dev/null; sleep 2
  ctl setting setup next >/dev/null; wait_until 30 step_is preset; sleep 2
  ctl setting setup next >/dev/null; wait_until 30 step_is source; sleep 2
  ctl setting source pc >/dev/null; ctl setting setup next >/dev/null
  wait_until 30 step_is permission; sleep 2; ctl setting setup next >/dev/null
  wait_until 30 step_is engine; check setup_reaches_the_engine_step step_is engine; sleep 2
  ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null; ctl setting local-model "$gguf" >/dev/null
  wait_until 1800 phase_is ready; check setup_pick_starts_local_ai phase_is ready
  sleep 2; snap setup-engine-local-ai
  ctl setting setup next >/dev/null; wait_until 30 step_is names; sleep 1
  ctl setting setup finish >/dev/null; sleep 2
  wait_until 3000 lines_ge "$want_lines"; check translated_after_setup test "$(last_translator)" = "$(basename "$gguf" .gguf)"
  ;;
hf)
  hf_prepare; hf_mirror_up "{\"client_id\":\"fake-client\",\"token\":\"$hf_token\",\"chunk_ms\":40}"
  # Empty: the built-in client id turned off, so the token box is alone.
  export IWR_HF_CLIENT_ID=
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  hf_sheet
  check oauth_hidden_without_a_client_id test "$(hj .hf.oauth)" = false
  unset IWR_HF_CLIENT_ID
  scroll_sheet 20; snap hf-open-signed-out
  # A wrong token is refused with a plain sentence; the right one is kept and named.
  ctl setting hf-token hf_wrong_token >/dev/null; wait_until 100 hjne '.hf.message // empty'
  check wrong_token_refused grep -q "did not accept" <<<"$(hj .hf.message)"
  ctl setting hf-token "$hf_token" >/dev/null; wait_until 100 hjeq '.hf.account' fake-user
  check token_kept_and_account_named test "$(hj .hf.account)" = fake-user
  check token_never_in_the_status no_token_anywhere "$hf_token"
  scroll_sheet 20; snap hf-signed-in
  # Search, the files of a repo, what fits.
  ctl setting hf-search qwen3-0.6b >/dev/null; wait_until 100 hjgt '.hf.hits | length' 0
  check search_finds_the_repo test "$(hj '.hf.hits[0]')" = unsloth/Qwen3-0.6B-GGUF
  scroll_sheet 20; snap hf-search-results
  ctl setting hf-repo unsloth/Qwen3-0.6B-GGUF >/dev/null; wait_until 100 hjeq '.hf.repo.id' unsloth/Qwen3-0.6B-GGUF
  check repo_pinned_to_a_commit test "$(hj .hf.repo.rev)" = "$hf_rev"
  check q4_size_from_the_hub test "$(hj '.hf.repo.choices[] | select(.label == "Q4_K_M") | .bytes')" = 396705472
  check fit_is_marked test "$(hj '[.hf.repo.choices[].fit] | unique | length')" -ge 1
  check free_disk_shown test "$(hj '.hf.free')" != null
  scroll_sheet 20; snap hf-repo-files
  # Download: progress while it runs, then the file is there with the Hub's hash.
  ctl setting hf-get Q4_K_M >/dev/null
  wait_until 100 hjgt '.hf.download.done' 5000000
  scroll_sheet 20; snap hf-downloading
  check progress_reported test "$(hj '.hf.download.done')" -gt 0
  wait_until 1500 hjeq '.hf.download.end.ok' true
  check download_finished test "$(hj '.hf.download.end.ok')" = true
  f=$hf_models_dir/hf/unsloth--Qwen3-0.6B-GGUF/$hf_rev/$hf_file
  check file_in_the_models_dir test -f "$f"
  check sha256_is_the_hubs test "$(sha256sum "$f" | cut -d' ' -f1)" = ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a
  check manifest_has_one_line test "$(wc -l <"$hf_models_dir/hf-downloads.jsonl")" = 1
  echo "manifest: $(jq -c 'del(.at)' "$hf_models_dir/hf-downloads.jsonl")"
  check manifest_pins_the_commit grep -q "\"rev\":\"$hf_rev\"" "$hf_models_dir/hf-downloads.jsonl"
  # It is the model in use: llama-server runs it and the game is translated by it.
  wait_until 1800 phase_is ready; check downloaded_model_runs phase_is ready
  check model_is_the_download test "$(la .local_ai.model)" = Qwen3-0.6B-Q4_K_M
  check listed_as_a_model grep -q "Qwen3 0.6B" <<<"$(hj '.hf.model_list | join(",")')"
  wait_until 3000 lines_ge "$want_lines"; sleep 3
  check translated_by_the_download test "$(last_translator)" = Qwen3-0.6B-Q4_K_M
  check downloaded_list_has_it test "$(hj '.hf.downloaded | length')" = 1
  ctl setting hf-back x >/dev/null; sleep 1
  scroll_sheet 20; snap hf-model-in-use
  # Remove the model: files, manifest line and folders go; the server stops.
  pid=$(la .local_ai.pid)
  ctl setting hf-remove qwen3 >/dev/null; wait_until 200 test ! -d "$hf_models_dir/hf"
  check remove_deletes_the_file test ! -f "$f"
  check remove_deletes_the_manifest_line test "$(wc -c <"$hf_models_dir/hf-downloads.jsonl")" = 0
  check remove_leaves_no_folder test ! -d "$hf_models_dir/hf"
  wait_until 100 is_down "$pid"; check server_stopped_with_the_model is_down "$pid"
  scroll_sheet 20; snap hf-removed
  # Sign out deletes the token.
  ctl setting hf-signout x >/dev/null; wait_until 100 hjeq '.hf.account' null
  check signed_out test "$(hj .hf.account)" = null
  scroll_sheet 20; snap hf-signed-out
  check token_not_in_any_file_or_log no_token_anywhere "$hf_token"
  echo "mirror saw: $(fake_stats)"
  check mirror_saw_the_token_only_as_a_header test "$(fake_stats | jq .bearer_ok)" -gt 0
  ;;
hf-oauth)
  hf_prepare; hf_mirror_up "{\"client_id\":\"fake-client\",\"token\":\"$hf_token\",\"device_pending\":2}"
  # The "browser": ask the Hub's authorize page and follow its redirect back to the app.
  cat >"$state/browser.sh" <<'EOT'
#!/usr/bin/env bash
loc=$(curl -s -o /dev/null -D - "$1" | tr -d '\r' | awk 'tolower($1)=="location:"{print $2}')
echo "$1 -> ${loc%%\?*}" >>"$BROWSER_LOG"
[ -n "$loc" ] && curl -s -o /dev/null "$loc"
exit 0
EOT
  chmod +x "$state/browser.sh"; export IWR_BROWSER=$state/browser.sh BROWSER_LOG=$p-browser.log
  printf 'version = 2\n[engine]\nkind = "online"\n[advanced]\nhf_client_id = "fake-client"\n' >"$XDG_CONFIG_HOME/iwannaread/config.toml"
  start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  hf_sheet
  check oauth_shown_with_a_client_id test "$(hj .hf.oauth)" = true
  scroll_sheet 20; snap hf-oauth-buttons
  ctl setting hf-signin x >/dev/null; wait_until 150 hjeq '.hf.account' fake-user
  check browser_sign_in_gives_the_account test "$(hj .hf.account)" = fake-user
  s=$(fake_stats); echo "mirror saw: $s"
  check scopes_are_the_ones_asked_for test "$(jq -r .last_scope <<<"$s")" = "openid profile gated-repos"
  check redirect_is_loopback_callback grep -Eq '^http://127\.0\.0\.1:[0-9]+/callback$' <<<"$(jq -r .last_redirect <<<"$s")"
  check pkce_exchange_succeeded test "$(jq .token_requests <<<"$s")" -ge 1
  check browser_got_the_authorize_url grep -q "/oauth/authorize" "$p-browser.log"
  scroll_sheet 20; snap hf-oauth-signed-in
  ctl setting hf-signout x >/dev/null; wait_until 100 hjeq '.hf.account' null
  check sign_out_clears_the_account test "$(hj .hf.account)" = null
  # The code flow: a code to type, then approved.
  ctl setting hf-signin-code x >/dev/null; wait_until 100 hjeq '.hf.sign_in.code // empty' ABCD-EFGH
  check device_code_shown test "$(hj .hf.sign_in.code)" = ABCD-EFGH
  scroll_sheet 20; snap hf-device-code
  wait_until 300 hjeq '.hf.account' fake-user
  check device_flow_gives_the_account test "$(hj .hf.account)" = fake-user
  ctl setting hf-signout x >/dev/null; wait_until 100 hjeq '.hf.account' null
  # The user says no on huggingface.co.
  printf '%s' "{\"client_id\":\"fake-client\",\"token\":\"$hf_token\",\"deny\":true}" >"$hf_mirror/fake.json"
  ctl setting hf-signin x >/dev/null; wait_until 150 hjeq '.hf.sign_in.end.ok' false
  check denied_is_plain test "$(hj .hf.sign_in.line)" = "Signing in was cancelled."
  check denied_leaves_nobody_signed_in test "$(hj .hf.account)" = null
  scroll_sheet 20; snap hf-oauth-denied
  check token_not_in_any_file_or_log no_token_anywhere "$hf_token"
  ;;
hf-real)
  # One real fetch from huggingface.co (no mirror): search, the files with their hashes, the download.
  hf_prepare; unset IWR_HF_ENDPOINT
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  hf_sheet
  ctl setting hf-search qwen3-0.6b >/dev/null; wait_until 300 hjgt '.hf.hits | length' 0
  check real_search_finds_the_repo grep -q "unsloth/Qwen3-0.6B-GGUF" <<<"$(hj '.hf.hits | join(" ")')"
  ctl setting hf-repo unsloth/Qwen3-0.6B-GGUF >/dev/null; wait_until 300 hjeq '.hf.repo.id' unsloth/Qwen3-0.6B-GGUF
  echo "real repo: rev $(hj .hf.repo.rev), $(hj '.hf.repo.choices | length') files, free $(hj .hf.free)"
  check real_files_listed test "$(hj '.hf.repo.choices | length')" -ge 3
  check real_q4_size test "$(hj '.hf.repo.choices[] | select(.label == "Q4_K_M") | .bytes')" = 396705472
  scroll_sheet 20; snap hf-real-files
  ctl setting hf-get Q4_K_M >/dev/null
  wait_until 100 hjgt '.hf.download.done' 1000000
  scroll_sheet 20; snap hf-real-downloading
  wait_until 6000 hjeq '.hf.download.end.ok' true
  check real_download_finished test "$(hj '.hf.download.end.ok')" = true
  f=$(ls "$hf_models_dir"/hf/unsloth--Qwen3-0.6B-GGUF/*/$hf_file 2>/dev/null | head -n1)
  check real_sha256_matches test "$(sha256sum "$f" | cut -d' ' -f1)" = ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a
  check real_same_bytes_as_the_cached_copy cmp -s "$f" "$gguf"
  ctl setting hf-remove qwen3 >/dev/null; wait_until 200 test ! -d "$hf_models_dir/hf"
  check real_remove test ! -f "$f"
  ;;
hf-signin-real)
  # A real "Sign in with Hugging Face" with iwannaread's own OAuth app. It needs a person: the
  # authorize URL is written to $p-authorize-url.txt; open it in a browser signed in to
  # huggingface.co on this machine and press Authorize within 10 minutes. The browser then
  # calls the app's loopback callback. The token lives only in the memory keyring.
  hf_prepare; unset IWR_HF_ENDPOINT IWR_HF_CLIENT_ID
  cat >"$state/browser.sh" <<EOT
#!/usr/bin/env bash
printf '%s\n' "\$1" >"$p-authorize-url.txt"
EOT
  chmod +x "$state/browser.sh"; export IWR_BROWSER=$state/browser.sh
  builtin_config; start_game; start_app
  wait_until 600 gt "$plog" capture_started 0
  hf_sheet
  check oauth_shown_with_the_built_in_client_id test "$(hj .hf.oauth)" = true
  ctl setting hf-signin x >/dev/null; wait_until 100 test -s "$p-authorize-url.txt"
  check authorize_url_names_the_built_in_app grep -q "client_id=de0c3c29-8b15-4ede-8ef2-52b7a89c3d20" "$p-authorize-url.txt"
  check authorize_url_redirects_to_loopback grep -Eq "redirect_uri=http%3A%2F%2F127\.0\.0\.1%3A[0-9]+%2Fcallback" "$p-authorize-url.txt"
  echo "OPEN: $(cat "$p-authorize-url.txt")"
  wait_until 6000 hjne '.hf.account // empty'
  check real_sign_in_names_the_account hjne '.hf.account // empty'
  # The account is a real person's: never print it, and blur it in the screenshot before committing.
  echo "signed in: $(hjne '.hf.account // empty' && echo yes || echo no)"
  scroll_sheet 20; snap hf-signin-real-signed-in
  ctl setting hf-signout x >/dev/null; wait_until 100 hjeq '.hf.account' null
  check sign_out_clears_the_account test "$(hj .hf.account)" = null
  ;;
*) echo "unknown part $part" >&2; exit 2 ;;
esac
{ echo "{\"part\":\"$part\",\"display\":$disp,\"loadavg_end\":\"$(cat /proc/loadavg)\",\"translations\":$(translations),\"lines_read\":$(lines_read),\"pass\":$([ "$fail" = 0 ] && echo true || echo false)}"; } | jq . >"$p-result.json"
echo "$part: fail=$fail"
exit "$fail"
