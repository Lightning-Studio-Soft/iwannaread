#!/usr/bin/env bash
# End-to-end test: the overlay survives its compositor going away and coming
# back on the same socket, as KWin does when its wrapper restarts it after a
# crash (a real desktop, docs/phase2/capture-card.md "Real hardware"). Before, it panicked in layershellev
# ("Error during event loop!: … Connection reset by peer"). Run inside
# `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/compositor-restart.sh <display-number> <out-dir>   (headless sway)
#
# Checks: no panic; the same process starts again (exec, same PID) once a new
# sway answers on the same socket, and draws its bar there; with no compositor
# coming back it gives up after 30 s with a message.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
e2e_start

sock=$WAYLAND_DISPLAY
# session.sh lists its processes in $state/pids, the compositor last.
old=$(tail -n1 "$state/pids")
[ "$(cat "/proc/$old/comm" 2>/dev/null)" = sway ] || { echo "no sway at pid $old" >&2; exit 1; }
start_sway() {
  local drm=()
  [ -e /dev/dri/renderD128 ] && drm=(WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128)
  env WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_LIBINPUT_NO_DEVICES=1 "${drm[@]}" \
    sway -c "$state/sway.conf" >>"$state/log/compositor.log" 2>&1 &
  new_sway=$!
  echo "$new_sway" >>"$state/pids"   # stopped with the session
  for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/$sock" ] && break; sleep 0.1; done
}

"$bin/iwannaread" overlay --text "Before the compositor went away" --log "$out/overlay.jsonl" \
  >"$out/overlay.stderr" 2>&1 &
app=$!
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1
shot 01-before.png

# 1. The compositor goes away, and a new one comes up on the same socket.
kill "$old"
for _ in $(seq 50); do kill -0 "$old" 2>/dev/null || break; sleep 0.1; done
sleep 1
check overlay_did_not_panic test -z "$(grep -l panicked "$out/overlay.stderr")"
check overlay_waits_for_the_compositor kill -0 "$app"
start_sway
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
check same_process_started_again kill -0 "$app"
check control_socket_answers_again ctl status
ctl json '{"cmd":"set_text","text":"After the compositor came back"}' >/dev/null
for _ in $(seq 50); do [ "$(ctl status | jq '.surface.width // 0 | floor')" -gt 0 ] && break; sleep 0.1; done
sleep 1
s=$(status)
check surface_back_on_the_new_compositor test "$(jq '.surface.width // 0 | floor' <<<"$s")" -gt 0
check new_text_shown test "$(jq -r .text <<<"$s")" = "After the compositor came back"
grep -q "starting again" "$out/overlay.stderr"
check says_it_started_again test $? -eq 0
shot 02-after.png

# 2. No compositor comes back: it gives up after 30 s, with a message.
kill "$new_sway"
for _ in $(seq 400); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
check gives_up_when_none_comes_back test "$(kill -0 "$app" 2>/dev/null && echo alive || echo gone)" = gone
grep -q "did not come back within 30 s" "$out/overlay.stderr"
check says_why_it_gave_up test $? -eq 0
check still_no_panic test -z "$(grep -l panicked "$out/overlay.stderr")"

# e2e_finish asks the overlay to quit, which is gone already.
e2e_finish
