#!/usr/bin/env bash
# Spike "capture without dialogs", part 1: ext-image-copy-capture of one
# toplevel, no portal. Run from the repo root inside `nix develop`, after
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml
#   cargo build --release --manifest-path spikes/capture/Cargo.toml
#
#   spikes/capture/scripts/run-toplevel.sh <cosmic|sway|niri|kwin> <display-number>
#
# 1. Records the compositor's capture-related globals.
# 2. Starts the test game (wl-game, repainting a 20x20 square at 10 fps) and the
#    probe overlay as a solid magenta box over the game.
# 3. Captures the game's toplevel: asserts zero magenta pixels; logs damage,
#    presentation times and frame intervals (polled at 30 Hz, then unthrottled).
# 4. Captures the output for contrast: asserts the magenta box is present.
set -uo pipefail
comp=${1:?compositor}; disp=${2:?display number}
root=$(cd "$(dirname "$0")/../../.." && pwd)
G=$root/spikes/geometry/target/release
C=$root/spikes/capture/target/release
ev=$root/docs/verification/phase0/capture
state=$root/.cache/capture/$comp
mkdir -p "$ev"
rm -rf "$state"
"$root/scripts/nested/session.sh" start "$comp" "$disp" "$state" >/dev/null || exit 1
# shellcheck disable=SC1091
source "$state/env"
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null; "$root/scripts/nested/session.sh" stop "$state"; }
trap cleanup EXIT

wi=$(nix build --no-link --print-out-paths nixpkgs#wayland-utils 2>/dev/null)/bin/wayland-info
"$wi" 2>/dev/null | grep -oE "interface: '[a-z0-9_]+', +version: +[0-9]+" | sed -E "s/interface: '([^']+)', +version: +([0-9]+)/\1 v\2/" \
  | grep -E 'image_copy_capture|image_capture_source|foreign_toplevel|screencopy|export_dmabuf|screencast|linux_dmabuf' \
  >"$ev/globals-$comp.txt"
echo "== globals ($comp)"; cat "$ev/globals-$comp.txt"
if ! grep -q '^ext_image_copy_capture_manager_v1' "$ev/globals-$comp.txt" ||
   ! grep -q '^ext_foreign_toplevel_image_capture_source_manager_v1' "$ev/globals-$comp.txt"; then
  echo "{\"compositor\":\"$comp\",\"toplevel_capture\":\"unsupported: no ext_image_copy_capture_manager_v1 / ext_foreign_toplevel_image_capture_source_manager_v1 global\"}" \
    | tee "$ev/toplevel-$comp-result.json"
  exit 0
fi

"$G/wl-game" --animate-fps 10 >"$state/game.jsonl" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q configure "$state/game.jsonl" && break; sleep 0.1; done
sleep 1
box=400,300,300,200
"$G/probe-overlay" --fill "$box" >"$state/probe.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q PROBE_READY "$state/probe.log" && break; sleep 0.1; done
sleep 0.5

echo "== toplevel capture, polled at 30 Hz for 3 s"
"$C/toplevel-capture" --app-id iwr-game --frames 90 --min-interval-ms 33 --timeout 15 \
  --png "$ev/toplevel-$comp-frame0.png" --log "$ev/toplevel-$comp-frames-30hz.jsonl" \
  | tee "$ev/toplevel-$comp-summary-30hz.json"
echo "== toplevel capture, unthrottled (next capture requested as soon as a frame is ready)"
"$C/toplevel-capture" --app-id iwr-game --frames 40 --timeout 15 \
  --log "$ev/toplevel-$comp-frames-unthrottled.jsonl" | tee "$ev/toplevel-$comp-summary-unthrottled.json"
echo "== output capture (contrast: the overlay must be visible here)"
"$C/toplevel-capture" --output --frames 1 --png "$ev/output-$comp-frame0.png" --log "$ev/output-$comp-frames.jsonl" | tee "$ev/output-$comp-summary.json"

top_mag=$(jq .magenta_pixels_max "$ev/toplevel-$comp-summary-30hz.json")
out_mag=$(jq .magenta_pixels_max "$ev/output-$comp-summary.json")
uncovered=$(jq .changes_outside_reported_damage "$ev/toplevel-$comp-summary-30hz.json")
pass=false
[ "$top_mag" = 0 ] && [ "$out_mag" -gt 0 ] && [ "$uncovered" = 0 ] && pass=true
jq -n --arg comp "$comp" --argjson top "$top_mag" --argjson out "$out_mag" --argjson unc "$uncovered" --argjson pass $pass \
  '{compositor:$comp, toplevel_magenta_pixels:$top, output_magenta_pixels:$out, probe_box_pixels:60000,
    damage_misses:$unc, overlay_excluded_from_toplevel_capture:$pass}' | tee "$ev/toplevel-$comp-result.json"
