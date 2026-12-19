#!/usr/bin/env bash
# Before-and-after screenshots of the sentence the Windows app work changed
# that Linux shows too, on X11 (Xvfb + openbox, nested, never the
# live desktop):
#
#   take.sh <tree> <display> <out-dir>
#
# <tree>: a checkout with target/release/{iwannaread,iwr-novel} and
# target/debug/examples/x11_hotkeys built (cargo build --release -p iwannaread
# -p iwr-minigames --bins; cargo build -p iwr-bus --example x11_hotkeys). Run
# it once with a checkout of main (before) and once with the branch (after),
# from this repo's root, on displays 160-169 (agent-notes/testing.md
# "Parallel jobs").
#
# held: x11_hotkeys holds Alt+Shift+A (toggle-arrange) first, then `run`
# with its hotkeys on; Settings, scrolled with the wheel to its Shortcuts
# section, says what happened to the held key (HELD_NOTCHES wheel steps).
#
# The other sentence, NotAWindow's (crates/bus/src/press.rs), is not shown
# on Linux: Settings learns only session_allows()'s reasons, and a refused
# press watch goes to the pipeline log, so it has no screenshot.
set -uo pipefail
tree=$(cd "${1:?tree}" && pwd); disp=${2:?display}; out=${3:?out dir}
root=$(cd "$(dirname "$0")/../../../../.." && pwd)
case $disp in 16[0-9]) ;; *) echo "use a display in 160-169" >&2; exit 2 ;; esac
rel=$tree/target/release
holder=$tree/target/debug/examples/x11_hotkeys
for b in "$rel/iwannaread" "$rel/iwr-novel" "$holder"; do
  [ -x "$b" ] || { echo "missing $b" >&2; exit 2; }
done
mkdir -p "$out"; out=$(cd "$out" && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
state=$root/.cache/sessions/app-windows-linux-$disp
rm -rf "$state"; mkdir -p "$state"
unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
pids=(); app=
finish() {
  [ -n "$app" ] && { "$rel/iwannaread" ctl quit >/dev/null 2>&1; sleep 1; kill "$app" 2>/dev/null; }
  local q; for q in "${pids[@]}"; do kill "$q" 2>/dev/null; done
  "$root/scripts/x11/session.sh" stop "$state"
}
trap finish EXIT
trap 'exit 1' TERM INT
"$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 96 || exit 2
# shellcheck source=/dev/null
source "$state/env"
case "$XDG_RUNTIME_DIR" in */iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
  3>"$state/bus" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus"); export DBUS_SESSION_BUS_ADDRESS
picom --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
pids+=($!)
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
export IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1 IWR_NO_SETUP=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
ctl() { "$rel/iwannaread" ctl "$@"; }
note() { echo "$*" | tee -a "$out/run.txt"; }
: >"$out/run.txt"
note "# $(git -C "$tree" rev-parse --short HEAD) on X11 :$disp, $(date -u +%FT%TZ), load $(cut -d' ' -f1-3 /proc/loadavg)"

"$rel/iwr-novel" --size 1120x700 --title iwr-game --log "$out/game.jsonl" >"$out/game.stderr" 2>&1 &
pids+=($!)
for _ in $(seq 100); do w=$(xdotool search --name '^iwr-game$' 2>/dev/null | head -n1); [ -n "$w" ] && break; sleep 0.2; done
xdotool windowmove "$w" 20 20; sleep 1

# Fresh settings for each part.
fresh() { rm -rf "$state/xdg"; mkdir -p "$state/xdg/config" "$state/xdg/data" "$state/xdg/cache"
  export XDG_CONFIG_HOME=$state/xdg/config XDG_DATA_HOME=$state/xdg/data XDG_CACHE_HOME=$state/xdg/cache; }
up() { for _ in $(seq 300); do ctl status >/dev/null 2>&1 && return 0; sleep 0.1; done; return 1; }
# Scroll the open sheet (mouse over it, wheel down) by $1 notches.
wheel() {
  local r; r=$(ctl status | jq -r '.status.settings_rect // .settings_rect | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)"' 2>/dev/null)
  [ -n "$r" ] || return 1
  # shellcheck disable=SC2086
  xdotool mousemove $r; sleep 0.2
  local i; for i in $(seq "$1"); do xdotool click 5; sleep 0.1; done
  sleep 0.8
}
quit() { ctl quit >/dev/null 2>&1; for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done; kill "$app" 2>/dev/null; app=; }

# Alt+Shift+A held by another program, then run with hotkeys on.
fresh
"$holder" 120 other=Alt+Shift+A >"$out/holder.txt" 2>&1 &
pids+=($!)
sleep 1
"$rel/iwannaread" run --window iwr-game --capture x11 --translator opus-mt --tm off \
  --log "$out/pipeline.jsonl" >"$out/app.stderr" 2>&1 &
app=$!
up || { note "FAIL the app did not answer"; exit 1; }
sleep 3
ctl settings >/dev/null; sleep 2
wheel "${HELD_NOTCHES:-0}"
import -window root "$out/held.png"
note "hotkeys: $(grep -i 'hotkey\|held' "$out/app.stderr" | head -n5 | tr '\n' ' ')"
quit
note "done"
