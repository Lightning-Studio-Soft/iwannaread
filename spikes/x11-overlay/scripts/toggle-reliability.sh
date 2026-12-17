#!/usr/bin/env bash
# How reliably does a running overlay switch between click-through and
# interactive on GNOME? Runs N cycles per strategy on an isolated session:
#   interactive -> click the panel (the overlay must get it, the game must not)
#   click-through -> click the panel (the game must get it, the overlay must not)
# Strategies (x11-overlay IWR_TOGGLE_STRATEGY):
#   shape  change the XShape input region of the mapped window
#   remap  withdraw, wait for WM_STATE Withdrawn, set shape + EWMH state, map
# Run inside `nix develop .#gnome` after building the spike:
#   spikes/x11-overlay/scripts/toggle-reliability.sh <display> <out.csv> [cycles]
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
disp=${1:?display}; csv=${2:?out.csv}; cycles=${3:-10}
G=$repo/scripts/gnome; SPIKE=$repo/spikes/x11-overlay
OV=$repo/.cache/target/x11-overlay/debug/x11-overlay
FONT=$repo/.cache/fonts/nix-noto-cjk-sans/share/fonts/opentype/noto-cjk/NotoSansCJK-VF.otf.ttc
state=$repo/.cache/sessions/toggle-$disp
"$G/session.sh" start "$disp" "$state" >/dev/null
trap '"$G/session.sh" stop "$state"' EXIT
# shellcheck disable=SC1091
source "$state/env"
W=$state/work; rm -rf "$W"; mkdir -p "$W"
foot --fullscreen --app-id=iwr-game --title=iwr-game "$SPIKE/scripts/fake-game.sh" "$W/game.log" >/dev/null 2>&1 &
for _ in $(seq 1 100); do [ -e "$W/game.log" ] && break; sleep 0.1; done
sleep 1
presses() { "$SPIKE/scripts/decode-game-log.sh" "$W/game.log" | grep -c '^button-press' || true; }
opresses() { grep -c '"button-press"' "$1" || true; }
echo "strategy,cycle,interactive_overlay_got_click,interactive_game_got_click,clickthrough_game_got_click,clickthrough_overlay_got_click" >"$csv"
for strategy in shape remap; do
  log=$W/overlay-$strategy.log
  IWR_TOGGLE_STRATEGY=$strategy "$OV" run --font "$FONT" --mode click-through --x 580 --y 824 >"$log" 2>&1 &
  pid=$!
  for _ in $(seq 1 100); do grep -q '"event":"expose"' "$log" && break; sleep 0.1; done
  sleep 0.5
  ok=0
  for c in $(seq 1 "$cycles"); do
    "$OV" set-mode interactive >/dev/null; sleep 0.5
    g0=$(presses); o0=$(opresses "$log")
    "$G/input.sh" "$state" move 200 300 >/dev/null
    "$G/input.sh" "$state" click 960 922 >/dev/null; sleep 0.4
    ig=$(( $(presses) - g0 )); io=$(( $(opresses "$log") - o0 ))
    "$OV" set-mode click-through >/dev/null; sleep 0.5
    g1=$(presses); o1=$(opresses "$log")
    "$G/input.sh" "$state" move 200 300 >/dev/null
    "$G/input.sh" "$state" click 960 922 >/dev/null; sleep 0.4
    cg=$(( $(presses) - g1 )); co=$(( $(opresses "$log") - o1 ))
    echo "$strategy,$c,$io,$ig,$cg,$co" >>"$csv"
    if [ "$io" = 1 ] && [ "$ig" = 0 ] && [ "$cg" = 1 ] && [ "$co" = 0 ]; then ok=$((ok + 1)); fi
  done
  echo "$strategy: $ok/$cycles cycles fully correct"
  kill "$pid"; wait "$pid" 2>/dev/null || true; sleep 0.5
done
