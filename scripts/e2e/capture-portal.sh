#!/usr/bin/env bash
# iwr-capture PortalCapture on KDE (xdg-desktop-portal-kde + PipeWire), with
# the picker clicked by injected input, as in the Phase 0 portal-persist
# spike. Run from the repo root inside `nix develop`, after
#   cargo build --workspace
#   (cd spikes/capture/portal-persist && cargo build --release)   # iwr-kwin-shot
#
#   scripts/e2e/capture-portal.sh <display-number> <out-dir>
#
# Uses spikes/capture/portal-persist/scripts/{kwin-virtual,portals,input,shot,
# windows,audit}.sh: kwin_wayland --virtual (OpenGL on renderD128; the
# Xvfb-nested KWin cannot screencast), the real portal stack on a private bus.
#
# run1  no token: the picker (types WINDOW|MONITOR, persist_mode=2) appears;
#       an injected click on the game's card picks it. Frames, damage, latency
#       and frame geometry are checked; the fresh token is saved to a
#       FileTokenStore.
# run2  PipeWire, WirePlumber, the permission store, the backend and the
#       frontend are restarted; the overlay runs over the game. The token from
#       run1 must restore the stream with no picker, and no overlay pixel may
#       reach the window frames.
# Writes <out>/portal-kde-* and <out>/portal-kde-results.json.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:?display number}; out=${2:?out dir}
repo=$(cd "$(dirname "$0")/../.." && pwd)
pp=$repo/spikes/capture/portal-persist/scripts
bin=$repo/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=portal-kde
rm -f "$out/$P"-*
work=$repo/.cache/sessions/capture-portal-kde-$num
state=$work/state; persist=$work/persist
rm -rf "$work"; mkdir -p "$state" "$persist/data/applications"
export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false
[ -x "$repo/spikes/capture/portal-persist/target/release/iwr-kwin-shot" ] || { echo "build spikes/capture/portal-persist first" >&2; exit 1; }
t_begin=$(date '+%Y-%m-%d %H:%M:%S')

results=(); fail=0
check() { local name=$1; shift
  if "$@" >/dev/null; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi; }
