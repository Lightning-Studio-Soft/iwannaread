#!/usr/bin/env bash
# Spike S5: one geometry source on one running session. Run from the repo root
# inside `nix develop`, after `cargo build --release` in spikes/geometry and
# spikes/capture, with a session started by session-xw.sh.
#
#   spikes/geometry/scripts/run.sh <state-dir> <source>
#
# Sources:
#   negative        control: the probe 1 px off must FAIL the pixel check
#   fullscreen-wl   fullscreen Wayland game; window == output
#   fullscreen-x11  fullscreen X11 game (XWayland); window == output
#   xwayland        windowed X11 game; rectangle from X root coordinates (x11-geom)
#   ipc-wl          windowed Wayland game; rectangle from the compositor's IPC
#   ipc-x11         windowed X11 game; rectangle from the compositor's IPC
#   follow-wl       move the Wayland game, re-read IPC, check again ("Follow" mode)
#   follow-x11      move the X11 game, re-read X root coordinates, check again
#   locate          windowed Wayland game; rectangle from NCC image search
#
# Each run starts exactly one game, computes the dialogue-box rectangle from the
# source (window origin + the known offset 40,340), draws the probe outline
# there, screenshots the session and runs the pixel check. Writes
# docs/verification/phase0/geometry/<tag>.json plus <tag>-crop.png and
# <tag>-thumb.png.
set -uo pipefail
state=$(cd "${1:?state dir}" && pwd); src=${2:?source}
root=$(cd "$(dirname "$0")/../../.." && pwd)
B=$root/spikes/geometry/target/release
C=$root/spikes/capture/target/release
ev=$root/docs/verification/phase0/geometry
mkdir -p "$ev"
# shellcheck disable=SC1091
source "$state/env"
comp=$COMPOSITOR
log=$state/s5-$src; rm -rf "$log"; mkdir -p "$log"
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; wait 2>/dev/null; }
trap cleanup EXIT
if [ "$comp" = niri ]; then NIRI_SOCKET=$(ls "$XDG_RUNTIME_DIR"/niri.*.sock | head -n1); export NIRI_SOCKET; fi
niri_bin() { "$(nix build --no-link --print-out-paths nixpkgs#niri 2>/dev/null | grep -v -- -man$ | head -n1)/bin/niri" "$@"; }

wait_line() { # wait_line <file> <pattern> [seconds]
  for _ in $(seq $((${3:-10} * 10))); do grep -q "$2" "$1" 2>/dev/null && return 0; sleep 0.1; done; return 1
}
start_wl_game() {
  "$B/wl-game" "$@" >"$log/game.jsonl" 2>&1 &
  pids+=($!)
  wait_line "$log/game.jsonl" configure || { echo "game did not configure" >&2; exit 1; }
  sleep 1.5
}
start_x11_game() {
  [ -n "${IWR_XWAYLAND_DISPLAY:-}" ] || { echo "no XWayland in this session" >&2; exit 1; }
  # sway starts XWayland lazily and it exits with its last client; a window that
  # arrives while the restarted XWayland's window manager is still coming up is
  # never managed (seen twice). Hold one idle X connection open for the run.
  DISPLAY=$IWR_XWAYLAND_DISPLAY xdotool sleep 600 &
  pids+=($!)
  sleep 2
  DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-game" "$@" >"$log/game.jsonl" 2>&1 &
  pids+=($!)
  wait_line "$log/game.jsonl" "\"event\"" 30 || { echo "X11 game did not configure" >&2; exit 1; }  # sway starts XWayland lazily
  sleep 1.5
}
# Keep the pointer sprite off the probe outline in screenshots. (Hyprland's
# screencopy, which shot.sh uses, never contains the cursor.)
park_pointer() {
  if [ "$comp" = sway ]; then swaymsg -q "seat seat0 cursor set 1279 799"
  elif [ -n "${IWR_XVFB_DISPLAY:-}" ]; then DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 1279 799; fi
}
# Evidence file tag. Hyprland's files carry a "hyprland-" prefix, so run-all.sh's
# cleanup glob (0*) never deletes them; the others end in "-<compositor>".
tag() { if [ "$comp" = hyprland ]; then echo "hyprland-$1"; else echo "$1-$comp"; fi; }
dialog_at() { echo "$(($1 + 40)),$(($2 + 340)),720,120"; } # window origin -> dialogue rect

