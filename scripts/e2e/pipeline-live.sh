#!/usr/bin/env bash
# The Phase 1 exit test on the live COSMIC desktop, with the user's consent:
# the same fullscreen fake game and `iwannaread run` as scripts/e2e/pipeline.sh,
# on the real session, monitors, scales and GPU.
#
#   IWR_LIVE=1 scripts/e2e/pipeline-live.sh <out-dir> [vn|area]
#
# It differs from the nested test in three ways:
# - Input. The live cosmic-comp offers a virtual keyboard but no virtual
#   pointer, so lines advance with Enter (the game advances on Enter as on a
#   click), and the area is set with `ctl area` instead of a drag in the
#   picker. Click-through and the picker drag are covered by the nested tests.
#   Every key is sent only while the game has keyboard focus (it logs focus
#   changes); otherwise the run stops typing and fails, so a key can never land
#   in the user's own windows.
# - Isolation. Settings, the translation memory and the control socket are
#   private to the run, and hotkeys and the tray are off, so the user's own
#   iwannaread setup is untouched.
# - Screenshots. cosmic-screenshot captures every monitor (one image, logical
#   pixels). Only the game's monitor is kept; the full capture is deleted at once.
#
# Build first: cargo build --release -p iwannaread -p iwr-stimulus -p iwr-pipeline-report
# and cargo build -p iwr-wl-input -p iwr-cosmic-activate. Keep hands off the keyboard and mouse while it runs.
set -uo pipefail

