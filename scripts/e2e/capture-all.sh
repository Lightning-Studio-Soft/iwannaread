#!/usr/bin/env bash
# Every iwr-capture harness test, one after the other, then the results
# matrix. Run from the repo root inside `nix develop`, after
#   cargo build --workspace
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml
#   (cd spikes/capture/portal-persist && cargo build --release)
#
#   scripts/e2e/capture-all.sh [out-dir]     # default docs/verification/phase1/capture
#
# Displays 180-188 (runtime dirs /tmp/claude-1000/iwr-rt18N). About 20 minutes.
# Sequential on purpose: latency and frame-rate numbers are not shared with
# another test's GPU load (the machine itself is shared; loadavg is recorded).
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/docs/verification/phase1/capture}
mkdir -p "$out"; out=$(cd "$out" && pwd)
cd "$root" || exit 1
log=$out/capture-all-log.txt
# IWR_CAPTURE_ONLY=<step>: rerun one step (window-cosmic, portal-kde,
# geometry-niri, niri-portal, ...), keep the others' evidence, rebuild the matrix.
only=${IWR_CAPTURE_ONLY:-}
[ -n "$only" ] || : >"$log"
run() { # run <step-name> <command...>
  local name=$1; shift
  [ -z "$only" ] || [ "$only" = "$name" ] || return 0
  echo "== $* ($(date -Is), loadavg $(cut -d' ' -f1-3 /proc/loadavg))" | tee -a "$log"
  "$@" 2>&1 | tee -a "$log" | grep -E '^(PASS|FAIL)|ALL PASS|FAILURES'
}
run window-cosmic scripts/e2e/capture-window.sh cosmic 180 "$out"
run window-sway scripts/e2e/capture-window.sh sway 181 "$out"
run window-hyprland scripts/e2e/capture-window.sh hyprland 182 "$out"
run portal-kde scripts/e2e/capture-portal.sh 183 "$out"
run geometry-cosmic scripts/e2e/capture-geometry.sh cosmic 184 "$out"
run geometry-sway scripts/e2e/capture-geometry.sh sway 185 "$out"
run geometry-kwin scripts/e2e/capture-geometry.sh kwin 186 "$out"
run geometry-niri scripts/e2e/capture-geometry.sh niri 187 "$out"
run geometry-hyprland scripts/e2e/capture-geometry.sh hyprland 188 "$out"
run niri-portal scripts/e2e/capture-niri-portal.sh 189 "$out"
run niri-probe sh -c "scripts/e2e/capture-niri-probe.sh 189 >\"$out/niri-window-capture-probe.txt\" 2>&1"