# probe_check <tag> <rect> <source-json> [note]
probe_check() {
  local tag=$1 rect=$2 srcjson=$3 note=${4:-}
  "$B/probe-overlay" --outline "$rect" >"$log/probe.log" 2>&1 &
  local p=$!
  wait_line "$log/probe.log" PROBE_READY 10 || echo "probe did not report ready" >&2
  park_pointer
  sleep 0.7
  "$root/scripts/nested/shot.sh" "$state" "$log/$tag.png"
  "$B/check-outline" --image "$log/$tag.png" --rect "$rect" \
    --crop "$ev/$tag-crop.png" --thumb "$ev/$tag-thumb.png" --zoom "$ev/$tag-zoom.png" >"$log/check.json"
  kill "$p"; wait "$p" 2>/dev/null
  jq -n --arg tag "$tag" --arg comp "$comp" --arg src "$src" --arg rect "$rect" --arg note "$note" \
    --argjson source "$srcjson" --slurpfile check "$log/check.json" \
    '{tag:$tag, compositor:$comp, source:$src, note:$note, geometry:$source, probe_rect:($rect|split(",")|map(tonumber)), check:$check[0], pass:$check[0].pass}' \
    | tee "$ev/$tag.json"
}

# ipc_geom <title>: the window's content rectangle from the compositor's IPC, as
# JSON with at least .x and .y (output-local == global here: one output at 0,0).
ipc_geom() {
  local title=$1 t0 ms tree node tiled fl k c cap
  case "$comp" in
  sway)
    t0=$(date +%s%N)
    tree=$(swaymsg -t get_tree)
    ms=$(( ($(date +%s%N) - t0) / 1000000 ))
    node=$(jq -c --arg t "$title" '[.. | objects | select(.name? == $t and (.window_rect? != null))][0]
      | {name, app_id, shell, type, rect, window_rect, deco_rect, x:(.rect.x + .window_rect.x), y:(.rect.y + .window_rect.y),
         w:.window_rect.width, h:.window_rect.height}' <<<"$tree")
    jq -c --argjson ms "$ms" '{source:"sway get_tree: rect + window_rect", query_ms:$ms} + .' <<<"$node"
    ;;
  niri)
    tiled=$(niri_bin msg --json windows | jq -c --arg t "$title" '.[] | select(.title == $t)')
    if [ "$(jq .is_floating <<<"$tiled")" = false ]; then
      echo "niri tiled window, IPC layout: $(jq -c .layout <<<"$tiled")" >&2
      niri_bin msg action toggle-window-floating >&2
      niri_bin msg action move-floating-window -x 130 -y 70 >&2
      sleep 1
    fi
    t0=$(date +%s%N)
    fl=$(niri_bin msg --json windows | jq -c --arg t "$title" '.[] | select(.title == $t)')
    ms=$(( ($(date +%s%N) - t0) / 1000000 ))
    jq -c --argjson tiled "$tiled" --argjson ms "$ms" '{source:"niri msg windows: tile_pos_in_workspace_view + window_offset_in_tile (floating only)",
        query_ms:$ms, first_seen_layout:$tiled.layout, layout:.layout,
        x:((.layout.tile_pos_in_workspace_view[0] + .layout.window_offset_in_tile[0])|floor),
        y:((.layout.tile_pos_in_workspace_view[1] + .layout.window_offset_in_tile[1])|floor)}' <<<"$fl"
    ;;
  kwin)
    k=$("$B/kwin-geom")
    jq -c --arg t "$title" '(.windows[] | select(.caption == $t)) as $w | {source:"KWin script via D-Bus: clientGeometry", round_trip_ms} + $w
        + {x:$w.client[0], y:$w.client[1]}' <<<"$k"
    ;;
  cosmic)
    c=$("$B/cosmic-geom" --app-id iwr-game | head -n1)
    # The geometry event includes the server-side title bar; the toplevel capture
    # is content only, so its height gives the title-bar height.
    cap=$("$C/toplevel-capture" --app-id iwr-game --frames 1 2>/dev/null)
    jq -c --argjson cap "$cap" '{source:"zcosmic_toplevel_handle_v1.geometry (includes SSD title bar) + content size from ext-image-copy-capture",
        event:., capture_size:[$cap.width, $cap.height], ssd_top:(.h - $cap.height), x:.x, y:(.y + .h - $cap.height)}' <<<"$c"
    ;;
  hyprland)
    # "at"/"size" are the window's goal rectangle, w->position/size(GEOMETRIC_GOAL)
    # (src/debug/HyprCtl.cpp). Hyprland draws its border outside it.
    t0=$(date +%s%N)
    cl=$(hyprctl clients -j)
    ms=$(( ($(date +%s%N) - t0) / 1000000 ))
    jq -c --arg t "$title" --argjson ms "$ms" '[.[] | select(.title == $t)][0]
      | {source:"hyprctl clients -j: at", query_ms:$ms, address, class, title, xwayland, floating, fullscreen, at, size,
         x:.at[0], y:.at[1], w:.size[0], h:.size[1]}' <<<"$cl"
    ;;
  *) echo "no IPC source for $comp" >&2; exit 2 ;;
  esac
}

