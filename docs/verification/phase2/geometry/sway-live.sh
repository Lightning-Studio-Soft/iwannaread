#!/usr/bin/env bash
# Window geometry live on nested headless sway (docs/phase2/geometry.md).
# One session, one game window, a sequence of phases: windowed, fullscreen
# and windowed at desktop resolution at scale 1 and at scale 2, then a
# second output plugged in at run time (scale 1 next to the scale-2 one),
# the game on it windowed and fullscreen, the output unplugged, and an X11
# game at scale 2. A HiDPI client (foot) at scale 2 shows the frame size
# sway's toplevel capture gives: logical, even for a 2x buffer. Needs foot.
# For each phase:
#   - the window's real rectangle twice over: sway's get_tree, and where the
#     captured frame sits in a grim screenshot of its output (NCC, pixels);
#   - Frame::geometry from a fresh `iwr-capture-probe window` session
#     (setup waits for the geometry thread's first answer);
# and one long capture session across all phases logs every frame's
# geometry, to show it follow moves, scale changes and hotplug.
#
# Run from the repo root inside `nix develop`, after
#   cargo build -p iwr-capture-probe -p iwr-stimulus
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml --bin x11-game
#
#   bash docs/verification/phase2/geometry/sway-live.sh <display> <out-dir>
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
bin=$root/target/debug
x11game=$root/spikes/geometry/target/release/x11-game
mkdir -p "$out"; out=$(cd "$out" && pwd)
state=$root/.cache/sessions/geometry-live-sway-$disp
rm -rf "$state"
"$root/spikes/geometry/scripts/session-xw.sh" sway "$disp" "$state" >"$out/session-start.log" 2>&1 \
  || { cat "$out/session-start.log"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
[ "${IWR_XWAYLAND_DISPLAY:-:0}" = :0 ] && IWR_XWAYLAND_DISPLAY=""
export DISPLAY=${IWR_XWAYLAND_DISPLAY:-}
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$root/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1; }
trap cleanup EXIT
cat /proc/loadavg >"$out/loadavg-start.txt"
swaymsg -t get_version >"$out/sway-version.json"
# Let a floating window be as large as its output (a game windowed at desktop
# resolution): sway caps floating windows below that by default.
swaymsg -q "floating_maximum_size -1 x -1"

title="iwr geometry game"
sel="[title=\"^$title\$\"]"
"$bin/iwr-stimulus" --title "$title" --size 800x500 --animate-fps 5 >"$out/game.jsonl" 2>"$out/game.stderr" &
pids+=($!)
for _ in $(seq 100); do swaymsg -t get_tree | grep -q "\"$title\"" && break; sleep 0.1; done
swaymsg -q "$sel floating enable"
sleep 1

# One long capture session across every phase.
"$bin/iwr-capture-probe" window --title "$title" --duration 180 --idle-ms 200 \
  --log "$out/long.jsonl" >"$out/long-summary.json" 2>"$out/long.stderr" &
long=$!
sleep 2

node() { swaymsg -t get_tree | jq --arg t "$1" '[recurse(.nodes[]?, .floating_nodes[]?) | select(.name == $t)][0]'; }
# content <title>: the window's content rectangle, global logical, per sway.
content() { node "$1" | jq -c '[.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height]'; }
# size_content <title> <w> <h>: resize until the content (not the container) is w x h.
size_content() {
  swaymsg -q "[title=\"^$1\$\"] resize set $2 $3"; sleep 0.4
  local c dw dh; c=$(content "$1")
  dw=$(( $2 - $(jq '.[2]' <<<"$c") )); dh=$(( $3 - $(jq '.[3]' <<<"$c") ))
  if [ "$dw" != 0 ] || [ "$dh" != 0 ]; then
    swaymsg -q "[title=\"^$1\$\"] resize set $(( $2 + dw )) $(( $3 + dh ))"; sleep 0.4
  fi
}
output_of() { swaymsg -t get_tree | jq -r --arg t "$1" '[recurse(.nodes[]?, .floating_nodes[]?) | select(.type == "output") | select([recurse(.nodes[]?, .floating_nodes[]?) | .name] | index($t))][0].name'; }

