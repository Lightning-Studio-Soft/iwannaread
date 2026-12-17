#!/usr/bin/env bash
# Run on the target PC (over ssh): restart the Flatpak app with the Plasma
# session's environment, as the launcher starts it, with the overlay log on
# (~/.var/app/com.lightningstudiosoft.iwannaread/overlay.jsonl). An app started
# from a plain ssh shell (XDG_SESSION_TYPE=tty, no XDG_CURRENT_DESKTOP) once
# took no clicks on the real-card PC; a lock of the screen may have been the cause
# (docs/phase2/capture-card.md "Real hardware"), but this is how the launcher starts it anyway.
#   bash restart-in-session.sh [--wayland-trace]   # the trace: Wayland input
#   and output messages in /tmp/iwr-run.log
set -u
ps_pid=$(pgrep -x plasmashell | head -1)
timeout 5 flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread ctl quit >/dev/null 2>&1
for _ in $(seq 40); do pgrep -f "[l]ibexec/iwannaread run" >/dev/null || break; sleep 0.25; done
pkill -f "[l]ibexec/iwannaread run"; sleep 0.5
log=$HOME/.var/app/com.lightningstudiosoft.iwannaread/overlay.jsonl
# The pipeline's log too: what OCR read, the blocks and their colours.
plog=$HOME/.var/app/com.lightningstudiosoft.iwannaread/pipeline.jsonl
rm -f "$log" "$plog"
(
  unset XDG_SESSION_ID XDG_SESSION_TYPE XDG_SESSION_CLASS SSH_CONNECTION SSH_CLIENT SSH_TTY
  while IFS= read -r -d '' kv; do
    case "$kv" in
      XDG_*=*|WAYLAND_DISPLAY=*|DISPLAY=*|DBUS_SESSION_BUS_ADDRESS=*|KDE_*=*|QT_*=*|LANG=*|PATH=*) export "$kv" ;;
    esac
  done < "/proc/$ps_pid/environ"
  if [ "${1:-}" = --wayland-trace ]; then
    # The Wayland messages about input, outputs and the layer surface, beside
    # the app's own log: whether pointer events still reach the app when it
    # stops taking clicks. Drawing and the graphics driver's own queries are
    # left out (hundreds a second).
    export IWR_TRACE_FILTER='!/^\[/ || (!/\{mesa/ && /wl_seat|wl_pointer|wl_keyboard#[0-9]+\.(enter|leave)|wl_output|zxdg_output|zwlr_layer_surface|set_input_region|global_remove/) {print; fflush()}'
    setsid bash -c 'WAYLAND_DEBUG=1 flatpak run --env=WAYLAND_DEBUG=1 com.lightningstudiosoft.iwannaread run --overlay-log "$0" --log "$1" 2>&1 </dev/null | awk "$IWR_TRACE_FILTER" >/tmp/iwr-run.log' "$log" "$plog" </dev/null >/dev/null 2>&1 &
  else
    setsid flatpak run com.lightningstudiosoft.iwannaread run --overlay-log "$log" --log "$plog" </dev/null >/tmp/iwr-run.log 2>&1 &
  fi
)
sleep 10
pid=$(pgrep -f "[l]ibexec/iwannaread run" | head -1)
echo "app pid $pid"
tr '\0' '\n' < "/proc/$pid/environ" | grep -E "^(XDG_SESSION_TYPE|XDG_CURRENT_DESKTOP|WAYLAND_DISPLAY)="
timeout 5 flatpak run --command=iwannaread com.lightningstudiosoft.iwannaread ctl status | python3 -c "import json,sys; s=json.load(sys.stdin); print(s['mode'], s['pointer_presses'], s['input_region'])"