[ "${IWR_LIVE:-0}" = 1 ] || { echo "pipeline-live.sh drives the live desktop: set IWR_LIVE=1 (with the user's consent)" >&2; exit 2; }
out=${1:?out dir}; test=${2:-vn}
case $test in vn | area) ;; *) echo "pipeline-live.sh: vn or area" >&2; exit 2 ;; esac
[ -n "${WAYLAND_DISPLAY:-}" ] || { echo "no WAYLAND_DISPLAY: run it in the live session" >&2; exit 2; }
desk=${IWR_LIVE_DESK:-cosmic}
case $desk in cosmic | kde) ;; *) echo "IWR_LIVE_DESK: cosmic or kde" >&2; exit 2 ;; esac
comp=$desk-live; disp=0
appid=com.lightningstudiosoft.iwannaread
# KDE: KWin hands org_kde_kwin_fake_input only to executables whose .desktop
# file asks for it, and the ScreenCast portal wants a .desktop file for the
# app id. Both go in the real data dir (KWin and the portal look there),
# before this run's own XDG dirs are set below.
if [ "$desk" = kde ]; then
  apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
  mkdir -p "$apps"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread test input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
    "$(cd "$(dirname "$0")/../.." && pwd)/target/debug/iwr-wl-input" >"$apps/iwr-wl-input.desktop"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread\nExec=iwannaread\nNoDisplay=true\n' >"$apps/$appid.desktop"
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
# The repository may be read-only (the KDE VM mounts it so): keep the run's
# state elsewhere then.
state=${IWR_LIVE_STATE:-$state}
rm -rf "$state"
bin=$root/target/release
dbg=$root/target/debug
translator=${IWR_TRANSLATOR:-opus-mt}
mkdir -p "$state"
export XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data XDG_STATE_HOME=$state/statehome
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwr-e2e-live-$$.sock
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
[ "$test" = area ] && export IWR_PIPELINE_DUMP=$state/dump && mkdir -p "$IWR_PIPELINE_DUMP"
rm -f "$out"/*.png "$out"/*.jsonl "$out"/*.json "$out"/*.md "$out"/*.log "$out"/*.stderr 2>/dev/null
need=("$bin/iwannaread" "$bin/iwr-stimulus" "$bin/iwr-pipeline-report" "$dbg/iwr-wl-input")
[ "$desk" = cosmic ] && need+=("$dbg/iwr-cosmic-activate")
for b in "${need[@]}"; do
  [ -x "$b" ] || { echo "missing $b (see the header for the build commands)" >&2; exit 1; }
done

app_pid=; game_pid=; wl_pid=
stop_app() {
  [ -n "$app_pid" ] || return 0
  ctl quit >/dev/null 2>&1
  for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
  kill "$app_pid" 2>/dev/null
  app_pid=
}
live_cleanup() {
  stop_app
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  exec 3>&- 2>/dev/null
  [ -n "$wl_pid" ] && kill "$wl_pid" 2>/dev/null
  rm -f "$IWR_CONTROL_SOCKET"
  rm -rf "$state/shots"
}
trap live_cleanup EXIT

# Input. COSMIC: keyboard only (tools/wl-input falls back to
# zwp_virtual_keyboard_v1). KDE: KWin's fake input, pointer and keyboard,
# over the whole output.
extent=(1 1)
[ "$desk" = kde ] && extent=(${IWR_LIVE_EXTENT:-1280 800})
use_wl_input=1; fifo=$state/input.fifo; rm -f "$fifo"; mkfifo "$fifo"
"$dbg/iwr-wl-input" "${extent[@]}" <"$fifo" >"$out/wl-input.log" 2>&1 &
wl_pid=$!
exec 3>"$fifo"
sleep 0.5
grep -q "virtual keyboard\|kwin_fake_input" "$out/wl-input.log" || { echo "no input device:"; cat "$out/wl-input.log"; exit 1; }

events=$out/events.jsonl
plog=$out/pipeline.jsonl
steps=$out/steps.jsonl
: >"$steps"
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

# ---- keys go to the game only, never to the user's windows
focused() { [ "$(grep '"event":"focus"' "$out/game.jsonl" 2>/dev/null | tail -n1 | jq -r .focused)" = true ]; }
typing_stopped=0
safe_key() { # safe_key <evdev code>
  if [ "$typing_stopped" = 1 ] || ! focused; then
    [ "$typing_stopped" = 1 ] || echo "the game lost keyboard focus: no more keys" >&2
    typing_stopped=1; return 1
  fi
  vin key "$1"; sleep 0.15
}
safe_type() { # safe_type <letters>: one key at a time, focus checked before each
  local i c code
  for ((i = 0; i < ${#1}; i++)); do
    c=${1:i:1}
    # evdev codes for a-z (qwerty rows), the only letters the test types
    case $c in a) code=30 ;; b) code=48 ;; c) code=46 ;; x) code=45 ;; y) code=21 ;; z) code=44 ;; *) return 1 ;; esac
    safe_key "$code" || return 1
  done
  sleep 0.3
}

# ---- KDE: KWin scripts over the session bus. console.log goes to the user
# journal (the VM enables the kwin_scripting debug category).
kwin_script() { # kwin_script <javascript>
  local js name id
  js=$state/kwin-$$-$RANDOM.js; name=iwr$$$RANDOM
  printf '%s\n' "$1" >"$js"
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript \
    "string:$js" "string:$name" | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null
  sleep 0.3
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "string:$name" >/dev/null
  rm -f "$js"
}
kde_windows() { # the window list as JSON: caption, resourceClass, geometry
  local tag="IWR-WINLIST-$$-$RANDOM" since
  since=$(date '+%Y-%m-%d %H:%M:%S')
  kwin_script "console.log(\"$tag \" + JSON.stringify(workspace.windowList().map(w => ({caption: w.caption,
    resourceClass: String(w.resourceClass), geometry: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height]}))));"
  for _ in $(seq 30); do
    journalctl --user --since "$since" -o cat 2>/dev/null | grep -o "$tag .*" | tail -n1 | cut -d' ' -f2- | grep . && return 0
    sleep 0.1
  done
  return 1
}
kde_activate() { # kde_activate <caption>
  kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$1\") workspace.activeWindow = w;"
}
activate_game() {
  if [ "$desk" = kde ]; then kde_activate "$title"; else "$dbg/iwr-cosmic-activate" "$title" --timeout-ms 5000; fi
}

# ---- screenshots: the game's monitor only
game_rect=
locate_game() {
  local w h
  read -r w h < <(grep '"event":"resized"' "$out/game.jsonl" | tail -n1 | jq -r '[.width, .height] | map(round) | @tsv')
  if [ "$desk" = kde ]; then
    # The KDE VM has one output, at 0,0.
    game_rect="0 0 $w $h"
    game_output="$(kscreen-doctor -o 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '/^Output:/ { print $3; exit }') scale 1"
    return
  fi
  cosmic-randr list 2>/dev/null | sed 's/\x1b\[[0-9;]*m//g' | awk '
    /^[A-Za-z]/ { name = $1 }
    /Position:/ { split($2, p, ","); px = p[1]; py = p[2] }
    /Scale:/ { s = $2; sub("%", "", s); s /= 100 }
    /\(current\)/ { split($1, m, "x"); printf "%s %d %d %d %d %s\n", name, px, py, int(m[1] / s + 0.5), int(m[2] / s + 0.5), s }' >"$state/outputs"
  game_rect=$(awk -v w="$w" -v h="$h" '{ dw = $4 - w; dh = $5 - h; if (dw < 0) dw = -dw; if (dh < 0) dh = -dh
    if (dw <= 1 && dh <= 1) { print $2, $3, $4, $5; exit } }' "$state/outputs")
  game_output=$(awk -v r="$game_rect" '($2" "$3" "$4" "$5) == r { print $1, "scale", $6; exit }' "$state/outputs")
}
shot() { # shot <name>
  local d=$state/shots f gx gy gw gh
  rm -rf "$d"; mkdir -p "$d"
  if [ "$desk" = kde ]; then
    spectacle --background --nonotify --fullscreen --output "$d/full.png" >/dev/null 2>&1
    for _ in $(seq 30); do [ -s "$d/full.png" ] && break; sleep 0.1; done
  else
    cosmic-screenshot --interactive=false --notify=false --modal=false -s "$d" >/dev/null 2>&1
  fi
  f=$(find "$d" -name '*.png' | head -n1)
  if [ -z "$f" ] || [ -z "$game_rect" ]; then echo "no screenshot for $1" >&2; rm -rf "$d"; return 1; fi
  read -r gx gy gw gh <<<"$game_rect"
  magick "$f" -crop "${gw}x${gh}+${gx}+${gy}" +repage "$out/$1"
  rm -rf "$d"
}

loadavg_start=$(cat /proc/loadavg)
keys_sent=0; clicks=0

# ---- the game
if [ "$test" = vn ]; then
  title="Stimulus VN"
  "$bin/iwr-stimulus" --cjk-font --fullscreen --title "$title" --script "$root/scripts/e2e/pipeline-vn.txt" \
    --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
else
  title="Stimulus rhythm"
  "$bin/iwr-stimulus" --cjk-font --fullscreen --scene rhythm --title "$title" --script "$root/scripts/e2e/pipeline-lyrics.txt" \
    --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
fi
game_pid=$!
wait_for_event "$out/game.jsonl" line_shown 100 || { echo "the game did not start"; exit 1; }
# A window started without an activation token may not get focus while
# another app has it (COSMIC never gives it; KWin depends on its
# focus-stealing policy). Activate the game as the dock or task manager does:
# tools/cosmic-activate on COSMIC, a KWin script on KDE. The toplevel list can
# lag the window's mapping, so retry; only if that fails, ask the user to click.
for _ in 1 2 3; do
  focused && break
  activate_game >>"$out/activate.log" 2>&1
  wait_until 30 focused && break
done
focused || echo ">>> click the fullscreen game once to give it keyboard focus (60 s), then hands off"
wait_until 600 focused || { echo "the game never got keyboard focus; refusing to type on the live desktop"; exit 1; }
check game_has_keyboard_focus focused
sleep 1.5
locate_game
echo "game on: ${game_output:-?} (logical rect ${game_rect:-?})"
check game_monitor_found test -n "$game_rect"
shot 00-game-only.png

# ---- iwannaread run, pinned to 4 CPUs
args=(run --window "$title" --translator "$translator" --tm "$state/tm.sqlite" --max-fps 60
  --log "$plog" --overlay-log "$out/overlay.jsonl")
# KDE: KWin offers no window capture to apps, so the ScreenCast portal (a
# window stream, which excludes the overlay); its picker is clicked below.
[ "$desk" = kde ] && args+=(--capture portal --portal-app-id "$appid" --restore-key "live-$test" --token-dir "$state/tokens")
IWR_DEBUG_EVENTS="file:$events" taskset -c 0-3 "$bin/iwannaread" "${args[@]}" >"$out/app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
if [ "$desk" = kde ]; then
  # The portal's picker: the game's window card is 504 px below the dialog's
  # top (KWin 6.7, 1280x800, as in the nested KDE test); one click picks it.
  r=
  for _ in $(seq 60); do
    r=$(kde_windows | jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(floor | tostring) | join(" ")' 2>/dev/null | head -n1)
    [ -n "$r" ] && break
    sleep 0.3
  done
  check portal_picker_shown test -n "$r"
  sleep 1.5
  shot 00b-portal-picker.png
  read -r px py pw _ <<<"$r"
  click $((px + pw / 2)) $((py + 504))
  sleep 1
  # Picking moved focus to the dialog; give it back to the game, as a player would.
  focused || activate_game >>"$out/activate.log" 2>&1
  wait_until 30 focused
fi
wait_until 300 gt countp capture_started 0 || echo "capture did not start"
check capture_started gt countp capture_started 0
check capture_is_the_game_window \
  jq -e -s 'map(select(.event == "capture_started"))[0] | .excludes_overlays == true' "$plog"
check game_still_focused_after_overlay focused
wait_until 1200 gt countp translation 0 || echo "no first translation"
check first_line_translated gt countp translation 0
wait_until 50 gt counte overlay_presented 0
sleep 1
shot 01-first-line.png

k0=$(count "$out/game.jsonl" key_press)
safe_type abc && keys_sent=$((keys_sent + 3))
check keys_reach_game_at_start test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))

# advance <expect-translation:1|0>: Enter to the game.
advance() {
  local n0 t0 p0
  n0=$(count "$out/game.jsonl" line_shown); t0=$(countp translation); p0=$(counte overlay_presented)
  [ "$test" = area ] && t0=$(countp blocks_done)
  if [ "$desk" = kde ]; then
    # KWin's fake input has a pointer: a real click through the overlay, on
    # the subtitle panel away from its grip (area: on the game, off the blocks).
    local s cx cy
    s=$(ctl status)
    read -r cx cy < <(jq -r '.panel as $p | [($p.x + 30), ($p.y + $p.height / 2)] | map(floor) | @tsv' <<<"$s")
    if [ "$test" = area ]; then cx=640; cy=300; fi
    click "$cx" "$cy"; clicks=$((clicks + 1))
  else
    safe_key 28 || return 1
    keys_sent=$((keys_sent + 1))
  fi
  wait_until 30 test "$(count "$out/game.jsonl" line_shown)" -gt "$n0" || echo "line did not advance"
  [ "${1:-1}" = 1 ] || return 0
  if [ "$test" = area ]; then
    wait_until 150 gt countp blocks_done "$t0" || echo "no blocks after key $keys_sent"
  else
    wait_until 150 gt countp translation "$t0" || echo "no translation after key $keys_sent"
  fi
  wait_until 30 gt counte overlay_presented "$p0" || echo "nothing presented after key $keys_sent"
  sleep 0.5
}

if [ "$test" = vn ]; then
  lines=${IWR_LINES:-12}
  cover_from=$(((lines - 2) / 2 + 1))
  cover=false
  for i in $(seq 1 "$lines"); do
    if [ "$i" = "$cover_from" ]; then
      ctl anchor cover >/dev/null; cover=true; sleep 0.6
    fi
    advance 1 || break
    f=$(printf '%02d-line-%02d.png' $((i + 1)) "$i")
    shot "$f"
    step line "$i" "$f" "{\"cover\":$cover}"
  done
  ctl pause >/dev/null
  sleep 0.3
  t0=$(countp translation)
  advance 0
  sleep 2
  check paused_line_not_translated test "$(countp translation)" -eq "$t0"
  ctl resume >/dev/null
  wait_until 150 gt countp translation "$t0" || echo "nothing after resume"
  check resume_translates_the_waiting_line gt countp translation "$t0"
  sleep 0.8
  f=$(printf '%02d-resumed.png' $((lines + 3)))
  shot "$f"
  step resumed $((lines + 1)) "$f" '{"cover":true}'
else
  wait_until 100 gt countp candidates 0
  check candidates_sent gt countp candidates 0
  blocks=$(grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c .blocks)
  read -r gx gy _ _ <<<"$game_rect"
  # Both lyric lines (blocks 4 and 5), in global logical coordinates.
  x0=$(jq '[.[4].x, .[5].x] | min - 12 | floor' <<<"$blocks")
  y0=$(jq '.[4].y - 10 | floor' <<<"$blocks")
  x1=$(jq '[.[4].x + .[4].width, .[5].x + .[5].width] | max + 12 | floor' <<<"$blocks")
  y1=$(jq '.[5].y + .[5].height + 10 | floor' <<<"$blocks")
  b0=$(countp blocks_done); p0=$(counte overlay_presented)
  ctl area $((gx + x0)) $((gy + y0)) $((x1 - x0)) $((y1 - y0)) in-place >/dev/null
  wait_until 150 gt countp blocks_done "$b0" || echo "no blocks after setting the area"
  wait_until 30 gt counte overlay_presented "$p0"
  sleep 0.6
  s=$(ctl status)
  check area_shows_in_place test "$(jq -r .display <<<"$s")" = in_place
  shot 04-in-place.png
  orig() { grep '"event":"blocks"' "$out/game.jsonl" | tail -n1 | jq -c '[.blocks[4], .blocks[5]] | map({x,y,width,height})'; }
  step lyric 0 04-in-place.png "{\"original_rects\":$(orig),\"line_n\":$(($(count "$out/game.jsonl" line_shown) - 1))}"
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
  for i in $(seq 1 "${IWR_LYRICS:-5}"); do
    advance 1 || break
    f=$(printf '%02d-lyric-%02d.png' $((i + 4)) "$i")
    shot "$f"
    step lyric "$i" "$f" "{\"original_rects\":$(orig),\"line_n\":$(($(count "$out/game.jsonl" line_shown) - 1))}"
  done
fi

k0=$(count "$out/game.jsonl" key_press)
safe_type xyz && keys_sent=$((keys_sent + 3))
check keys_reach_game_at_end test "$(count "$out/game.jsonl" key_press)" -ge $((k0 + 3))
check typing_never_stopped_for_lost_focus test "$typing_stopped" = 0
s=$(ctl status)
check overlay_never_got_a_key test "$(jq .key_presses <<<"$s")" -eq 0
check overlay_never_got_a_click test "$(jq .pointer_presses <<<"$s")" -eq 0
stop_app
# Close the game before scoring: input after the test (a person at the live
# desktop clicking the game) must not add lines to the log being scored.
kill "$game_pid" 2>/dev/null; wait "$game_pid" 2>/dev/null; game_pid=
loadavg_end=$(cat /proc/loadavg)

jq -n --arg comp "$comp" --arg test "$test" --arg translator "$translator" \
  --arg la0 "$loadavg_start" --arg la1 "$loadavg_end" --argjson keys "$keys_sent" --argjson clicks "$clicks" \
  --arg output "${game_output:-}" --arg rect "${game_rect:-}" --arg dump "${IWR_PIPELINE_DUMP:-}" \
  '{compositor: $comp, display: 0, test: $test, translator: $translator, profile: "release",
    cpus: "taskset -c 0-3", loadavg_start: $la0, loadavg_end: $la1, clicks: $clicks, keys_typed: $keys,
    game_output: $output, game_rect: $rect,
    dump: (if $dump == "" then null else $dump end)}' >"$out/meta.json"
report_args=("$test" "$out")
[ "$test" = area ] && report_args+=(--settle-ms 100) || report_args+=(--settle-ms 150)
[ "$translator" = openrouter ] || report_args+=(--assert-engine)
"$bin/iwr-pipeline-report" "${report_args[@]}" | tee "$out/report.log"
[ "${PIPESTATUS[0]}" = 0 ] || fail=1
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
