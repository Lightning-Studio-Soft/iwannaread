#!/usr/bin/env bash
# iwr-capture window capture (ext-image-copy-capture) in an isolated session,
# with evidence. Run from the repo root inside `nix develop`, after
# `cargo build --workspace`:
#
#   scripts/e2e/capture-window.sh <cosmic|sway|hyprland> <display-number> <out-dir>
#
# Checks, all against tools/stimulus ("the game"):
#   A. windowed game, then the real overlay (`iwannaread overlay`) over its
#      dialogue box:
#      - window frames match the game: the frame is found in a screenshot of
#        the session by NCC, at the position Frame::geometry reports;
#      - the overlay is visible on screen and in an output capture, and
#        absent from every window frame (0 pixels differ from the frame taken
#        before the overlay started);
#      - an idle game yields idle frames only (no damage), about 1 per second;
#      - output capture is upright (matches the screenshot).
#   B. animated game (--animate-fps): every changed pixel lies inside the
#      reported damage; frame rate under damage; latency from the game's tick
#      to the frame in hand, and from the compositor's presentation time.
#   C. fullscreen game captured as a window source, overlay on top: frames
#      are output-sized, geometry says fullscreen, and no overlay pixels.
# Writes <out>/window-<comp>-* and <out>/window-<comp>-results.json.
set -uo pipefail
comp=${1:?compositor}; disp=${2:?display}; out=${3:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
bin=$root/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=window-$comp
state=$root/.cache/sessions/capture-$comp-$disp
rm -rf "$state"; rm -f "$out/$P"-*
"$root/scripts/nested/session.sh" start "$comp" "$disp" "$state" >"$out/$P-session.txt" 2>&1 || {
  echo "session failed: $(cat "$out/$P-session.txt")"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
pids=()
cleanup() {
  "$bin/iwannaread" ctl quit >/dev/null 2>&1
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  "$root/scripts/nested/session.sh" stop "$state"
}
trap cleanup EXIT

results=()
fail=0
check() { # check <name> <condition...> (its stdout is dropped)
  local name=$1; shift
  if "$@" >/dev/null; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
probe() { "$bin/iwr-capture-probe" "$@"; }
shot() { "$root/scripts/nested/shot.sh" "$state" "$1"; }
park() { [ -n "${IWR_XVFB_DISPLAY:-}" ] && DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 1279 799; sleep 0.3; }
jqn() { jq -r "$1" "$2"; }
game() { # game <tag> <stimulus args...>; waits for the first resize
  local tag=$1; shift
  "$bin/iwr-stimulus" --log "$state/game-$tag.jsonl" "$@" >"$state/game-$tag.stderr" 2>&1 &
  pids+=($!); GAME_PID=$!
  for _ in $(seq 100); do grep -q resized "$state/game-$tag.jsonl" 2>/dev/null && break; sleep 0.1; done
  # Settle: tiling compositors (sway, Hyprland) resize the window after it
  # maps, and the game lays itself out again. Wait until no resize for 1.5 s.
  local n0 n1
  for _ in $(seq 8); do
    n0=$(grep -c resized "$state/game-$tag.jsonl"); sleep 1.5
    n1=$(grep -c resized "$state/game-$tag.jsonl"); [ "$n0" = "$n1" ] && break
  done
}
overlay() { # overlay <x,y,w,h> <text>
  "$bin/iwannaread" overlay --panel "$1" --log "$state/overlay.jsonl" >"$state/overlay.stderr" 2>&1 &
  pids+=($!); OVERLAY_PID=$!
  for _ in $(seq 100); do "$bin/iwannaread" ctl status >/dev/null 2>&1 && break; sleep 0.1; done
  "$bin/iwannaread" ctl text "$2" >/dev/null
  sleep 1.5
}
overlay_stop() { "$bin/iwannaread" ctl quit >/dev/null 2>&1; sleep 0.5; kill "$OVERLAY_PID" 2>/dev/null; }

probe globals >"$out/$P-globals.json" 2>"$state/globals.stderr"
echo "globals: $(jq -c '{compositor, ext_window_capture_available, geometry_order}' "$out/$P-globals.json")"

# ---- A. windowed game, overlay over it
game a --title "Stimulus VN" --size 800x500 --line "CAPTURE TEST: $comp window"
park
probe window --title "Stimulus VN" --frames 2 --duration 3 --png-first "$out/$P-01-window-before-overlay.png" \
  --log "$out/$P-a-before-frames.jsonl" >"$out/$P-a-before.json" 2>"$state/a-before.stderr"
shot "$out/$P-02-screen-before-overlay.png"
probe output --frames 1 --duration 3 --png-first "$out/$P-03-output-before-overlay.png" \
  >"$out/$P-a-output-before.json" 2>"$state/a-output-before.stderr"
probe locate --screen "$out/$P-02-screen-before-overlay.png" --window "$out/$P-01-window-before-overlay.png" \
  >"$out/$P-a-locate.json"
geo=$(jq -c '.geometry_first' "$out/$P-a-before.json")
echo "frame geometry: $geo; NCC in screenshot: $(jq -c . "$out/$P-a-locate.json")"
read -r gx gy gw gh <<<"$(jq -r '.geometry_first.logical | map(tostring) | join(" ")' "$out/$P-a-before.json")"
check a_frame_found_in_screenshot jq -e '.ncc > 0.99' "$out/$P-a-locate.json"
check a_geometry_matches_screenshot jq -e --argjson g "$geo" '$g != null and .x == $g.logical[0] and .y == $g.logical[1] and .w == $g.logical[2] and .h == $g.logical[3]' "$out/$P-a-locate.json"
check a_source_is_window jq -e '.source_kind == "window" and .excludes_overlays == true' "$out/$P-a-before.json"
# The panel covers the game's dialogue box (x 5..95 %, y 70..95 % of the window).
panel=$(awk -v x="$gx" -v y="$gy" -v w="$gw" -v h="$gh" 'BEGIN { printf "%d,%d,%d,%d", x + 0.05*w, y + 0.70*h, 0.90*w, 0.25*h }')
echo "overlay panel: $panel"
overlay "$panel" "OVERLAY — must not appear in the window capture"
park
shot "$out/$P-04-screen-with-overlay.png"
probe window --title "Stimulus VN" --duration 3.5 --max-fps 30 --reference "$out/$P-01-window-before-overlay.png" \
  --png-last "$out/$P-05-window-with-overlay.png" --log "$out/$P-a-overlay-frames.jsonl" \
  >"$out/$P-a-overlay.json" 2>"$state/a-overlay.stderr"
probe output --frames 1 --duration 3 --png-first "$out/$P-06-output-with-overlay.png" \
  >"$out/$P-a-output-overlay.json" 2>"$state/a-output-overlay.stderr"
"$root/spikes/capture/portal-persist/scripts/audit.sh" "$state" >"$out/$P-isolation-audit.txt" 2>&1
overlay_stop
probe compare --a "$out/$P-02-screen-before-overlay.png" --b "$out/$P-04-screen-with-overlay.png" --region "$panel" >"$out/$P-a-screen-diff.json"
probe compare --a "$out/$P-03-output-before-overlay.png" --b "$out/$P-06-output-with-overlay.png" --region "$panel" >"$out/$P-a-output-diff.json"
probe compare --a "$out/$P-03-output-before-overlay.png" --b "$out/$P-02-screen-before-overlay.png" --tolerance 8 >"$out/$P-a-output-vs-screen.json"
read -r pw ph <<<"$(echo "$panel" | awk -F, '{print $3, $4}')"
check a_overlay_visible_on_screen jq -e --argjson a $((pw * ph)) '.differing > ($a / 4)' "$out/$P-a-screen-diff.json"
check a_overlay_visible_in_output_capture jq -e --argjson a $((pw * ph)) '.differing > ($a / 4)' "$out/$P-a-output-diff.json"
check a_overlay_absent_from_every_window_frame jq -e '.frames >= 2 and .ref_diff_max == 0' "$out/$P-a-overlay.json"
# COSMIC reports full damage on the first two frames of a session (spike), sway on the first.
check a_idle_game_gives_idle_frames_only jq -e '.frames_with_damage <= 2 and .idle_frames >= 2 and .idle_frames <= 5' "$out/$P-a-overlay.json"
check a_output_capture_upright jq -e '.differing < (.total / 100)' "$out/$P-a-output-vs-screen.json"
check a_isolation_audit grep -q '^audit: PASS' "$out/$P-isolation-audit.txt"
kill "$GAME_PID" 2>/dev/null; sleep 0.5

# ---- B. animated game: damage, frame rate, latency
game b --title "Stimulus Anim" --size 800x500 --animate-fps 30 --line "CAPTURE TEST: $comp animated"
park
for fps in 60 15; do
  probe window --title "Stimulus Anim" --duration 5 --max-fps "$fps" --ticks "$state/game-b.jsonl" \
    --log "$out/$P-b-anim-max$fps-frames.jsonl" --png-first "$out/$P-07-anim-max$fps-first.png" \
    --png-last "$out/$P-08-anim-max$fps-last.png" >"$out/$P-b-anim-max$fps.json" 2>"$state/b-$fps.stderr"
  echo "anim max-fps $fps: $(jq -c '{frames, frames_with_damage, damaged_fps, damage_misses, ticks_logged_while_capturing, distinct_ticks_seen, tick_to_delivered_ms, present_to_delivered_ms}' "$out/$P-b-anim-max$fps.json")"
done
check b_damage_covers_every_change jq -e '.frames > 20 and .damage_misses == 0' "$out/$P-b-anim-max60.json"
check b_ticks_decoded jq -e '.tick_to_delivered_ms.n > 20' "$out/$P-b-anim-max60.json"
check b_frame_rate_follows_the_game jq -e '.damaged_fps > 24' "$out/$P-b-anim-max60.json"
check b_rate_cap_holds jq -e '.damaged_fps <= 15.5' "$out/$P-b-anim-max15.json"
cp "$state/game-b.jsonl" "$out/$P-b-game-ticks.jsonl"
kill "$GAME_PID" 2>/dev/null; sleep 0.5

# ---- C. fullscreen game as a window source, overlay on top
game c --title "Stimulus FS" --fullscreen --line "CAPTURE TEST: $comp fullscreen"
park
probe window --title "Stimulus FS" --frames 2 --duration 3 --png-first "$out/$P-09-fullscreen-before-overlay.png" \
  >"$out/$P-c-before.json" 2>"$state/c-before.stderr"
read -r fw fh <<<"$(jq -r '.size_first | map(tostring) | join(" ")' "$out/$P-c-before.json")"
panel=$(awk -v w="$fw" -v h="$fh" 'BEGIN { printf "%d,%d,%d,%d", 0.05*w, 0.70*h, 0.90*w, 0.25*h }')
overlay "$panel" "IN-PLACE OVERLAY over a fullscreen game"
park
shot "$out/$P-10-screen-fullscreen-with-overlay.png"
probe window --title "Stimulus FS" --duration 3 --reference "$out/$P-09-fullscreen-before-overlay.png" \
  --png-last "$out/$P-11-fullscreen-window-with-overlay.png" --log "$out/$P-c-overlay-frames.jsonl" \
  >"$out/$P-c-overlay.json" 2>"$state/c-overlay.stderr"
overlay_stop
probe compare --a "$out/$P-09-fullscreen-before-overlay.png" --b "$out/$P-10-screen-fullscreen-with-overlay.png" --region "$panel" >"$out/$P-c-screen-diff.json"
read -r pw ph <<<"$(echo "$panel" | awk -F, '{print $3, $4}')"
check c_fullscreen_frame_is_output_sized jq -e '(.size_first == [1280, 800])' "$out/$P-c-before.json"
check c_geometry_says_fullscreen_at_output jq -e '.geometry_first.fullscreen == true and .geometry_first.logical == [0, 0, 1280, 800]' "$out/$P-c-before.json"
# The overlay draws a plate only as large as its text (since phase 2), not a
# full panel: a plate-sized change, more than a tenth of the panel and wider
# than a third of it. (A quarter of the panel, the phase-1 threshold, failed
# on a correctly drawn plate: 22%, 2026-12-02.)
check c_overlay_visible_on_screen jq -e --argjson a $((pw * ph)) --argjson w "$pw" \
  '.differing > ($a / 10) and .bbox[2] > ($w / 3)' "$out/$P-c-screen-diff.json"
check c_overlay_absent_from_fullscreen_window_frames jq -e '.frames >= 2 and .ref_diff_max == 0' "$out/$P-c-overlay.json"
kill "$GAME_PID" 2>/dev/null; sleep 0.5

{
  printf '{"compositor":"%s","display":%s,"pass":%s,"checks":[%s],' "$comp" "$disp" "$([ $fail = 0 ] && echo true || echo false)" "$(IFS=,; echo "${results[*]}")"
  printf '"a_before":%s,"a_overlay":%s,"a_locate":%s,"b_max60":%s,"b_max15":%s,"c_before":%s,"c_overlay":%s}\n' \
    "$(jq -c 'del(.stats)' "$out/$P-a-before.json")" "$(jq -c . "$out/$P-a-overlay.json")" "$(jq -c . "$out/$P-a-locate.json")" \
    "$(jq -c . "$out/$P-b-anim-max60.json")" "$(jq -c . "$out/$P-b-anim-max15.json")" \
    "$(jq -c 'del(.stats)' "$out/$P-c-before.json")" "$(jq -c . "$out/$P-c-overlay.json")"
} | jq . >"$out/$P-results.json"
echo "$comp: $([ $fail = 0 ] && echo ALL PASS || echo FAILURES)"
exit $fail