# move_window <title> <geometry-json>: move the window by about (-90,-60) the way
# a user or script would on that compositor; sets $moved_by.
moved_by=""
move_window() {
  local title=$1 g=$2 x y
  x=$(jq .x <<<"$g"); y=$(jq .y <<<"$g")
  case "$comp" in
  sway)
    swaymsg "[title=\"^$title\$\"] floating enable, resize set 800 500, move position 150 120" >/dev/null
    moved_by="swaymsg floating enable, move position 150 120" ;;
  niri)
    niri_bin msg action move-floating-window -x 300 -y 200
    moved_by="niri msg action move-floating-window -x 300 -y 200" ;;
  kwin)
    "$B/kwin-geom" --move 150,120 >/dev/null
    moved_by="KWin script: frameGeometry = {x:150, y:120}" ;;
  cosmic)
    # Drag the server-side title bar with real pointer input on the Xvfb display.
    local tx=$((x + 100)) ty=$((y - 18))
    DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove $tx $ty mousedown 1
    for i in 1 2 3 4 5 6; do DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove $((tx - 15 * i)) $((ty - 10 * i)); sleep 0.05; done
    DISPLAY=$IWR_XVFB_DISPLAY xdotool mouseup 1 mousemove 1270 790
    moved_by="xdotool drag of the title bar by (-90,-60)" ;;
  hyprland)
    # With a Lua config, `hyprctl dispatch X` runs hl.dispatch(X).
    hyprctl dispatch "hl.dsp.window.move({ x = 150, y = 120, window = \"title:^$title\$\" })" >&2
    moved_by="hyprctl dispatch hl.dsp.window.move({ x = 150, y = 120 }) (floating window)" ;;
  esac
}

case "$src" in
negative)
  start_wl_game --fullscreen
  probe_check "$(tag 00-negative-control)" "$(dialog_at 1 0)" '{"source":"fullscreen, deliberately shifted 1 px right"}' \
    "control: the probe is 1 px right of the true box, so the check must fail"
  ;;
fullscreen-wl)
  start_wl_game --fullscreen
  cfg=$(grep configure "$log/game.jsonl" | tail -n1)
  fs=$(jq .fullscreen <<<"$cfg")
  probe_check "$(tag 01-fullscreen-wl)" "$(dialog_at 0 0)" "{\"source\":\"fullscreen: window == output at 0,0\",\"game_is_fullscreen\":$fs,\"game_configure\":$cfg}"
  ;;
