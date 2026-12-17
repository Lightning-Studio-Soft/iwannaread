#!/usr/bin/env bash
# End-to-end test: a capture card's live mirror, with `iwannaread run` reading
# a folder of frames as the card (`--capture card:frames:DIR`), real OCR and
# the echo translator, on headless sway. Run inside `nix develop` after
# `cargo build --workspace` and
# `cargo build --release -p iwannaread -p iwr-hdmi-sim` (the app runs as
# shipped: a debug build decodes and draws too slowly for 30 fps).
#
#   scripts/e2e/mirror.sh <display-number> <out-dir> [FRAMES_DIR]
#
# Without FRAMES_DIR it plays the card simulator's screens (licence-clean,
# so the evidence can be committed): three visual-novel lines, each typed
# out over 1.5 s and then held for 2 s, then two rhythm-game screens; every
# frame carries fresh noise, as on a real card. FRAMES_DIR can be recorded
# footage instead: game pictures stay under .cache/ and are never committed,
# so point <out-dir> there too.
#
# Checks:
# - the picture never blanks: a burst of screenshots, each with the picture
#   in the panel (the panel's backplate alone is flat);
# - the old translation goes as soon as its line does (`blocks_gone` within
#   a few frames of the new picture), not after the next read;
# - a translation is drawn no larger than the text it replaces, and its box
#   is not much larger than the original's.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}; frames=${3:-}
# The clip's scene changes are known only for the synthetic clip.
synthetic=$([ -z "$frames" ] && echo 1 || echo 0)
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
rel=$root/target/${IWR_E2E_PROFILE:-release}
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_SETUP=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
# As slow as an online engine's first token, so a line's text arrives after
# its blocks.
export IWR_ECHO_DELAY_MS=${IWR_ECHO_DELAY_MS:-300}
rm -rf "$out"/burst
rm -f "$out"/*.png "$out"/*.jsonl "$out"/*.json "$out"/*.stderr "$out"/*.txt 2>/dev/null

if [ -z "$frames" ]; then
  frames=$root/.cache/mirror-e2e/clip
  if [ ! -e "$frames/.done" ]; then
    rows=$root/.cache/mirror-e2e/rows
    rm -rf "$rows" "$frames"; mkdir -p "$rows" "$frames/pics"
    "$rel/iwr-hdmi-sim" --png-out "$rows/vn" --scene vn >/dev/null || exit 1
    "$rel/iwr-hdmi-sim" --png-out "$rows/rhythm" --scene rhythm >/dev/null || exit 1
    noisy() { magick "$1" -attenuate 0.15 +noise Gaussian -quality 85 "$2"; }
    n=0
    add() { # add PICTURE: one more frame of the clip
      ln -s "pics/$1" "$(printf '%s/%05d.jpg' "$frames" "$n")"; n=$((n + 1))
    }
    for r in 1 2 3; do
      src=$rows/vn/row-0$r.png
      # Typed out: the line is uncovered left to right over 45 frames, the
      # rest of its row still the dialogue box's colour (20,24,56).
      if [ "$r" -gt 1 ]; then
        for k in $(seq 0 44); do
          x=$((140 + k * 26))
          magick "$src" -fill 'rgb(20,24,56)' -draw "rectangle $x,830 1822,1022" png:- |
            noisy - "$frames/pics/vn$r-10$(printf %02d "$k").jpg"
          add "vn$r-10$(printf %02d "$k").jpg"
        done
      fi
      for v in 0 1 2 3 4 5; do noisy "$src" "$frames/pics/vn$r-$v.jpg"; done
      for i in $(seq 0 59); do add "vn$r-$((i % 6)).jpg"; done
    done
    for r in 1 2; do
      for v in 0 1 2 3 4 5; do noisy "$rows/rhythm/row-0$r.png" "$frames/pics/rhythm$r-$v.jpg"; done
      for i in $(seq 0 59); do add "rhythm$r-$((i % 6)).jpg"; done
    done
    touch "$frames/.done"
  fi
fi
export IWR_FRAMES_LOG=$out/frames.jsonl

e2e_start
"$rel/iwannaread" run --capture "card:frames:$frames" --translator echo --tm off \
  --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl" >"$out/app.stderr" 2>&1 &
app=$!
wait_for_event "$out/overlay.jsonl" live_frame 200
check live_frames_reach_the_overlay wait_for_event "$out/overlay.jsonl" live_frame 1
# Into the first line's hold (the clip starts with it, 2 s), translated.
sleep 1.5
s=$(status)
panel=$(jq -c .panel <<<"$s")
shot 01-mirror-line.png

# The picture never blanks: a flat panel (its backplate alone) has almost no
# spread; the game picture has plenty.
mkdir -p "$out/burst"
read -r px py pw ph < <(jq -r '[.x, .y, .width, .height] | map(round) | @tsv' <<<"$panel")
blank=0 shots=40
for i in $(seq -w 1 "$shots"); do
  "$root/scripts/nested/shot.sh" "$state" "$out/burst/$i.png"
done
for f in "$out"/burst/*.png; do
  sd=$(magick "$f" -crop "$((pw - 40))x$((ph - 40))+$((px + 20))+$((py + 20))" +repage \
    -colorspace gray -format '%[fx:int(1000*standard_deviation)]' info:)
  echo "$(basename "$f") $sd" >>"$out/burst.txt"
  [ "$sd" -lt 20 ] && blank=$((blank + 1))
done
echo "blank shots: $blank of $shots"
check picture_never_blanks test "$blank" -eq 0

# Sizes, on whatever is shown now and at the end of the clip.
sizes() { # sizes STATUS: one line per block, drawn vs original
  jq -c '.blocks[] | {text: .text[0:30], size: .text_size, line: .line_height,
    area_ratio: ((.rect.width * .rect.height) / (.original.width * .original.height) | . * 100 | round / 100)}' <<<"$1"
}
sizes "$s" >>"$out/sizes.jsonl"
for _ in $(seq 120); do
  grep -q '"file":"rhythm2-' "$out/frames.jsonl" && break; sleep 0.1
done
sleep 1.5
s2=$(status)
shot 02-mirror-rhythm.png
sizes "$s2" >>"$out/sizes.jsonl"
cat "$out/sizes.jsonl"
check translations_seen test "$(wc -l <"$out/sizes.jsonl")" -ge 3
check text_no_larger_than_the_original \
  test "$(jq -s 'map(select(.line != null and .size > .line + 0.5)) | length' "$out/sizes.jsonl")" -eq 0
check box_at_most_three_times_the_original \
  test "$(jq -s 'map(select(.area_ratio > 3)) | length' "$out/sizes.jsonl")" -eq 0

# The old translation goes with its line: from the first frame of a new
# screen to the pipeline's `blocks_gone` (or new blocks).
kill -0 "$app" 2>/dev/null && ctl quit >/dev/null 2>&1
for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
timing=$(jq -n -c --slurpfile f "$out/frames.jsonl" --slurpfile p "$out/pipeline.jsonl" \
  -f "$root/scripts/e2e/mirror-timing.jq")
echo "$timing" | tee "$out/timing.json"
measured=$(jq '[.[] | select(.first_ms != null)] | length' <<<"$timing")
worst=$(jq '[.[] | .first_ms // 99999] | max // 99999' <<<"$timing")
# A new line of the visual novel changes its speaker's name too: both go.
worst_all=$(jq '[.[] | select(.scene | startswith("vn")) | .all_ms // 99999] | max // 99999' <<<"$timing")
if [ "$synthetic" = 1 ]; then
  check scene_changes_measured test "$measured" -ge 3
  check old_text_goes_within_200_ms test "$worst" -le 200
  check old_line_and_name_go_within_200_ms test "$worst_all" -le 200
fi
check no_panic test -z "$(grep -l panicked "$out/app.stderr")"
e2e_finish "\"blank_shots\":$blank,\"shots\":$shots,\"timing\":$timing"