guard() { case "$XDG_RUNTIME_DIR" in "/tmp/claude-1000/iwr-rt$num") ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac; }
shot() { "$pp/shot.sh" kde "$state" "$1"; }
windows() { "$pp/windows.sh" kde "$state" 2>/dev/null | jq -c . 2>/dev/null; }
picker_rect() { jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(tostring) | join(" ")' <<<"$1" | head -n1; }
park() { "$pp/input.sh" kde "$state" move 1274 794 >/dev/null 2>&1; sleep 0.3; }
stack_start() {
  "$pp/portals.sh" start kde "$state" "$persist" >>"$work/harness.log" 2>&1 || { echo "portal stack failed"; exit 1; }
  "$pp/input.sh" kde "$state" start >>"$work/harness.log" 2>&1 || { echo "input failed"; exit 1; }
}
stack_stop() { "$pp/input.sh" kde "$state" stop >>"$work/harness.log" 2>&1; "$pp/portals.sh" stop "$state" >>"$work/harness.log" 2>&1; }
pids=()
cleanup() {
  ( source "$state/env" 2>/dev/null; IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock "$bin/iwannaread" ctl quit ) >/dev/null 2>&1
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  stack_stop; "$pp/kwin-virtual.sh" stop "$state" >>"$work/harness.log" 2>&1
}
trap cleanup EXIT

"$pp/kwin-virtual.sh" start "$num" "$state" >>"$work/harness.log" 2>&1 || { echo "kwin failed"; tail "$work/harness.log"; exit 1; }
# The host app id the probe registers: GIO needs a .desktop file whose Exec exists.
appid=io.github.iwannaread.CaptureProbe
printf '[Desktop Entry]\nType=Application\nName=iwannaread capture probe\nExec=%s\nNoDisplay=true\n' "$bin/iwr-capture-probe" \
  >"$persist/data/applications/$appid.desktop"
( source "$state/env"; guard
  exec "$bin/iwr-stimulus" --title "Stimulus VN" --size 800x500 --animate-fps 30 --line "PORTAL CAPTURE TEST (KDE)" --log "$work/game.jsonl"
) >"$work/game.stderr" 2>&1 &
pids+=($!)
sleep 3
stack_start
cp "$state/portal-versions.txt" "$out/$P-portal-stack.txt"

probe_bg() { # probe_bg <tag> <extra args...>; sets PROBE_PID
  local tag=$1; shift
  ( source "$state/env"; source "$state/portal-env"; guard
    exec "$bin/iwr-capture-probe" portal --restore-key stimulus-vn --token-dir "$persist/tokens" --app-id "$appid" \
      --window-title "Stimulus VN" --ticks "$work/game.jsonl" --log "$out/$P-$tag-frames.jsonl" "$@"
  ) >"$out/$P-$tag.json" 2>"$out/$P-$tag-client.log" </dev/null &
  PROBE_PID=$!; pids+=($PROBE_PID)
  for _ in $(seq 50); do grep -q 'Start sent' "$out/$P-$tag-client.log" 2>/dev/null && break; sleep 0.1; done
}
watch_start() { # watch_start <tag>: poll the window list until Start answers; sets PICKER
  local tag=$1 t0=$SECONDS w
  PICKER=0; : >"$out/$P-$tag-windows-during-start.jsonl"
  while ((SECONDS - t0 < 20)); do
    grep -q 'Start answered' "$out/$P-$tag-client.log" && break
    w=$(windows); echo "{\"t\":$((SECONDS - t0)),\"windows\":$w}" >>"$out/$P-$tag-windows-during-start.jsonl"
    [ -n "$(picker_rect "$w")" ] && { PICKER=1; PICKER_WINDOWS=$w; break; }
    sleep 0.3
  done
}

# ---- run1: no token, the picker appears, an injected click picks the game
park; shot "$out/$P-01-run1-before-start.png"
probe_bg run1 --duration 6 --max-fps 60 --png-first "$out/$P-03-run1-frame-first.png" --png-last "$out/$P-04-run1-frame-last.png"
watch_start run1
if [ "$PICKER" = 1 ]; then
  sleep 1.5
  shot "$out/$P-02-run1-picker.png"
  read -r x y w h <<<"$(picker_rect "$PICKER_WINDOWS")"
  # types=WINDOW|MONITOR: the monitor card is on top, the "Windows" section
  # below it; the game's card centre is 504 px below the dialog's top edge.
  # In single-selection mode one click selects and accepts.
  cx=$((x + w / 2)); cy=$((y + 504))
  echo "picker at [$x,$y,${w}x$h]; clicking the game card at $cx,$cy"
  "$pp/input.sh" kde "$state" click "$cx" "$cy"
fi
for _ in $(seq 200); do kill -0 "$PROBE_PID" 2>/dev/null || break; sleep 0.1; done
park; shot "$out/$P-05-run1-screen-after.png"
"$pp/windows.sh" kde "$state" >"$out/$P-run1-windows-after.json" 2>&1
echo "run1: $(jq -c '{frames, frames_with_damage, damaged_fps, damage_misses, source_kind, excludes_overlays, tick_to_delivered_ms, start_ms, error}' "$out/$P-run1.json")"
check run1_picker_shown test "$PICKER" = 1
check run1_token_issued_and_saved test -s "$persist/tokens/stimulus-vn.token"
check run1_window_source jq -e '.source_kind == "window" and .excludes_overlays == true and .stats.source_type == "Window"' "$out/$P-run1.json"
check run1_frames_delivered jq -e '.frames > 30 and .error == null' "$out/$P-run1.json"
check run1_damage_meta_present jq -e '.stats.pipewire.buffers_with_damage_meta > 0' "$out/$P-run1.json"
check run1_damage_covers_every_change jq -e '.damage_misses == 0' "$out/$P-run1.json"
check run1_ticks_decoded jq -e '.tick_to_delivered_ms.n > 30' "$out/$P-run1.json"
cp "$persist/tokens/stimulus-vn.token" "$work/token-run1.txt" 2>/dev/null
# Frame geometry: the frame is found in the screenshot where Frame::geometry says.
( source "$state/env"; guard; "$bin/iwr-capture-probe" locate --screen "$out/$P-05-run1-screen-after.png" --window "$out/$P-04-run1-frame-last.png" ) >"$out/$P-run1-locate.json"
echo "run1 locate: $(jq -c . "$out/$P-run1-locate.json"); geometry: $(jq -c .geometry_last "$out/$P-run1.json")"
# NCC is below 1 only because the tick strip (216x12 px of black/white cells)
# changes between the frame and the screenshot; the position must be exact.
check run1_geometry_matches_screenshot jq -e --slurpfile r "$out/$P-run1.json" '.ncc > 0.95 and ([.x, .y, .w, .h] == ($r[0].geometry_last.logical | map(floor)))' "$out/$P-run1-locate.json"

# ---- restart the portal stack; the permission store database survives
stack_stop; sleep 1; stack_start

# ---- run2: token from run1, overlay over the game
read -r cx cy cw ch <<<"$(jq -r '.geometry_last.content | map(floor | tostring) | join(" ")' "$out/$P-run1.json")"
panel="$((cx + cw * 5 / 100)),$((cy + ch * 70 / 100)),$((cw * 90 / 100)),$((ch * 25 / 100))"
echo "overlay panel: $panel"
( source "$state/env"; guard; export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  exec "$bin/iwannaread" overlay --panel "$panel" --log "$work/overlay.jsonl" ) >"$work/overlay.stderr" 2>&1 &
pids+=($!)
( source "$state/env"; export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  for _ in $(seq 100); do "$bin/iwannaread" ctl status >/dev/null 2>&1 && break; sleep 0.1; done
  "$bin/iwannaread" ctl text "OVERLAY: must not reach the portal window stream" >/dev/null )
sleep 2; park
shot "$out/$P-06-run2-before-start-with-overlay.png"
# Reference: the last run1 frame, below the title bar and the tick strip
# (frame rows 0..49), which change with the animation.
probe_bg run2 --duration 5 --max-fps 60 --png-last "$out/$P-07-run2-frame-with-overlay.png" \
  --reference "$out/$P-04-run1-frame-last.png" --reference-region 0,50,800,486
watch_start run2
answered_fast=$(awk -F'[][]' '/Start answered/ {print ($2 + 0 < 2.0) ? 1 : 0}' "$out/$P-run2-client.log")
sleep 1
shot "$out/$P-08-run2-after-start.png"
"$pp/audit.sh" "$state" >"$out/$P-run2-isolation-audit.txt" 2>&1
for _ in $(seq 200); do kill -0 "$PROBE_PID" 2>/dev/null || break; sleep 0.1; done
echo "run2: $(jq -c '{frames, damaged_fps, ref_diff_max, start_ms, error, token_offered: .stats.restore_token_offered, token_returned: .stats.restore_token_returned}' "$out/$P-run2.json")"
( source "$state/env"; guard
  "$bin/iwr-capture-probe" compare --a "$out/$P-06-run2-before-start-with-overlay.png" --b "$out/$P-08-run2-after-start.png" --region 0,200,1280,600
  ) >"$out/$P-run2-screen-diff-before-after-start.json"
( source "$state/env"; guard
  "$bin/iwr-capture-probe" compare --a "$out/$P-05-run1-screen-after.png" --b "$out/$P-06-run2-before-start-with-overlay.png" --region "$panel"
  ) >"$out/$P-run2-overlay-on-screen.json"
check run2_no_picker test "$PICKER" = 0
check run2_start_answered_without_input test "${answered_fast:-0}" = 1
check run2_screen_unchanged_by_start jq -e '.differing == 0' "$out/$P-run2-screen-diff-before-after-start.json"
check run2_token_offered_and_renewed jq -e '.stats.restore_token_offered and .stats.restore_token_returned' "$out/$P-run2.json"
check run2_frames_delivered jq -e '.frames > 30 and .error == null' "$out/$P-run2.json"
check run2_overlay_visible_on_screen jq -e '.differing > 1000' "$out/$P-run2-overlay-on-screen.json"
check run2_overlay_absent_from_every_window_frame jq -e '.ref_diff_max == 0' "$out/$P-run2.json"
check run2_isolation_audit grep -q '^audit: PASS' "$out/$P-run2-isolation-audit.txt"

# ---- the permission store and the host journal
( source "$state/env"; guard
  dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore \
    org.freedesktop.impl.portal.PermissionStore.List string:screencast ) >"$out/$P-permission-store.txt" 2>&1
trap - EXIT; cleanup
{
  echo "# journalctl --user --since \"$t_begin\": lines per _EXE of this run's programs"
  journalctl --user --since "$t_begin" --no-pager -o verbose 2>/dev/null | grep -E '^\s+_EXE=' | sort | uniq -c |
    grep -E 'kwin|xdg-desktop-portal|xdg-permission|pipewire|wireplumber|iwr-|iwannaread|dbus-daemon' || echo "  none"
} >"$out/$P-host-journal.txt"
grep -aE 'screencast|ScreenCast|restore|Restore|persist|token' "$state/portal-log/frontend.log" 2>/dev/null | cut -c1-300 >"$out/$P-frontend.log"
# Informational: other agents may run the same store paths at the same time.
{
  printf '{"desktop":"kde","display":%s,"pass":%s,"checks":[%s],' "$num" "$([ $fail = 0 ] && echo true || echo false)" "$(IFS=,; echo "${results[*]}")"
  printf '"run1":%s,"run1_locate":%s,"run2":%s}\n' "$(jq -c . "$out/$P-run1.json")" "$(jq -c . "$out/$P-run1-locate.json")" "$(jq -c . "$out/$P-run2.json")"
} | jq . >"$out/$P-results.json"
echo "kde portal: $([ $fail = 0 ] && echo ALL PASS || echo FAILURES)"
exit $fail
