# Shared helpers for the end-to-end scripts. Source it after setting
# `comp`, `disp` and `out`, then call `e2e_start`; finish with `e2e_finish`.
# shellcheck shell=bash

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
bin=$root/target/debug
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/e2e-$(basename "$0" .sh)-$comp-$disp
rm -rf "$state"

fail=0
results=()
check() { # check <name> <condition-command...>
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}

e2e_cleanup() { "$root/scripts/nested/session.sh" stop "$state"; }

# e2e_start [pointer-extent-width pointer-extent-height]
# Starts the isolated compositor and the input path. The extent is the whole
# output layout (the virtual pointer maps absolute motion onto it).
e2e_start() {
  "$root/scripts/nested/session.sh" start "$comp" "$disp" "$state" || exit 1
  # shellcheck disable=SC1091
  source "$state/env"
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  trap e2e_cleanup EXIT
  # Input: Xvfb-nested compositors get real X input through xdotool. Headless
  # sway has no input devices, so it gets one persistent virtual pointer and
  # keyboard (tools/wl-input); per-call tools like wtype lose the first event.
  # Nested Hyprland gets the same, connected to Hyprland itself (not its host).
  # KWin ignores X input forwarded into its nested window, so it is driven
  # through org_kde_kwin_fake_input, which KWin grants only to executables
  # whose .desktop file asks for it.
  use_wl_input=0
  if [ -z "$IWR_XVFB_DISPLAY" ] || [ "$comp" = kwin ]; then use_wl_input=1; fi
  if [ "$use_wl_input" = 1 ]; then
    fifo=$state/input.fifo; rm -f "$fifo"; mkfifo "$fifo"
    "$bin/iwr-wl-input" "${1:-1280}" "${2:-800}" <"$fifo" >"$out/wl-input.log" 2>&1 &
    exec 3>"$fifo"
    sleep 0.5
  fi
}

vin() { echo "$*" >&3; }
move() { # move X Y
  if [ "$use_wl_input" = 1 ]; then vin move "$1" "$2"
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool mousemove "$1" "$2"; fi
  sleep 0.15
}
down() { if [ "$use_wl_input" = 1 ]; then vin down
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool mousedown 1; fi; sleep 0.15; }
up() { if [ "$use_wl_input" = 1 ]; then vin up
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool mouseup 1; fi; sleep 0.15; }
# Nudge first: moving to the current position generates no motion, and a
# compositor only re-picks the surface under the pointer (wl_pointer.enter) on
# motion, e.g. after the overlay changes its input region.
nudge() { move $(($1 + 3)) $(($2 + 3)); move "$1" "$2"; }
click() { nudge "$1" "$2"; down; up; }
rclick() { # rclick X Y: right button
  nudge "$1" "$2"
  if [ "$use_wl_input" = 1 ]; then vin rclick
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool click 3; fi
  sleep 0.2
}
drag() { # drag X0 Y0 X1 Y1 [steps]: press, move in steps, release
  local x0=$1 y0=$2 x1=$3 y1=$4 n=${5:-6} i
  nudge "$x0" "$y0"; down
  for i in $(seq 1 "$n"); do move $((x0 + (x1 - x0) * i / n)) $((y0 + (y1 - y0) * i / n)); done
  up
}
type_keys() { # type_keys abc
  if [ "$use_wl_input" = 1 ]; then vin type "$1"
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool type --delay 60 "$1"; fi
  sleep 0.4
}
shot() { "$root/scripts/nested/shot.sh" "$state" "$out/$1"; }
ctl() { "$bin/iwannaread" ctl "$@"; }
status() { ctl status | tee -a "$out/status.jsonl"; }
count() { grep -c "\"event\":\"$2\"" "$1" 2>/dev/null || true; }
luma() { # luma <png> <x> <y>  -> 0..255
  magick "$1" -format "%[fx:int(255*(0.299*p{$2,$3}.r+0.587*p{$2,$3}.g+0.114*p{$2,$3}.b))]" info:
}
near() { # near A B TOL: |A - B| <= TOL (floats)
  awk "BEGIN{d=$1-($2); if (d<0) d=-d; exit !(d <= $3)}"
}
ge() { awk "BEGIN{exit !($1 >= $2)}"; } # ge A B: A >= B (floats)
wait_for_event() { # wait_for_event <log> <event> [tenths]
  local i
  for i in $(seq "${3:-50}"); do grep -q "\"event\":\"$2\"" "$1" 2>/dev/null && return 0; sleep 0.1; done
  return 1
}

# e2e_finish [extra-json-fields]: write results.json and exit with the verdict.
e2e_finish() {
  ctl quit >/dev/null 2>&1
  sleep 0.5
  {
    echo "{\"compositor\":\"$comp\"${1:+,$1},\"checks\":["
    (IFS=,; echo "${results[*]}")
    echo "]}"
  } | jq . >"$out/results.json"
  echo "results: $out/results.json (fail=$fail)"
  exit $fail
}
press_escape() { # to whatever has keyboard focus
  if [ "$use_wl_input" = 1 ]; then vin key 1  # evdev KEY_ESC
  else DISPLAY="$IWR_XVFB_DISPLAY" xdotool key Escape; fi
  sleep 0.4
}
refused() { ! "$@" >/dev/null 2>&1; } # refused <cmd...>: the command fails
