#!/usr/bin/env bash
# X11 hotkeys (iwr-bus X11Hotkeys, XGrabKey) on a nested Xvfb, driven with
# xdotool. From the repo root:
#
#   nix develop -c scripts/e2e/x11-hotkeys.sh [display-number=286] [out=docs/verification/phase2/x11-hotkeys]
#
# Never the live display: every client gets DISPLAY=:<number> explicitly.
# Steps, each asserted (output: <out>/xdotool-run.txt):
#   1. holder grabs Alt+Shift+T and F7; xdotool types both: each fires once.
#   2. Ctrl+F7 and Alt+T (not grabbed) fire nothing.
#   3. a second client asking for F7 (held) and F9 (free) while the holder
#      runs gets F9 and a keyless F7 with a "held:" line, not an error.
#   4. after the holder exits, F7 is granted.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:-286}
out=${2:-docs/verification/phase2/x11-hotkeys}
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo" || exit 1
# The display number must parse and must not be 0 (:0, :0.0, 00, ...).
case $num in ''|*[!0-9]*) echo "not a display number: $num" >&2; exit 1 ;; esac
[ $((10#$num)) -eq 0 ] && { echo "refusing the live display" >&2; exit 1; }
# shellcheck source=/dev/null
source "$repo/scripts/rt.sh"
XDG_RUNTIME_DIR=$(iwr_rt_dir "$num") || exit 1
export XDG_RUNTIME_DIR
mkdir -p "$XDG_RUNTIME_DIR" "$out"
log="$out/xdotool-run.txt"
: >"$log"
say() { echo "$*" | tee -a "$log"; }
fail=0
check() { # check <description> <condition-exit-status>
  if [ "$2" = 0 ]; then say "PASS $1"; else say "FAIL $1"; fail=1; fi
}

cargo build -p iwr-bus --example x11_hotkeys 2>&1 | tail -1
bin=target/debug/examples/x11_hotkeys

Xvfb ":$num" -screen 0 800x600x24 -nolisten tcp -noreset >"$XDG_RUNTIME_DIR/xvfb.log" 2>&1 &
xvfb=$!
trap 'kill $xvfb 2>/dev/null; wait $xvfb 2>/dev/null' EXIT
for _ in $(seq 100); do
  xwininfo -display ":$num" -root >/dev/null 2>&1 && break
  sleep 0.1
done
say "# Xvfb :$num, pid $xvfb; $(date -u +%FT%TZ); load $(cut -d' ' -f1-3 /proc/loadavg)"

say "## 1-2. holder, 8 s"
DISPLAY=":$num" "$bin" 8 toggle-arrange=Alt+Shift+T snapshot=F7 >"$XDG_RUNTIME_DIR/holder.txt" 2>&1 &
holder=$!
sleep 1
DISPLAY=":$num" xdotool key alt+shift+t
sleep 0.3
DISPLAY=":$num" xdotool key F7
sleep 0.3
DISPLAY=":$num" xdotool key ctrl+F7
DISPLAY=":$num" xdotool key alt+t
sleep 0.3

say "## 3. a second client asks for a held key"
DISPLAY=":$num" "$bin" 1 other=F7 free=F9 >"$XDG_RUNTIME_DIR/second.txt" 2>&1
second_status=$?
cat "$XDG_RUNTIME_DIR/second.txt" | tee -a "$log"
wait $holder
say "## holder output"
cat "$XDG_RUNTIME_DIR/holder.txt" | tee -a "$log"

say "## 4. after the holder exited"
DISPLAY=":$num" "$bin" 1 other=F7 >"$XDG_RUNTIME_DIR/after.txt" 2>&1
after_status=$?
cat "$XDG_RUNTIME_DIR/after.txt" | tee -a "$log"

say "## checks"
check "toggle-arrange fired once for Alt+Shift+T" "$([ "$(grep -c 'fired: toggle-arrange' "$XDG_RUNTIME_DIR/holder.txt")" = 1 ]; echo $?)"
check "snapshot fired once for F7 (and not for Ctrl+F7)" "$([ "$(grep -c 'fired: snapshot' "$XDG_RUNTIME_DIR/holder.txt")" = 1 ]; echo $?)"
check "nothing else fired (Alt+T)" "$([ "$(grep -c '^fired:' "$XDG_RUNTIME_DIR/holder.txt")" = 2 ]; echo $?)"
check "the held key comes back keyless with a reason, the free one is granted, exit 0" "$([ "$second_status" = 0 ] && grep -q '("other", "")' "$XDG_RUNTIME_DIR/second.txt" && grep -q '("free", "F9")' "$XDG_RUNTIME_DIR/second.txt" && grep -q '^held: F7 (for other) is held' "$XDG_RUNTIME_DIR/second.txt"; echo $?)"
check "the held key is free once the holder exits" "$([ "$after_status" = 0 ]; echo $?)"
exit $fail