# The matrix.
window_row() {
  local f=$out/window-$1-results.json
  [ -f "$f" ] || { echo null; return; }
  jq -c '{pass, checks: (.checks | map({(.check): .pass}) | add),
    window_frame_size: .a_before.size_first, frame_geometry: .a_before.geometry_first,
    overlay_pixels_in_window_frames: .a_overlay.ref_diff_max,
    idle_game: {frames: .a_overlay.frames, with_damage: .a_overlay.frames_with_damage, idle: .a_overlay.idle_frames},
    animated_30fps_game_max60: {damaged_fps: .b_max60.damaged_fps, damage_misses: .b_max60.damage_misses,
      ticks_logged: .b_max60.ticks_logged_while_capturing, distinct_ticks_seen: .b_max60.distinct_ticks_seen,
      tick_to_frame_ms: .b_max60.tick_to_delivered_ms, presentation_to_frame_ms: .b_max60.present_to_delivered_ms,
      captures: .b_max60.stats.frames_captured, captures_without_damage: .b_max60.stats.frames_without_damage,
      clock: {monotonic: .b_max60.stats.clock_monotonic, realtime_converted: .b_max60.stats.clock_realtime},
      loadavg: .b_max60.loadavg},
    animated_30fps_game_max15: {damaged_fps: .b_max15.damaged_fps, tick_to_frame_ms: .b_max15.tick_to_delivered_ms},
    fullscreen_window_source: {size: .c_before.size_first, geometry: .c_before.geometry_first,
      overlay_pixels_in_window_frames: .c_overlay.ref_diff_max}}' "$f"
}
geometry_row() {
  local f=$out/geometry-$1-results.json
  [ -f "$f" ] || { echo null; return; }
  jq -c '{pass, chain: .chain.order, tests: (.tests | map({(.tag): {pass, source, content_origin, known_position}}) | add)}' "$f"
}
portal=$out/portal-kde-results.json
jq -n --arg date "$(date -Is)" --arg commit "$(git rev-parse --short HEAD 2>/dev/null)" \
  --argjson wc "$(window_row cosmic)" --argjson ws "$(window_row sway)" --argjson wh "$(window_row hyprland)" \
  --argjson gc "$(geometry_row cosmic)" --argjson gs "$(geometry_row sway)" --argjson gk "$(geometry_row kwin)" \
  --argjson gn "$(geometry_row niri)" --argjson gh "$(geometry_row hyprland)" \
  --argjson nr "$(jq -c . "$out/niri-portal-results.json" 2>/dev/null || echo null)" \
  --argjson pk "$([ -f "$portal" ] && jq -c '{pass, checks: (.checks | map({(.check): .pass}) | add),
      run1: {start_ms: .run1.start_ms, frames: .run1.frames, damaged_fps: .run1.damaged_fps, damage_misses: .run1.damage_misses,
        tick_to_frame_ms: .run1.tick_to_delivered_ms, pts_to_frame_ms: .run1.present_to_delivered_ms,
        frame_size: .run1.size_first, frame_geometry: .run1.geometry_last, pipewire: .run1.stats.pipewire,
        token_returned: .run1.stats.restore_token_returned, registered_app_id: .run1.stats.registered_app_id, loadavg: .run1.loadavg},
      run2: {start_ms: .run2.start_ms, frames: .run2.frames, overlay_pixels_in_window_frames: .run2.ref_diff_max,
        token_offered: .run2.stats.restore_token_offered, token_returned: .run2.stats.restore_token_returned}}' "$portal" || echo null)" \
  '{date: $date, commit: $commit,
    window_capture_ext_image_copy_capture: {cosmic: $wc, sway: $ws, hyprland: $wh},
    portal_capture: {kde: $pk},
    geometry: {cosmic: $gc, sway: $gs, kwin: $gk, niri: $gn, hyprland: $gh},
    window_source_support: {
      cosmic: {backend: "ext-image-copy-capture", window_source: true, excludes_overlays: true, dialog: false, tested: true},
      sway: {backend: "ext-image-copy-capture", window_source: true, excludes_overlays: true, dialog: false, tested: true},
      hyprland: {backend: "ext-image-copy-capture", window_source: true, excludes_overlays: true, dialog: false, tested: true},
      kde: {backend: "portal (xdg-desktop-portal-kde)", window_source: true, excludes_overlays: true, dialog: "once; restore token after", tested: true},
      niri: {backend: "portal (xdg-desktop-portal-gnome over the Mutter ScreenCast API niri serves; niri has no ext-image-copy-capture)", window_source: "picker and RecordWindow reached niri; streaming untestable nested (no GBM device)", tested: "partial", result: $nr}}}' \
  >"$out/results.json"
jq -r '"window: cosmic \(.window_capture_ext_image_copy_capture.cosmic.pass) sway \(.window_capture_ext_image_copy_capture.sway.pass) hyprland \(.window_capture_ext_image_copy_capture.hyprland.pass)",
       "portal: kde \(.portal_capture.kde.pass)",
       "geometry: " + ([.geometry | to_entries[] | "\(.key) \(.value.pass)"] | join(" "))' "$out/results.json" | tee -a "$log"