fullscreen-x11)
  start_x11_game --fullscreen
  sleep 1
  g=$(DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-geom")
  fs=$(jq '.x == 0 and .y == 0 and .w == .root_w and .h == .root_h' <<<"$g")
  probe_check "$(tag 01-fullscreen-x11)" "$(dialog_at 0 0)" "{\"source\":\"fullscreen: window == output at 0,0\",\"game_is_fullscreen\":$fs,\"x11_geom\":$g}"
  ;;
xwayland)
  start_x11_game --pos 300,200
  g=$(DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-geom")
  echo "$g"
  probe_check "$(tag 02-xwayland)" "$(dialog_at "$(jq .x <<<"$g")" "$(jq .y <<<"$g")")" "$g"
  ;;
ipc-wl | ipc-x11 | follow-wl | follow-x11)
  kind=${src#*-}
  if [ "$kind" = wl ]; then start_wl_game; title=iwr-game; else start_x11_game --pos 300,200; title=iwr-game-x11; fi
  if [ "${src%%-*}" = ipc ]; then
    g=$(ipc_geom "$title")
    echo "$g"
    probe_check "$(tag "03-ipc-$kind")" "$(dialog_at "$(jq .x <<<"$g")" "$(jq .y <<<"$g")")" "$g"
  else
    # Follow: read the geometry, move the window with the compositor's own
    # means, read it again, and check the probe against the new position. The
    # Wayland game is located with IPC, the X11 game with X root coordinates.
    geo() { if [ "$kind" = wl ]; then ipc_geom "$title"; else DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-geom"; fi; }
    g1=$(geo)
    move_window "$title" "$g1"
    sleep 1
    g2=$(geo)
    echo "before: $g1"; echo "after: $g2"
    g=$(jq -c --argjson before "$g1" --arg how "$moved_by" '. + {before_move:{x:$before.x, y:$before.y}, moved_by:$how,
        window_moved:(.x != $before.x or .y != $before.y)}' <<<"$g2")
    probe_check "$(tag "05-follow-$kind")" "$(dialog_at "$(jq .x <<<"$g")" "$(jq .y <<<"$g")")" "$g"
  fi
  ;;
locate)
  if grep -q '^ext_foreign_toplevel_image_capture_source_manager_v1' "$root/docs/verification/phase0/capture/globals-$comp.txt" 2>/dev/null; then
    start_wl_game
    "$C/toplevel-capture" --app-id iwr-game --frames 1 --png "$log/window.png" >"$log/window-capture.json" 2>/dev/null
    how="window frame from ext-image-copy-capture (toplevel)"
  else
    start_wl_game --dump "$log/window.png"
    how="window frame = the game's own first buffer (stand-in for a portal window stream; no toplevel capture here)"
  fi
  "$root/scripts/nested/shot.sh" "$state" "$log/screen.png"
  loc=$("$B/locate" --screen "$log/screen.png" --window "$log/window.png" --repeat 15)
  g=$(jq -c --arg how "$how" '. + {window_frame:$how, monitor_frame:"scripts/nested/shot.sh screenshot"}' <<<"$loc")
  echo "$g"
  # Robustness: the same search with a solid magenta box over part of the window.
  "$B/probe-overlay" --fill 420,380,360,160 >"$log/fill.log" 2>&1 &
  fp=$!
  wait_line "$log/fill.log" PROBE_READY 10; sleep 0.7
  "$root/scripts/nested/shot.sh" "$state" "$log/screen-occluded.png"
  kill "$fp"; wait "$fp" 2>/dev/null
  occ=$("$B/locate" --screen "$log/screen-occluded.png" --window "$log/window.png" --repeat 5)
  g=$(jq -c --argjson occ "$occ" '. + {with_magenta_box_over_window:{x:$occ.x, y:$occ.y, ncc:$occ.ncc}}' <<<"$g")
  sleep 0.5
  probe_check "$(tag 04-locate)" "$(dialog_at "$(jq .x <<<"$g")" "$(jq .y <<<"$g")")" "$g"
  ;;
*) echo "unknown source $src" >&2; exit 2 ;;
esac
