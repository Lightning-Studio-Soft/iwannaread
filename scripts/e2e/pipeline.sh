#!/usr/bin/env bash
# L3 end-to-end test of `iwannaread run` (overlay + pipeline in one process):
# a fullscreen fake game shows Japanese text, real clicks through the overlay
# advance it, and every line must come back translated in the overlay within
# the latency budget, with no self-OCR and no focus theft.
#
#   scripts/e2e/pipeline.sh <cosmic|kde> <display> <out-dir> [vn|area]
#
#   vn    a visual novel (tools/stimulus --script scripts/e2e/pipeline-vn.txt),
#         subtitle bar; the second half of the lines with the bar covering the
#         dialogue box (`anchor cover`), so a capture that saw the overlay
#         would read it. Then pause/resume, and two lines that come back
#         (translation-memory hits).
#   area  the rhythm-game screen (--scene rhythm, scripts/e2e/pipeline-lyrics.txt):
#         the lyric area is picked with a real drag in the picker and
#         "Translate here", then the lyrics change and the in-place blocks follow.
#
# cosmic: nested cosmic-comp (scripts/nested/session.sh); capture is
#         ext-image-copy-capture of the game's toplevel, no dialog.
# kde:    kwin_wayland --virtual with xdg-desktop-portal-kde, PipeWire and
#         WirePlumber on a private bus (spikes/capture/portal-persist/scripts);
#         the portal's picker is clicked with injected input.
#
# Environment:
#   IWR_TRANSLATOR    opus-mt (default) | llama | openrouter
#   IWR_LLAMA_URL     the llama.cpp server for `llama` (default http://127.0.0.1:18473/v1)
#   IWR_ENV_FILE      a file with OPENROUTER_API_KEY=… for `openrouter` (never printed)
#   IWR_E2E_PROFILE   release (default) | debug: which build to run
#   IWR_LINES         lines to advance in `vn` (default 12: 10 new, then 2 that come back)
#   IWR_ASSERT_ENGINE assert (b) "first words within 700 ms" (default: 1 for local engines)
#
# Build first: cargo build --release -p iwannaread -p iwr-stimulus -p iwr-pipeline-report,
# cargo build -p iwr-wl-input (KWin grants fake input to the debug binary), and
# for kde (cd spikes/capture/portal-persist && cargo build --release).
# The app runs pinned to 4 CPUs (taskset -c 0-3), the S2 laptop proxy.
set -uo pipefail