n=0
# sample <tag> <title>: the evidence for one phase.
sample() {
  local tag=$1 t=$2 nn; n=$((n + 1)); nn=$(printf '%02d' "$n")
  sleep 1.5
  local o; o=$(output_of "$t")
  grim -o "$o" "$out/$nn-$tag-screen.png"
  node "$t" >"$out/$nn-$tag-node.json"
  swaymsg -t get_outputs | jq -c '[.[] | {name, rect, scale, mode: .current_mode}]' >"$out/$nn-$tag-outputs.json"
  "$bin/iwr-capture-probe" window --title "$t" --frames 4 --idle-ms 100 --png-last "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-probe.json" 2>"$out/$nn-$tag-probe.stderr"
  "$bin/iwr-capture-probe" locate --screen "$out/$nn-$tag-screen.png" --window "$out/$nn-$tag-frame.png" \
    >"$out/$nn-$tag-locate.json" 2>/dev/null
  jq -n --arg tag "$tag" --arg output "$o" --argjson sway "$(content "$t")" --argjson long "$([ "$t" = "$title" ] && echo true || echo false)" \
    --slurpfile node "$out/$nn-$tag-node.json" --slurpfile outs "$out/$nn-$tag-outputs.json" \
    --slurpfile probe "$out/$nn-$tag-probe.json" --slurpfile loc "$out/$nn-$tag-locate.json" \
    --arg load "$(cat /proc/loadavg)" '
    ($outs[0][] | select(.name == $output)) as $o
    | ($probe[0].geometry_last // {}) as $g
    | {n: '"$n"', tag: $tag, long: $long, output: $output, output_rect: $o.rect, output_scale: $o.scale,
       sway_content: $sway, sway_fullscreen: ($node[0].fullscreen_mode > 0),
       frame_size: $probe[0].size_first,
       ncc: ($loc[0] // null),
       ncc_logical: (if $loc[0].x == null then null else
         [$o.rect.x + ($loc[0].x / $o.scale), $o.rect.y + ($loc[0].y / $o.scale)] end),
       geometry: $g, loadavg: $load}' >"$out/$nn-$tag.phase.json"
  echo "$nn $tag: sway $(content "$t") geometry $(jq -c '.geometry | [.content, .scale, .provider, .output, .fullscreen]' "$out/$nn-$tag.phase.json")"
}

T=$title
# desk <w> <h> <tag>: a second game that maps floating at the output's own
# size, moved to 0,0 so its content sits under the title bar: a game windowed
# at desktop resolution (its frame has the output's size, it is not
# fullscreen). Not in the long session, which follows the first game.
D="iwr desktop-size game"
swaymsg -q "for_window [title=\"^$D\$\"] floating enable"
desk() {
  "$bin/iwr-stimulus" --title "$D" --size "$1x$2" --animate-fps 5 >/dev/null 2>&1 &
  local p=$!
  for _ in $(seq 100); do swaymsg -t get_tree | grep -q "\"$D\"" && break; sleep 0.1; done
  sleep 1.5; swaymsg -q "[title=\"^$D\$\"] move absolute position 0 0"
  sample "$3" "$D"; kill "$p"; sleep 1
}
# ---- one output, scale 1 ----
size_content "$T" 800 500; swaymsg -q "$sel move absolute position 100 80"; sample s1-windowed "$T"
swaymsg -q "$sel fullscreen enable"; sample s1-fullscreen "$T"
swaymsg -q "$sel fullscreen disable"; desk 1280 800 s1-desktop-size-windowed
# ---- one output, scale 2 ----
swaymsg -q "output HEADLESS-1 scale 2"; sleep 1
size_content "$T" 400 250; swaymsg -q "$sel move absolute position 50 40"; sample s2-windowed "$T"
swaymsg -q "$sel fullscreen enable"; sample s2-fullscreen "$T"
swaymsg -q "$sel fullscreen disable"; desk 640 400 s2-desktop-size-windowed
# ---- a HiDPI client at scale 2 (foot renders at the output's scale) ----
# Frames in buffer pixels: scale 2 windowed, fullscreen, and windowed at
# desktop resolution (frame 1280x800 = the output's mode, under a title bar).
F="iwr hidpi game"
swaymsg -q "for_window [title=\"^$F\$\"] floating enable"
foot --title "$F" -o resize-by-cells=no sleep 300 >"$out/foot.log" 2>&1 &
fp=$!; pids+=($fp)
for _ in $(seq 100); do swaymsg -t get_tree | grep -q "\"$F\"" && break; sleep 0.1; done
sleep 1
size_content "$F" 400 250; swaymsg -q "[title=\"^$F\$\"] move absolute position 50 40"; sample s2-hidpi-windowed "$F"
swaymsg -q "[title=\"^$F\$\"] fullscreen enable"; sample s2-hidpi-fullscreen "$F"
swaymsg -q "[title=\"^$F\$\"] fullscreen disable"; size_content "$F" 640 400
swaymsg -q "[title=\"^$F\$\"] move absolute position 0 0"; sample s2-hidpi-desktop-size-windowed "$F"
kill "$fp"; sleep 1
# ---- a second output plugged in: scale 1 next to the scale-2 one ----
before=$(swaymsg -t get_outputs | jq -r '.[].name' | sort)
swaymsg -q "create_output"; sleep 1
new=$(comm -13 <(echo "$before") <(swaymsg -t get_outputs | jq -r '.[].name' | sort) | head -n1)
echo "plugged in: $new" | tee "$out/hotplug.txt"
swaymsg -q "output $new resolution 1920x1080 position 640 0 scale 1 bg #3a3f4b solid_color"; sleep 1
swaymsg -q "$sel move container to output $new"; size_content "$T" 800 500
swaymsg -q "$sel move absolute position 840 150"; sample two-windowed-on-scale1 "$T"
swaymsg -q "$sel fullscreen enable"; sample two-fullscreen-on-scale1 "$T"
swaymsg -q "$sel fullscreen disable"; sleep 0.5
# Across the two outputs: 300 px on the scale-2 one, 500 on the scale-1 one.
size_content "$T" 800 300; swaymsg -q "$sel move absolute position 340 60"; sample two-across-outputs "$T"
swaymsg -q "$sel move container to output HEADLESS-1"; sleep 0.5
swaymsg -q "$sel move absolute position 60 50"; size_content "$T" 400 250; sample two-windowed-on-scale2 "$T"
# ---- the second output unplugged ----
swaymsg -q "$sel move container to output $new"; sleep 0.5
swaymsg -q "output $new unplug"; sleep 1
echo "unplugged: $new" | tee -a "$out/hotplug.txt"
swaymsg -t get_outputs | jq -c '[.[].name]' | tee -a "$out/hotplug.txt"
swaymsg -q "$sel move absolute position 120 90"; sample unplugged-windowed-on-scale2 "$T"

# ---- an X11 game at scale 2 (sway scales X11 apps) ----
if [ -n "$DISPLAY" ] && [ -x "$x11game" ]; then
  xdotool sleep 300 & pids+=($!); sleep 2   # sway starts XWayland lazily
  "$x11game" --name "iwr-game-x11" --size 400x250 --pos 80,60 >"$out/x11-game.jsonl" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do swaymsg -t get_tree | grep -q '"iwr-game-x11"' && break; sleep 0.1; done
  X='iwr-game-x11'
  swaymsg -q "[title=\"^$X\$\"] floating enable"; size_content "$X" 400 250
  swaymsg -q "[title=\"^$X\$\"] move absolute position 80 60"; sample x11-s2-windowed "$X"
  "$bin/iwr-capture-probe" geometry --title "$X" --provider xwayland >"$out/x11-xwayland-alone.json" 2>&1
  "$bin/iwr-capture-probe" geometry --title "$X" >"$out/x11-chain.json" 2>&1
  swaymsg -q "[title=\"^$X\$\"] fullscreen enable"; sample x11-s2-fullscreen "$X"
  "$bin/iwr-capture-probe" geometry --title "$X" --provider xwayland >"$out/x11-xwayland-alone-fullscreen.json" 2>&1
else
  echo "no XWayland or x11-game: X11 phases skipped" | tee "$out/x11-skipped.txt"
fi

echo "waiting for the long session"; wait "$long"
cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
echo done
