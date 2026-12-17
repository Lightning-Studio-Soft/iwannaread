#!/usr/bin/env bash
# Event-driven geometry on nested headless sway (docs/phase2/geometry.md
# "Live: a move is seen at once"). Two capture sessions run with the
# geometry cadence set to 5 s (--geometry-interval-ms 5000), so only an
# event can explain an update sooner:
#   - an X11 game moved with `move absolute position` (sway sends no IPC
#     event for that, XWayland sends ConfigureNotify);
#   - a tiled Wayland game swapped with its tiled neighbour by `move left|right`
#     (sway's window "move" event; sway sends none for a floating window's
#     `move <direction>`), then made floating and moved with `move absolute
#     position` (no event at all: the control, seen only at the 5 s cadence).
# Each move's wall time ($EPOCHREALTIME, before swaymsg) goes in moves.jsonl
# with sway's rectangle after it; events-checked.json gives, per move, the
# first frame carrying that rectangle and how long after the move it came.
#
#   bash docs/verification/phase2/geometry/sway-events-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
x11game=$root/spikes/geometry/target/release/x11-game
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-events-sway-$disp
rm -rf "$state"
"$root/spikes/geometry/scripts/session-xw.sh" sway "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "${IWR_XWAYLAND_DISPLAY:-}" in ""|:0) echo "no XWayland" >&2; exit 1 ;; esac
export DISPLAY=$IWR_XWAYLAND_DISPLAY
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
# shellcheck disable=SC1091
source "$root/docs/verification/phase2/geometry/sway-lib.sh"
cat /proc/loadavg >"$out/loadavg-start.txt"
swaymsg -q "floating_maximum_size -1 x -1"
xwayland_ready || { echo "XWayland's window manager never came up"; exit 1; }

X=iwr-game-x11; T="iwr events game"
O="iwr events neighbour"
swaymsg -q "for_window [title=\"^$X\$\"] floating enable"
"$x11game" --name "$X" --size 400x300 --pos 700,60 >"$out/x11-game.jsonl" 2>&1 & pids+=($!)
"$bin/iwr-stimulus" --title "$T" --size 400x300 --animate-fps 5 >"$out/game.jsonl" 2>"$out/game.stderr" & pids+=($!)
"$bin/iwr-stimulus" --title "$O" --size 400x300 >/dev/null 2>&1 & pids+=($!)
wait_window "$X" && wait_window "$T" && wait_window "$O" || { echo "a game never mapped"; exit 1; }
sleep 1
swaymsg -q "[title=\"^$X\$\"] move absolute position 700 60"
sleep 1
for w in x11:"$X" wayland:"$T"; do
  "$bin/iwr-capture-probe" window --title "${w#*:}" --duration 60 --max-fps 100 --idle-ms 10 \
    --geometry-interval-ms 5000 --log "$out/${w%%:*}.jsonl" >"$out/${w%%:*}-summary.json" 2>"$out/${w%%:*}.stderr" &
  pids+=($!); eval "probe_${w%%:*}=\$!"
done
sleep 3
: >"$out/moves.jsonl"
# move <kind> <session> <title> <command...>: one move, timed.
move() {
  local kind=$1 session=$2 t=$3; shift 3
  local before; before=$(content "$t")
  local t0=$EPOCHREALTIME
  swaymsg -q "[title=\"^$t\$\"] $*"
  sleep "${settle:-1.5}"
  jq -nc --arg kind "$kind" --arg session "$session" --arg cmd "$*" --argjson t0 "${t0/./}" \
    --argjson before "$before" --argjson sway "$(content "$t")" --arg load "$(cat /proc/loadavg)" \
    '{kind: $kind, session: $session, cmd: $cmd, t_ms: ($t0 / 1000), before: $before, sway_content: $sway, loadavg: $load}' >>"$out/moves.jsonl"
}
for x in 600 500 650 450 700 550; do move configure-notify x11 "$X" move absolute position "$x" 60; done
# Untimed: T leftmost first, whichever order the two mapped in.
swaymsg -q "[title=\"^$T\$\"] move left"; sleep 6
for d in right left right left right left; do move sway-window-event wayland "$T" move "$d"; done
# The control: floating, then moved without any event (frame size changes
# with `floating enable`, so let the session settle on it first).
swaymsg -q "[title=\"^$T\$\"] floating enable"; sleep 1; size_content "$T" 400 300; sleep 6
settle=6.5 move none-control wayland "$T" move absolute position 300 420
wait "$probe_x11" "$probe_wayland"
cat /proc/loadavg >"$out/loadavg-end.txt"

# Per move: the first frame of its session, at or after the move, whose
# geometry has sway's new rectangle.
jq -n --slurpfile moves <(jq -s . "$out/moves.jsonl") --slurpfile x11 <(jq -s . "$out/x11.jsonl") \
  --slurpfile wayland <(jq -s . "$out/wayland.jsonl") '
  def near(a; b): ((a - b) | fabs) < 0.51;
  def rect_eq($a; $b): $a != null and ([range(0; 4)] | all(near($a[.]; $b[.])));
  {x11: $x11[0], wayland: $wayland[0]} as $logs
  | [ $moves[0][] as $m
      | ($logs[$m.session] | map(select(.wall_ms >= $m.t_ms and rect_eq(.geometry.content; $m.sway_content))) | first) as $r
      | ($logs[$m.session] | map(select(.wall_ms >= $m.t_ms)) | first) as $next
      | {kind: $m.kind, cmd: $m.cmd, before: $m.before, sway_content: $m.sway_content,
         moved: ($m.before != $m.sway_content),
         seen_ms: (if $r then (($r.wall_ms - $m.t_ms) * 10 | round) / 10 else null end),
         measured_after_ms: (if $r then (($r.geometry.measured_wall_ms - $m.t_ms) * 10 | round) / 10 else null end),
         frame: (if $r then {seq: $r.seq, provider: $r.geometry.provider, age_ms: $r.geometry.age_ms} else null end),
         frame_gap_ms: (if $next then (($next.wall_ms - $m.t_ms) * 10 | round) / 10 else null end),
         loadavg: $m.loadavg} ]
  | {moves: ., all_moved: (map(.moved) | all), by_kind: (group_by(.kind) | map({kind: .[0].kind, n: length,
       seen_ms: map(.seen_ms), max_seen_ms: (map(.seen_ms) | if any(. == null) then null else max end)}))}' \
  >"$out/events-checked.json"
jq -c '.by_kind[]' "$out/events-checked.json"
echo done