comp=${1:?cosmic or kde}; disp=${2:?display}; out=${3:?out dir}; test=${4:-vn}
case $comp in cosmic | kde) ;; *) echo "pipeline.sh: cosmic or kde" >&2; exit 2 ;; esac
case $test in vn | area | guard) ;; *) echo "pipeline.sh: vn, area or guard" >&2; exit 2 ;; esac
[ "$test" = guard ] && [ "$comp" != cosmic ] && { echo "guard runs on cosmic (output capture through ext-image-copy-capture)" >&2; exit 2; }
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
profile=${IWR_E2E_PROFILE:-release}
bin=$root/target/$profile
dbg=$root/target/debug
pp=$root/spikes/capture/portal-persist/scripts
translator=${IWR_TRANSLATOR:-opus-mt}
assert_engine=${IWR_ASSERT_ENGINE:-$([ "$translator" = openrouter ] && echo 0 || echo 1)}
appid=com.lightningstudiosoft.iwannaread
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
# IWR_PIPELINE_DUMP=DIR keeps every region OCR read (PPM). The area test
# always keeps them: they are the game-only pixels (the window capture never
# sees the overlay) that the "original glyphs covered" check compares with.
[ "$test" = area ] && export IWR_PIPELINE_DUMP=${IWR_PIPELINE_DUMP:-$state/dump}
[ -n "${IWR_PIPELINE_DUMP:-}" ] && mkdir -p "$IWR_PIPELINE_DUMP"
# The game draws with Noto Sans CJK, as the headless OCR test does;
# IWR_PIXEL_FONT=1 keeps the dev shell's fallback (a pixel font).
font_args=(--cjk-font)
[ "${IWR_PIXEL_FONT:-0}" = 1 ] && font_args=()
rm -f "$out"/*.png "$out"/*.jsonl "$out"/*.json "$out"/*.md "$out"/*.log "$out"/*.stderr 2>/dev/null
for b in "$bin/iwannaread" "$bin/iwr-stimulus" "$bin/iwr-pipeline-report" "$dbg/iwr-wl-input"; do
  [ -x "$b" ] || { echo "missing $b (see the header for the build commands)" >&2; exit 1; }
done
if [ "$translator" = openrouter ] && [ -z "${OPENROUTER_API_KEY:-}" ]; then
  # Read only that variable, never echo it.
  OPENROUTER_API_KEY=$(sed -n 's/^OPENROUTER_API_KEY=//p' "${IWR_ENV_FILE:?IWR_ENV_FILE for openrouter}" | tr -d "\"'")
  export OPENROUTER_API_KEY
fi

app_pid=
stop_app() {
  [ -n "$app_pid" ] || return 0
  ctl quit >/dev/null 2>&1
  for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
  kill "$app_pid" 2>/dev/null
  app_pid=
}

if [ "$comp" = kde ]; then
  [ -x "$root/spikes/capture/portal-persist/target/release/iwr-kwin-shot" ] || { echo "build spikes/capture/portal-persist first" >&2; exit 1; }
  kde_cleanup() {
    stop_app
    exec 3>&- 2>/dev/null
    [ -n "${wl_pid:-}" ] && kill "$wl_pid" 2>/dev/null
    "$pp/portals.sh" stop "$state" >>"$out/harness.log" 2>&1
    "$pp/kwin-virtual.sh" stop "$state" >>"$out/harness.log" 2>&1
  }
  persist=$state/persist
  mkdir -p "$state" "$persist/data/applications"
  "$pp/kwin-virtual.sh" start "$disp" "$state" >>"$out/harness.log" 2>&1 ||
    { echo "kwin failed"; tail "$out/harness.log"; exit 1; }
  trap kde_cleanup EXIT
  # The portal registers the host app id only when its .desktop file exists.
  printf '[Desktop Entry]\nType=Application\nName=iwannaread\nExec=%s\nNoDisplay=true\n' "$bin/iwannaread" \
    >"$persist/data/applications/$appid.desktop"
  # shellcheck disable=SC1091
  source "$state/env"
  case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
  "$pp/portals.sh" start kde "$state" "$persist" >>"$out/harness.log" 2>&1 || { echo "portal stack failed"; exit 1; }
  # shellcheck disable=SC1091
  source "$state/portal-env"
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  use_wl_input=1; fifo=$state/input.fifo; rm -f "$fifo"; mkfifo "$fifo"
  "$dbg/iwr-wl-input" 1280 800 <"$fifo" >"$out/wl-input.log" 2>&1 &
  wl_pid=$!
  exec 3>"$fifo"
  sleep 0.5
  shot() { "$pp/shot.sh" kde "$state" "$out/$1"; }
else
  e2e_start
  trap 'stop_app; e2e_cleanup' EXIT
fi
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac

events=$out/events.jsonl
plog=$out/pipeline.jsonl
steps=$out/steps.jsonl
: >"$steps"
park() { move 1275 6; }
# wait_until <tenths> <command...>
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countp() { grep -c "\"event\":\"$1\"" "$plog" 2>/dev/null || true; }
counte() { grep -c "\"stage\":\"$1\"" "$events" 2>/dev/null || true; }
gt() { [ "$("$1" "$2")" -gt "$3" ]; }
step() { # step <kind> <i> <shot> [extra-json]
  local s extra=${4:-}
  [ -n "$extra" ] || extra='{}'
  s=$(ctl status)
  echo "$s" >>"$out/status.jsonl"
  jq -c --arg kind "$1" --argjson i "$2" --arg shot "$3" --argjson extra "$extra" \
    '{kind: $kind, i: $i, shot: $shot, status: .} + $extra' <<<"$s" >>"$steps"
}
picker_rect() { jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(tostring) | join(" ")' <<<"$1" | head -n1; }

loadavg_start=$(cat /proc/loadavg)
clicks=0; keys_typed=0

# ---- the game
if [ "$test" != area ]; then
  title="Stimulus VN"
  "$bin/iwr-stimulus" "${font_args[@]}" --fullscreen --title "$title" --script "$root/scripts/e2e/pipeline-vn.txt" \
    --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
else
  title="Stimulus rhythm"
  "$bin/iwr-stimulus" "${font_args[@]}" --fullscreen --scene rhythm --title "$title" --script "$root/scripts/e2e/pipeline-lyrics.txt" \
    --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
fi
wait_for_event "$out/game.jsonl" line_shown 100 || { echo "the game did not start"; exit 1; }
sleep 1.5
park
shot 00-game-only.png

# ---- iwannaread run, pinned to 4 CPUs
args=(run --window "$title" --translator "$translator" --tm "$state/tm.sqlite" --max-fps 60
  --log "$plog" --overlay-log "$out/overlay.jsonl")
[ "$test" = guard ] && args+=(--capture output)
[ "$comp" = kde ] && args+=(--capture portal --portal-app-id "$appid" --restore-key "$test" --token-dir "$state/tokens")
[ "$translator" = llama ] && args+=(--llama-url "${IWR_LLAMA_URL:-http://127.0.0.1:18473/v1}")
IWR_DEBUG_EVENTS="file:$events" taskset -c 0-3 "$bin/iwannaread" "${args[@]}" >"$out/app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }

if [ "$comp" = kde ]; then
  # The portal's picker: the game's window card, 504 px below the dialog's top.
  r=
  for _ in $(seq 100); do
    r=$(picker_rect "$("$pp/windows.sh" kde "$state" 2>/dev/null | jq -c . 2>/dev/null)")
    [ -n "$r" ] && break
    sleep 0.2
  done
  check portal_picker_shown test -n "$r"
  sleep 1.5
  shot 00b-portal-picker.png
  read -r px py pw _ <<<"$r"
  click $((px + pw / 2)) $((py + 504))
  park
fi
wait_until 300 gt countp capture_started 0 || echo "capture did not start"
check capture_started gt countp capture_started 0
# The first line (on screen before the app started) is read and translated.
wait_until 1200 gt countp translation 0 || echo "no first translation"
check first_line_translated gt countp translation 0
wait_until 50 gt counte overlay_presented 0
sleep 1
shot 01-first-line.png

# Typed keys reach the game, never the overlay.
k0=$(count "$out/game.jsonl" key_press)
type_keys abc; keys_typed=$((keys_typed + 3))
check keys_reach_game_at_start test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))

# advance <expect-translation:1|0>: one real click through the overlay.
advance() {
  local s cx cy n0 t0 p0
  s=$(ctl status)
  # A point inside the overlay's panel (subtitle) that is not its grip.
  read -r cx cy < <(jq -r '.panel as $p | [($p.x + 30), ($p.y + $p.height / 2)] | map(floor) | @tsv' <<<"$s")
  if [ "$test" = area ]; then cx=640; cy=300; fi
  if jq -e --argjson x "$cx" --argjson y "$cy" '[.input_region[] | select($x >= .x and $x < .x + .width and $y >= .y and $y < .y + .height)] | length > 0' <<<"$s" >/dev/null; then
    echo "click point $cx,$cy is on the overlay's input region" >&2
  fi
  n0=$(count "$out/game.jsonl" line_shown); t0=$(countp translation); p0=$(counte overlay_presented)
  [ "$test" = area ] && t0=$(countp blocks_done)
  click "$cx" "$cy"; clicks=$((clicks + 1))
  wait_until 30 test "$(count "$out/game.jsonl" line_shown)" -gt "$n0" || echo "line did not advance"
  [ "${1:-1}" = 1 ] || return 0
  if [ "$test" = area ]; then
    wait_until 150 gt countp blocks_done "$t0" || echo "no blocks after click $clicks"
  else
    wait_until 150 gt countp translation "$t0" || echo "no translation after click $clicks"
  fi
  wait_until 30 gt counte overlay_presented "$p0" || echo "nothing presented after click $clicks"
  sleep 0.5   # the 150 ms crossfade ends
  park
}

if [ "$test" = vn ]; then
  lines=${IWR_LINES:-12}
  cover_from=$(( (lines - 2) / 2 + 1 ))
  cover=false
  for i in $(seq 1 "$lines"); do
    if [ "$i" = "$cover_from" ]; then
      ctl anchor cover >/dev/null; cover=true; sleep 0.6
    fi
    advance 1
    f=$(printf '%02d-line-%02d.png' $((i + 1)) "$i")
    shot "$f"
    step line "$i" "$f" "{\"cover\":$cover}"
  done
  # Pause: a new line is not read; resume reads it.
  ctl pause >/dev/null
  sleep 0.3
  t0=$(countp translation)
  advance 0
  sleep 2
  check paused_line_not_translated test "$(countp translation)" -eq "$t0"
  check status_says_paused test "$(jq -r .paused <<<"$(ctl status)")" = true
  shot "$(printf '%02d' $((lines + 2)))-paused.png"
  ctl resume >/dev/null
  wait_until 150 gt countp translation "$t0" || echo "nothing after resume"
  check resume_translates_the_waiting_line gt countp translation "$t0"
  sleep 0.8; park
  f=$(printf '%02d-resumed.png' $((lines + 3)))
  shot "$f"
  step resumed $((lines + 1)) "$f" '{"cover":true}'
elif [ "$test" = guard ]; then
  # An output capture sees the overlay. Cover the dialogue box with the bar:
  # OCR now reads our own English, and the self-OCR guard must drop it.
  check capture_is_an_output_that_sees_the_overlay \
    jq -e -s 'map(select(.event == "capture_started"))[0] | .source == "output" and .excludes_overlays == false' "$plog"
  t0=$(countp translation)
  ctl anchor cover >/dev/null
  sleep 3
  park
  shot 02-cover-on-output-capture.png
  step guard 1 02-cover-on-output-capture.png
  rejected=$(jq -s '[.[] | select(.event == "ocr") | .self_ocr_rejected | length] | add // 0' "$plog")
  echo "self-OCR guard rejected $rejected line(s): $(jq -s -c '[.[] | select(.event == "ocr") | .self_ocr_rejected[].text]' "$plog")"
  check guard_rejects_the_overlays_own_text test "$rejected" -gt 0
  check overlay_text_never_translated test "$(countp translation)" -eq "$t0"
  check no_english_line_ever_read_as_source \
    jq -e -s '[.[] | select(.event == "line_found") | .text | test("[A-Za-z]{3,}")] | any | not' "$plog"
  # In place over an output capture would read itself: refused, shown as a copy.
  ctl area 64 560 1152 200 in-place >/dev/null
  sleep 2
  s=$(ctl status)
  check in_place_refused_on_output_capture test "$(jq -r .display <<<"$s")" = copy
  check refusal_badge_shown jq -e '.badge // "" | test("window capture")' <<<"$s"
  park
  shot 03-in-place-refused-shown-as-copy.png
  step guard 2 03-in-place-refused-shown-as-copy.png
else
  # Picker candidates are offered once the pipeline has been idle a moment.
  wait_until 100 gt countp candidates 0
  check candidates_sent gt countp candidates 0
  blocks=$(grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c .blocks)
  ctl select >/dev/null
  wait_until 50 test "$(jq -r .picking <<<"$(ctl status)")" = true
  lx=$(jq '.[4].x + .[4].width / 2 | floor' <<<"$blocks"); ly=$(jq '.[4].y + .[4].height / 2 | floor' <<<"$blocks")
  move "$lx" "$ly"; move $((lx + 2)) $((ly + 1)); sleep 0.4
  shot 02-picker-with-candidates.png
  # A real drag around both lyric lines, then "Translate here".
  x0=$(jq '[.[4].x, .[5].x] | min - 12 | floor' <<<"$blocks")
  y0=$(jq '.[4].y - 10 | floor' <<<"$blocks")
  x1=$(jq '[.[4].x + .[4].width, .[5].x + .[5].width] | max + 12 | floor' <<<"$blocks")
  y1=$(jq '.[5].y + .[5].height + 10 | floor' <<<"$blocks")
  drag "$x0" "$y0" "$x1" "$y1" 8
  sleep 0.5
  s=$(ctl status)
  check drag_selects_the_lyrics test "$(jq -c '.selection | [.x,.y,.width,.height] | map(round)' <<<"$s")" = "[$x0,$y0,$((x1 - x0)),$((y1 - y0))]"
  shot 03-picker-selected.png
  b0=$(countp blocks_done); p0=$(counte overlay_presented)
  click "$(jq '.picker_bar.x + 40 | floor' <<<"$s")" "$(jq '.picker_bar.y + 23 | floor' <<<"$s")"
  wait_until 150 gt countp blocks_done "$b0" || echo "no blocks after the pick"
  wait_until 30 gt counte overlay_presented "$p0"
  sleep 0.6; park
  s=$(ctl status)
  check translate_here_shows_in_place test "$(jq -r .display <<<"$s")" = in_place
  shot 04-in-place.png
  orig() { grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c '[.blocks[4], .blocks[5]] | map({x,y,width,height})'; }
  step lyric 0 04-in-place.png "{\"original_rects\":$(orig),\"line_n\":$(( $(count "$out/game.jsonl" line_shown) - 1 ))}"
  # Pixels like area.sh: the lyric's pixels are replaced, the score's are not.
  rmse() {
    magick compare -metric RMSE <(magick "$1" -crop "$5x$6+$3+$4" +repage png:-) \
      <(magick "$2" -crop "$5x$6+$3+$4" +repage png:-) null: 2>&1 | sed -E 's/.*\(([0-9.e+-]+)\).*/\1/'
  }
  # shellcheck disable=SC2046
  changed=$(rmse "$out/00-game-only.png" "$out/04-in-place.png" $(jq -r '.[4] | [.x,.y,.width,.height] | map(floor) | @sh' <<<"$blocks"))
  # shellcheck disable=SC2046
  same=$(rmse "$out/00-game-only.png" "$out/04-in-place.png" $(jq -r '.[1] | [.x,.y,.width,.height] | map(floor) | @sh' <<<"$blocks"))
  echo "rmse lyric=$changed score=$same"
  check lyric_pixels_replaced awk "BEGIN{exit !($changed > 0.05)}"
  check pixels_outside_the_area_unchanged awk "BEGIN{exit !($same < 0.01)}"
  g0=$(count "$out/game.jsonl" pointer_press); o0=$(jq .pointer_presses <<<"$s")
  c0=$clicks
  for i in $(seq 1 "${IWR_LYRICS:-5}"); do
    advance 1
    f=$(printf '%02d-lyric-%02d.png' $((i + 4)) "$i")
    shot "$f"
    step lyric "$i" "$f" "{\"original_rects\":$(orig),\"line_n\":$(( $(count "$out/game.jsonl" line_shown) - 1 ))}"
  done
  # In place is click-through: every click reached the game, none the overlay.
  check lyric_clicks_reach_the_game test "$(count "$out/game.jsonl" pointer_press)" -eq $((g0 + clicks - c0))
  check lyric_clicks_never_reach_the_overlay test "$(jq .pointer_presses <<<"$(ctl status)")" -eq "$o0"
