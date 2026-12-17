#!/usr/bin/env bash
# The overlay polish items on nested sway, with `iwannaread run` reading the
# mini games (docs/phase2/overlay-polish.md):
#   novel       auto-contrast of the subtitle bar over the dark dialogue box and over the
#               light sunset sky (measured in the screenshot), the history wheel over the
#               bar, hold-to-peek (`ctl peek on|off`)                        display 305
#   novel-area  auto-contrast of blocks in place on the dialogue box, peek in place  306
#   rhythm-area auto-contrast of the lyric blocks in place                      307
#   crossfade   the per-block crossfade, slowed to 1.2 s (IWR_FADE_MS): a burst of shots
#               while the novel's blocks are replaced, with each block's alpha  308
#   all         the four, then results.json
#
# Build first:
#   nix develop -c cargo build -p iwannaread -p iwr-wl-input -p iwr-minigames --bins --examples
#   TMPDIR=$PWD/.cache/tmp nix develop -c scripts/e2e/overlay-polish.sh all docs/verification/phase2/overlay-polish
set -uo pipefail

part=${1:?all, novel, novel-area, rhythm-area or crossfade}
if [ "$part" = all ]; then
  out=${2:?out dir}
  rc=0
  bash "$0" novel 305 "$out" || rc=1
  bash "$0" novel-area 306 "$out" || rc=1
  bash "$0" rhythm-area 307 "$out" || rc=1
  bash "$0" crossfade 308 "$out" || rc=1
  if command -v oxipng >/dev/null; then oxipng -o 3 --strip safe -q "$out"/*.png; fi
  jq -s '{pass: (map(.pass) | all), parts: .}' "$out"/*-results.json >"$out/results.json"
  echo "results: $out/results.json (rc=$rc)"
  exit $rc
fi
disp=${2:?display}; out=${3:?out dir}
case $part in novel | novel-area | rhythm-area | crossfade) ;; *) echo "unknown part $part" >&2; exit 2 ;; esac
comp=sway
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
source "$(dirname "$0")/lib.sh"
bin=$root/target/debug
measure=$bin/examples/contrast
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
for b in "$bin/iwannaread" "$bin/iwr-novel" "$bin/iwr-rhythm" "$bin/iwr-wl-input" "$measure"; do
  [ -x "$b" ] || { echo "missing $b (see the header for the build command)" >&2; exit 1; }
done
mkdir -p "$out"
rm -f "$out/$part"-* 2>/dev/null

e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
app_pid=; game_pid=
finish() {
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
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
contrast_log=$p-contrast.jsonl
park() { move 1275 6; }
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
countlog() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
gt() { [ "$(countlog "$1" "$2")" -gt "$3" ]; }
has() { grep -q "$2" "$1" 2>/dev/null; }
n_shot=1
snap() { park; sleep 0.4; last_shot="$(printf '%s-%02d-%s.png' "$part" "$n_shot" "$1")"; shot "$last_shot"; n_shot=$((n_shot + 1)); }

title="iwr-$part"
case $part in
  novel | crossfade) game=("$bin/iwr-novel" --autoplay --hold 6000 --auto-delay 3000 --quit-at-end) ;;
  # Lines held longer in place: a block's shots and peek take about 3 s.
  novel-area) game=("$bin/iwr-novel" --autoplay --hold 6000 --auto-delay 6000 --quit-at-end) ;;
  rhythm-*) game=("$bin/iwr-rhythm" --autoplay --hold 6000 --song 1 --difficulty 1) ;;
esac
"${game[@]}" --size 1120x700 --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
for _ in $(seq 20); do
  swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
  sleep 0.5
  read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" \
    '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
  [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
done
echo "game at $gx,$gy ${gw}x$gh"
check game_window_found test -n "${gw:-}"

args=(run --window "$title" --translator echo --tm off --log "$plog" --overlay-log "$p-overlay.jsonl")
[ "$part" = crossfade ] && export IWR_FADE_MS=1200
if [ "$part" = novel ]; then
  args+=(--region "$(awk -v w="$gw" -v h="$gh" 'BEGIN { printf "%d,%d,%d,%d", 0.04 * w, 0.615 * h, 0.92 * w, 0.27 * h }')")
fi
"$bin/iwannaread" "${args[@]}" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 100 ctl status >/dev/null 2>&1 || { echo "the overlay did not start"; exit 1; }
wait_until 300 gt "$plog" capture_started 0
check capture_started gt "$plog" capture_started 0

# measure <name> <rect x,y,w,h> <text #hex> [mask #hex...]: contrast in the last shot.
measure() {
  local name=$1 rect=$2 text=$3; shift 3
  local masks=() m
  for m in "$@"; do masks+=(--mask "$m"); done
  "$measure" --shot "$out/$last_shot" --rect "$rect" --text "$text" "${masks[@]}" --name "$name" | tee -a "$contrast_log" | jq -e .pass >/dev/null
}
wheel() { vin scroll "$1"; sleep 0.15; } # wheel N: notches, negative = up (back in time)
not() { ! "$@"; }
inset() { jq -r --argjson i "$2" '[.x + $i, .y + $i, .width - 2 * $i, .height - 2 * $i] | map(tostring) | join(",")' <<<"$1"; }

case $part in
  novel)
    wait_until 600 gt "$plog" translation 0 || echo "no first translation"
    sleep 1.5
    s=$(status); snap bar-on-the-dark-box
    panel=$(jq -c .panel <<<"$s"); colors=($(jq -r '.panel_colors[]' <<<"$s"))
    echo "bar $panel alpha $(jq .backplate_alpha <<<"$s") contrast $(jq .panel_contrast <<<"$s")"
    check dark_status_contrast_at_least_4_5 ge "$(jq .panel_contrast <<<"$s")" 4.5
    check dark_bar_measured_at_least_4_5 measure dark-bar "$(inset "$panel" 10)" "${colors[0]}" "${colors[1]}"
    dark_alpha=$(jq .backplate_alpha <<<"$s")
    # Over the light sky: the same bar, moved up.
    ctl panel $((gx + 100)) $((gy + 40)) 900 "$(jq '.height | floor' <<<"$panel")" >/dev/null
    sleep 1.5
    s=$(status); snap bar-on-the-light-sky
    panel=$(jq -c .panel <<<"$s")
    echo "bar $panel alpha $(jq .backplate_alpha <<<"$s") contrast $(jq .panel_contrast <<<"$s")"
    check light_status_contrast_at_least_4_5 ge "$(jq .panel_contrast <<<"$s")" 4.5
    check light_bar_measured_at_least_4_5 measure light-bar "$(inset "$panel" 10)" "${colors[0]}" "${colors[1]}"
    check light_sky_raised_the_tint ge "$(jq .backplate_alpha <<<"$s")" "$(awk -v a="$dark_alpha" 'BEGIN{print a + 0.04}')"
    # Hold-to-peek: the bar's text is gone while held, back when let go.
    ctl peek on >/dev/null; sleep 0.6
    s=$(status); snap peek-held
    check peek_status test "$(jq .peeking <<<"$s")" = true
    check peek_hides_the_bar_text not measure peek-held "$(inset "$panel" 10)" "${colors[0]}"
    ctl peek off >/dev/null; sleep 0.6
    # A finished line, not one fading in or still waiting for its translation.
    wait_until 300 eval '[ "$(ctl status | jq .complete)" = true ]'; sleep 1
    s=$(status); snap peek-let-go
    panel=$(jq -c .panel <<<"$s")
    check peek_released test "$(jq .peeking <<<"$s")" = false
    check peek_brings_the_bar_back measure peek-let-go "$(inset "$panel" 10)" "${colors[0]}" "${colors[1]}"
    # The history wheel, once three lines have gone by.
    wait_until 900 eval '[ "$(ctl status | jq .history_len)" -ge 3 ]'
    s=$(status)
    live_text=$(jq -r .text <<<"$s")
    gxc=$(jq '.panel | (.x + .width / 2) | floor' <<<"$s"); gyc=$(jq '.panel.y + 8 | floor' <<<"$s")
    move "$gxc" "$gyc"; sleep 0.2; move $((gxc + 1)) "$gyc"; sleep 0.2
    wheel -1; sleep 0.5
    s=$(status)
    echo "after one notch up: back $(jq .history_back <<<"$s") of $(jq .history_len <<<"$s")"
    check wheel_up_goes_back_one test "$(jq .history_back <<<"$s")" = 1
    check history_shows_an_earlier_translation test -n "$(jq -r '.history_text // empty' <<<"$s")"
    check history_bar_takes_the_pointer test "$(jq '.input_region | length' <<<"$s")" -ge 2
    sleep 0.2; last_shot="$(printf '%s-%02d-%s.png' "$part" "$n_shot" history-back-1)"; shot "$last_shot"; n_shot=$((n_shot + 1))
    wheel -1; sleep 0.5
    s=$(status)
    check wheel_up_again_goes_back_two test "$(jq .history_back <<<"$s")" = 2
    last_shot="$(printf '%s-%02d-%s.png' "$part" "$n_shot" history-back-2)"; shot "$last_shot"; n_shot=$((n_shot + 1))
    # Down as many notches as it is back now (a new line read meanwhile keeps
    # the bar on the same earlier line, one further back), plus one: past
    # live does nothing.
    wheel $(( $(ctl status | jq .history_back) + 1 )); sleep 0.5
    s=$(status)
    check wheel_down_returns_to_live test "$(jq .history_back <<<"$s")" = 0
    check live_bar_is_click_through_again test "$(jq '.input_region | length' <<<"$s")" -eq 1
    snap history-live
    # Idle: back to live by itself.
    move "$gxc" "$gyc"; sleep 0.2; wheel -1; sleep 0.3
    check back_again_before_idle test "$(ctl status | jq .history_back)" -ge 1
    wait_until 160 eval '[ "$(ctl status | jq .history_back)" = 0 ]'
    check idle_returns_to_live test "$(ctl status | jq .history_back)" = 0
    check history_logged gt "$p-overlay.jsonl" history 3
    ;;
  novel-area | rhythm-area)
    area_of() {
      awk -v gx="$gx" -v gy="$gy" -v w="$gw" -v h="$gh" -v a="$1" -v b="$2" -v c="$3" -v d="$4" \
        'BEGIN { x = int(gx + a * w - 8); y = int(gy + b * h - 8); printf "%d %d %d %d", x, y, int(gx + c * w + 8) - x, int(gy + d * h + 8) - y }'
    }
    case $part in
      novel-area) read -r ax ay aw ah <<<"$(area_of 0.07 0.70 0.93 0.885)" ;;
      # Down to 0.95: the song-select hint ends at 0.94 (an area to 0.92 cut it
      # in half, and its block stopped at the area's edge).
      rhythm-area) read -r ax ay aw ah <<<"$(area_of 0.08 0.76 0.92 0.95)" ;;
    esac
    ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
    measured=0; passed=0; shots=0
    ov=$p-overlay.jsonl
    # The overlay logs `blocks` when it shows blocks and `blocks_gone` when it
    # takes them down. Each shot waits for a new `blocks`, lets the blocks
    # fade in, and counts only if neither event came between the status and
    # the end of the shot: then the shot shows exactly the status's blocks.
    changes() { grep -cE '"event":"blocks(_gone)?"' "$ov" 2>/dev/null || true; }
    shown() { grep -c '"event":"blocks"' "$ov" 2>/dev/null || true; }
    for k in $(seq 1 12); do
      [ "$shots" -ge 4 ] && break
      seen=$(shown)
      wait_until 900 eval '[ "$(shown)" -gt "$seen" ]' || { echo "no new blocks"; break; }
      sleep 0.5
      mark=$(changes)
      s=$(status)
      [ "$(jq '.blocks | length' <<<"$s")" -ge 1 ] || continue
      snap "blocks-$k"
      if [ "$(changes)" != "$mark" ]; then
        echo "blocks changed during shot $k: not measured"; rm -f "$out/$last_shot"; continue
      fi
      shots=$((shots + 1))
      n=$(jq '.blocks | length' <<<"$s")
      for i in $(seq 0 $((n - 1))); do
        b=$(jq -c ".blocks[$i]" <<<"$s")
        measured=$((measured + 1))
        echo "block $(jq -c '{text, color, contrast}' <<<"$b")"
        ge "$(jq .contrast <<<"$b")" 4.5 || echo "status contrast below 4.5: $b"
        measure "block-$k-$i" "$(inset "$(jq -c .rect <<<"$b")" 1)" "$(jq -r .color <<<"$b")" && ge "$(jq .contrast <<<"$b")" 4.5 && passed=$((passed + 1))
      done
    done
    echo "blocks measured $measured, at 4.5:1 or more $passed"
    check blocks_measured test "$measured" -ge 2
    check every_block_at_least_4_5 test "$passed" -eq "$measured"
    if [ "$part" = novel-area ]; then
      # Right after a block appears: a shot with it, one held, one let go, all
      # while the overlay neither shows nor takes down blocks. The block's
      # rect must change while held (the game's line under it) and come back.
      differs() { # differs <a.png> <b.png> <rect x,y,w,h>: pixels that differ by over 10%
        local g; g=$(awk -F, '{ printf "%dx%d+%d+%d", $3, $4, $1, $2 }' <<<"$3")
        magick compare -metric AE -fuzz 10% <(magick "$1" -crop "$g" +repage png:-) <(magick "$2" -crop "$g" +repage png:-) null: 2>&1 | awk '{ print int($1) }'
      }
      pshot() { last_shot="$(printf '%s-%02d-%s.png' "$part" "$n_shot" "$1")"; shot "$last_shot"; n_shot=$((n_shot + 1)); }
      peeked=0
      for _ in 1 2 3 4; do
        seen=$(shown)
        wait_until 900 eval '[ "$(shown)" -gt "$seen" ]' || break
        sleep 0.5; mark=$(changes)
        s=$(status); [ "$(jq '.blocks | length' <<<"$s")" -ge 1 ] || continue
        r=$(inset "$(jq -c .blocks[0].rect <<<"$s")" 1)
        park; pshot peek-before; before=$last_shot
        ctl peek on >/dev/null; sleep 0.25
        s=$(status); pshot peek-held; held=$last_shot
        ctl peek off >/dev/null; sleep 0.25
        pshot peek-let-go; after=$last_shot
        [ "$(changes)" = "$mark" ] || { echo "blocks changed during the peek shots"; rm -f "$out/$before" "$out/$held" "$out/$after"; ctl peek off >/dev/null; continue; }
        peeked=1; break
      done
      check peek_shots_taken test "$peeked" = 1
      check peek_status test "$(jq .peeking <<<"$s")" = true
      check peek_hides_blocks test -z "$(jq -r '.backdrops[]?' <<<"$s")"
      if [ "$peeked" = 1 ]; then
        d_held=$(differs "$out/$before" "$out/$held" "$r"); d_back=$(differs "$out/$before" "$out/$after" "$r")
        echo "block rect $r: $d_held pixels change while held, $d_back after let go"
        check peek_shows_the_game_under_the_block test "${d_held:-0}" -gt 200
        check peek_let_go_brings_the_block_back test "${d_back:-999999}" -lt $(( ${d_held:-0} / 10 + 1 ))
      fi
      check peek_released test "$(ctl status | jq .peeking)" = false
    fi
    ;;
  crossfade)
    # The novel's in-place blocks are replaced line by line. Each fade is
    # slowed to 1.2 s; from the `blocks_gone` that takes a line's blocks down
    # until its next line's blocks are in, shots are taken back to back, each
    # with the status (every block's alpha, how many fade out) read just
    # before it.
    read -r ax ay aw ah <<<"$(awk -v gx="$gx" -v gy="$gy" -v w="$gw" -v h="$gh" \
      'BEGIN { x = int(gx + 0.07 * w - 8); y = int(gy + 0.70 * h - 8); printf "%d %d %d %d", x, y, int(gx + 0.93 * w + 8) - x, int(gy + 0.885 * h + 8) - y }')"
    ctl area "$ax" "$ay" "$aw" "$ah" in-place >/dev/null
    ov=$p-overlay.jsonl
    gone() { grep -c '"event":"blocks_gone"' "$ov" 2>/dev/null || true; }
    seq_log=$p-sequence.jsonl; : >"$seq_log"
    park
    # Blocks on screen, then taken down.
    wait_until 900 eval '[ "$(ctl status | jq ".blocks | length")" -ge 1 ]'
    seen=$(gone)
    wait_until 900 eval '[ "$(gone)" -gt "$seen" ]' || echo "no blocks taken down"
    t0=$(date +%s%N); full=0
    for i in $(seq 1 30); do
      s=$(ctl status); t=$(( ($(date +%s%N) - t0) / 1000000 ))
      name=$(printf '%s-%02d-t%04dms.png' "$part" "$i" "$t"); shot "$name"
      jq -c --arg shot "$name" --argjson t "$t" '{shot: $shot, t_ms: $t, alpha: [.blocks[].alpha], fading_out, rects: [.blocks[].rect]}' <<<"$s" | tee -a "$seq_log"
      # Two shots in a row with the new blocks drawn in full end the burst.
      if jq -e '(.blocks | length > 0) and all(.blocks[]; .alpha == 1) and .fading_out == 0' <<<"$s" >/dev/null; then
        full=$((full + 1)); [ "$full" -ge 2 ] && break
      fi
      [ "$t" -gt 4000 ] && break
    done
    # The settled reference: the last shot, new blocks in full.
    name=$(jq -sr '.[-1].shot' "$seq_log")
    r=$(inset "$(jq -c '.blocks[0].rect' <<<"$s")" 1)
    differs() {
      local g; g=$(awk -F, '{ printf "%dx%d+%d+%d", $3, $4, $1, $2 }' <<<"$3")
      magick compare -metric AE -fuzz 10% <(magick "$1" -crop "$g" +repage png:-) <(magick "$2" -crop "$g" +repage png:-) null: 2>&1 | awk '{ print int($1) }'
    }
    # Pixels of the new block's rect that still differ from the settled shot.
    diffs=()
    while read -r shot_name; do
      diffs+=("$(differs "$out/$shot_name" "$out/$name" "$r")")
    done < <(jq -r 'select(.alpha | length > 0) | .shot' "$seq_log")
    echo "block rect $r; differing pixels per shot: ${diffs[*]}"
    jq -s --argjson d "$(printf '%s\n' "${diffs[@]}" | jq -s .)" '[.[] | select(.alpha | length > 0)] | to_entries | map(.value + {differs: $d[.key]})' "$seq_log" >"$p-sequence-measured.json"
    mid=$(jq '[.[] | select(.alpha | length > 0) | select(.alpha | min > 0.05 and min < 0.95)] | length' "$p-sequence-measured.json")
    check several_shots_mid_fade test "$mid" -ge 3
    check alpha_rises_monotonically jq -e '[.[] | select(.alpha | length > 0) | .alpha | min] | . == sort' "$p-sequence-measured.json"
    check old_block_fades_out_meanwhile jq -se 'any(.[]; .fading_out >= 1)' "$seq_log"
    check settled_alpha_full jq -e '.alpha | length > 0 and all(. == 1)' <<<"$(tail -n1 "$seq_log")"
    check settled_nothing_fading test "$(jq .fading_out <<<"$s")" = 0
    check pixels_converge_on_the_settled_block jq -e '[.[] | .differs] | (.[0] > 4 * (.[-1] + 25)) and ([range(1; length) as $i | .[$i] <= .[$i - 1] * 1.15 + 25] | all)' "$p-sequence-measured.json"
    ;;
esac
check overlay_never_got_a_key test "$(ctl status | jq .key_presses)" -eq 0
la=$(cat /proc/loadavg)
ctl quit >/dev/null 2>&1
sleep 0.5
{
  echo "{\"part\":\"$part\",\"compositor\":\"$comp\",\"loadavg\":\"$la\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false),\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "]}"
} | jq . >"$p-results.json"
echo "results: $p-results.json (fail=$fail)"
exit $fail