fi

k0=$(count "$out/game.jsonl" key_press)
type_keys xyz; keys_typed=$((keys_typed + 3))
check keys_reach_game_at_end test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))
s=$(ctl status)
check overlay_never_got_a_key test "$(jq .key_presses <<<"$s")" -eq 0
# The picker (area test) takes clicks by design; the subtitle bar never does.
[ "$test" = vn ] && check overlay_never_got_a_click test "$(jq .pointer_presses <<<"$s")" -eq 0
stop_app
loadavg_end=$(cat /proc/loadavg)

jq -n --arg comp "$comp" --argjson disp "$disp" --arg test "$test" --arg translator "$translator" \
  --arg profile "$profile" --arg la0 "$loadavg_start" --arg la1 "$loadavg_end" \
  --argjson clicks "$clicks" --argjson keys "$keys_typed" --arg dump "${IWR_PIPELINE_DUMP:-}" \
  '{compositor: $comp, display: $disp, test: $test, translator: $translator, profile: $profile,
    cpus: "taskset -c 0-3", loadavg_start: $la0, loadavg_end: $la1, clicks: $clicks, keys_typed: $keys,
    dump: (if $dump == "" then null else $dump end)}' \
  >"$out/meta.json"
report_args=("$test" "$out")
[ "$test" = area ] && report_args+=(--settle-ms 100) || report_args+=(--settle-ms 150)
[ "$assert_engine" = 1 ] && report_args+=(--assert-engine)
if [ "$test" != guard ]; then
  "$bin/iwr-pipeline-report" "${report_args[@]}" | tee "$out/report.log"
  report_ok=${PIPESTATUS[0]}
  [ "$report_ok" = 0 ] || fail=1
fi
{
  echo "{\"compositor\":\"$comp\",\"test\":\"$test\",\"translator\":\"$translator\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "],\"report\":"
  cat "$out/report.json" 2>/dev/null || echo null
  echo "}"
} | jq . >"$out/results.json"
if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q "$out"/*.png; fi
echo "results: $out/results.json (fail=$fail)"
exit $fail
