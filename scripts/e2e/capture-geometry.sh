#!/usr/bin/env bash
# iwr-capture geometry providers on one compositor, checked to the pixel with
# the S5 method (docs/spikes/S5-wayland-window-geometry.md): the test game
# draws a dialogue box with a 2 px yellow border at window offset (40, 340),
# 720x120; the probe overlay draws a 2 px magenta outline where the provider
# says that box is; check-outline passes only if every ring pixel is magenta
# and no yellow pixel is visible (a 1 px error leaves a yellow line).
#
# Run from the repo root inside `nix develop`, after
#   cargo build --workspace
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml
#
#   scripts/e2e/capture-geometry.sh <cosmic|sway|kwin|niri|hyprland> <display> <out-dir>
#
# The geometry source is always iwr-capture (`iwr-capture-probe geometry`);
# the spike only supplies the games, the probe overlay and the pixel check.
# Each test also compares the content origin with the position the
# compositor was told to use ("known position"), where one is defined.
# Writes <out>/geometry-<comp>-* and <out>/geometry-<comp>-results.json.
set -uo pipefail
comp=${1:?compositor}; disp=${2:?display}; out=${3:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
B=$root/spikes/geometry/target/release
bin=$root/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=geometry-$comp
state=$root/.cache/sessions/geometry-$comp-$disp
rm -rf "$state"; rm -f "$out/$P"-*
if [ "$comp" = hyprland ]; then
  IWR_HYPR_XWAYLAND=1 "$root/scripts/nested/session.sh" start hyprland "$disp" "$state" >"$state.start.log" 2>&1 || { cat "$state.start.log"; exit 1; }
  # Float the games so they keep 800x500 and can be moved (as S5 did).
  echo 'hl.window_rule({ name = "iwr-float-game", match = { class = "^iwr-game$" }, float = true })' >>"$state/hyprland.lua"
  (source "$state/env" && hyprctl reload >/dev/null)
else
  "$root/spikes/geometry/scripts/session-xw.sh" "$comp" "$disp" "$state" >"$state.start.log" 2>&1 || { cat "$state.start.log"; exit 1; }
fi
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in */iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
[ "${IWR_XWAYLAND_DISPLAY:-:0}" = :0 ] && IWR_XWAYLAND_DISPLAY=""
log=$state/geo; mkdir -p "$log"
pids=()
kill_games() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; pids=(); sleep 0.5; }
cleanup() { kill_games; "$root/scripts/nested/session.sh" stop "$state"; }
trap cleanup EXIT
niri_bin() { "$(nix build --builders "" --no-link --print-out-paths nixpkgs#niri 2>/dev/null | grep -v -- -man$ | head -n1)/bin/niri" "$@"; }

results=(); fail=0
record() { # record <tag> <pass:true|false> <json>
  results+=("$3"); echo "$([ "$2" = true ] && echo PASS || echo FAIL) $1"; [ "$2" = true ] || fail=1; }
wait_line() { for _ in $(seq $((${3:-10} * 10))); do grep -q "$2" "$1" 2>/dev/null && return 0; sleep 0.1; done; return 1; }
start_wl_game() {
  "$B/wl-game" "$@" >"$log/game.jsonl" 2>&1 &
  pids+=($!)
  wait_line "$log/game.jsonl" configure || echo "game did not configure" >&2
  sleep 1.5
}
start_x11_game() {
  [ -n "$IWR_XWAYLAND_DISPLAY" ] || { echo "no XWayland" >&2; return 1; }
  DISPLAY=$IWR_XWAYLAND_DISPLAY xdotool sleep 600 &   # sway's lazy XWayland: hold a connection
  pids+=($!); sleep 2
  DISPLAY=$IWR_XWAYLAND_DISPLAY "$B/x11-game" "$@" >"$log/game.jsonl" 2>&1 &
  pids+=($!)
  wait_line "$log/game.jsonl" '"event"' 30 || echo "X11 game did not configure" >&2
  sleep 1.5
}
park_pointer() {
  if [ "$comp" = sway ]; then swaymsg -q "seat seat0 cursor set 1279 799"
  elif [ -n "${IWR_XVFB_DISPLAY:-}" ]; then DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 1279 799; fi
}
geo() { DISPLAY=${IWR_XWAYLAND_DISPLAY:-} "$bin/iwr-capture-probe" geometry "$@" 2>>"$log/probe.stderr"; }
# The height of sway's title bar, from the decoration sway reports (the provider
# reads other fields): it follows the machine's font, 25 px on one and 27 on another.
sway_title() { swaymsg -t get_tree | jq '[.. | objects | select((.app_id? == "iwr-game") or (.name? == "iwr-game-x11")) | .deco_rect.height] | first // 0'; }
dialog_at() { echo "$(($1 + 40)),$(($2 + 340)),720,120"; }
# outline <tag> <rect>: draw the magenta outline there, screenshot, pixel check
# (result in $log/check.json and the zoom/crop/thumb evidence images).
outline() {
  local tag=$1 rect=$2
  "$B/probe-overlay" --outline "$rect" >"$log/probe.log" 2>&1 &
  local p=$!
  wait_line "$log/probe.log" PROBE_READY 10 || echo "probe overlay not ready" >&2
  park_pointer; sleep 0.7
  "$root/scripts/nested/shot.sh" "$state" "$log/$tag.png"
  "$B/check-outline" --image "$log/$tag.png" --rect "$rect" --crop "$out/$P-$tag-crop.png" --thumb "$out/$P-$tag-thumb.png" \
    --zoom "$out/$P-$tag-zoom.png" >"$log/check.json"
  kill "$p"; wait "$p" 2>/dev/null
}
# check <tag> <geometry-json> [expected-x expected-y]: outline + pixel check
check() {
  local tag=$1 g=$2 ex=${3:-} ey=${4:-} x y rect pass known=null
  if [ "$(jq -r .found <<<"$g")" != true ]; then
    record "$tag" false "$(jq -c --arg tag "$tag" '{tag:$tag, pass:false, reason:"not found", geometry:.}' <<<"$g")"; return
  fi
  x=$(jq -r '.geometry.global[0] | floor' <<<"$g"); y=$(jq -r '.geometry.global[1] | floor' <<<"$g")
  rect=$(dialog_at "$x" "$y")
  outline "$tag" "$rect"
  pass=$(jq -r .pass "$log/check.json")
  if [ -n "$ex" ]; then
    known=$([ "$x" = "$ex" ] && [ "$y" = "$ey" ] && echo true || echo false)
    [ "$known" = true ] || pass=false
  fi
  jq -n --arg tag "$tag" --arg comp "$comp" --argjson g "$g" --slurpfile c "$log/check.json" --argjson pass "$pass" \
    --arg known "$known" --arg ex "$ex" --arg ey "$ey" \
    '{tag:$tag, compositor:$comp, pass:$pass, source:$g.geometry.source, content_origin:[$g.geometry.global[0], $g.geometry.global[1]],
      known_position:(if $ex == "" then null else [($ex|tonumber), ($ey|tonumber)] end), matches_known_position:($known | fromjson),
      check:$c[0], geometry:$g}' >"$out/$P-$tag.json"
  record "$tag" "$pass" "$(jq -c '{tag, pass, source, content_origin, known_position, matches_known_position, ring_magenta:.check.ring_magenta, ring_pixels:.check.ring_pixels, yellow_pixels:.check.yellow_pixels, query_ms:.geometry.query_ms}' "$out/$P-$tag.json")"
}
ipc=$comp  # provider name for this compositor's IPC

geo --provider auto >"$out/$P-detect.json"   # empty query: just the chain
echo "chain: $(jq -c '.extra' "$out/$P-detect.json")"

# 00: negative control: the outline 1 px right of the true box must FAIL the
# pixel check (the game is fullscreen, so the box is at 40,340).
start_wl_game --fullscreen
outline 00-negative-control "$(dialog_at 1 0)"
cp "$log/check.json" "$out/$P-00-negative-control.json"
if jq -e '.pass == false and .yellow_pixels > 0' "$log/check.json" >/dev/null; then
  record 00-negative-control-is-rejected true "$(jq -c '{tag:"00-negative-control-is-rejected", pass:true, yellow_pixels, ring_magenta, ring_pixels}' "$log/check.json")"
else
  record 00-negative-control-is-rejected false "$(jq -c '{tag:"00-negative-control-is-rejected", pass:false, check:.}' "$log/check.json")"
fi
size=$(jq -r 'select(.event == "configure" and .w > 0) | "\(.w)x\(.h)"' "$log/game.jsonl" | tail -n1)

# 01: fullscreen Wayland game, by frame size (the chain's first source).
g=$(geo --provider auto --app-id iwr-game --frame-size "$size")
check 01-fullscreen-wl-auto "$g" 0 0
kill_games

# 02: X11 game, XWayland root coordinates.
if [ -n "$IWR_XWAYLAND_DISPLAY" ]; then
  start_x11_game --pos 300,200
  g=$(geo --provider xwayland --title iwr-game-x11)
  echo "xwayland: $(jq -c '{found, extra}' <<<"$g")"
  case "$comp" in
  niri)
    # xwayland-satellite: the provider must refuse (every window is at 0,0 there).
    if jq -e '.found == false and .extra.satellite == true' <<<"$g" >/dev/null; then
      record 02-xwayland-refuses-satellite true "$(jq -c '{tag:"02-xwayland-refuses-satellite", pass:true, extra}' <<<"$g")"
    else record 02-xwayland-refuses-satellite false "$(jq -c '{tag:"02-xwayland-refuses-satellite", pass:false, geometry:.}' <<<"$g")"; fi ;;
  kwin) check 02-xwayland "$g" 300 236 ;;
  hyprland) check 02-xwayland "$g" 300 200 ;;
  cosmic) check 02-xwayland "$g" 240 136 ;;
  sway) check 02-xwayland "$g" 2 "$(sway_title)" ;;
  esac
  # 03: the chain picks XWayland for an X11 game (IPC under satellite).
  g=$(geo --provider auto --title iwr-game-x11)
  if [ "$comp" = niri ]; then
    # Tiled under niri: neither XWayland nor IPC can tell; recorded as such.
    record 03-auto-x11-tiled-niri-unknown "$(jq -r '.found == false' <<<"$g")" "$(jq -c '{tag:"03-auto-x11-tiled-niri-unknown", pass:(.found == false), geometry, chain_errors}' <<<"$g")"
  else
    check 03-auto-x11 "$g"
  fi
  # 04: the compositor IPC on the X11 game.
  if [ "$comp" = niri ]; then
    niri_bin msg action toggle-window-floating >/dev/null 2>&1; niri_bin msg action move-floating-window -x 130 -y 70 >/dev/null 2>&1; sleep 1
    check 04-ipc-x11 "$(geo --provider niri --title iwr-game-x11)" 130 70
  else
    check 04-ipc-x11 "$(geo --provider "$ipc" --title iwr-game-x11)"
  fi
  kill_games
fi

# 05: the compositor IPC on a windowed Wayland game; 06: the auto chain.
start_wl_game
case "$comp" in
niri)
  g=$(geo --provider niri --app-id iwr-game)
  record 05-ipc-wl-tiled-is-unknown "$(jq -r '.found == false' <<<"$g")" "$(jq -c '{tag:"05-ipc-wl-tiled-is-unknown", pass:(.found == false), note:"niri reports no position for tiled windows", geometry}' <<<"$g")"
  niri_bin msg action toggle-window-floating >/dev/null 2>&1; niri_bin msg action move-floating-window -x 130 -y 70 >/dev/null 2>&1; sleep 1
  check 05-ipc-wl "$(geo --provider niri --app-id iwr-game --repeat 5)" 130 70 ;;
cosmic) check 05-ipc-wl "$(geo --provider cosmic --app-id iwr-game --repeat 5)" 240 136 ;;
kwin) check 05-ipc-wl "$(geo --provider kwin --app-id iwr-game --repeat 5)" 240 168 ;;
sway) check 05-ipc-wl "$(geo --provider sway --app-id iwr-game --repeat 5)" 2 "$(sway_title)" ;;
hyprland) check 05-ipc-wl "$(geo --provider hyprland --app-id iwr-game --repeat 5)" 240 150 ;;
esac
g=$(geo --provider auto --app-id iwr-game)
check 06-auto-wl "$g"

# 07: follow: move the window with the compositor's own means, read again.
g1=$(geo --provider "$ipc" --app-id iwr-game)
x1=$(jq -r '.geometry.global[0] | floor' <<<"$g1"); y1=$(jq -r '.geometry.global[1] | floor' <<<"$g1")
case "$comp" in
sway) swaymsg '[app_id="^iwr-game$"] floating enable, resize set 800 500, move position 150 120' >/dev/null; ex=152; ey=$((120 + $(sway_title))) ;;
niri) niri_bin msg action move-floating-window -x 300 -y 200 >/dev/null 2>&1; ex=300; ey=200 ;;
kwin) "$B/kwin-geom" --move 150,120 >/dev/null; ex=150; ey=156 ;;
hyprland) hyprctl dispatch 'hl.dsp.window.move({ x = 150, y = 120, window = "class:^iwr-game$" })' >/dev/null; ex=150; ey=120 ;;
cosmic)
  # Drag the server-side title bar by (-90, -60) with real pointer input.
  tx=$((x1 + 100)); ty=$((y1 - 18))
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove $tx $ty mousedown 1
  for i in 1 2 3 4 5 6; do DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove $((tx - 15 * i)) $((ty - 10 * i)); sleep 0.05; done
  DISPLAY=$IWR_XVFB_DISPLAY xdotool mouseup 1 mousemove 1270 790
  ex=$((x1 - 90)); ey=$((y1 - 60)) ;;
esac
sleep 1
g2=$(geo --provider "$ipc" --app-id iwr-game)
check 07-follow-wl "$(jq -c --argjson b "[$x1,$y1]" '. + {before_move:$b}' <<<"$g2")" "$ex" "$ey"
kill_games

# 08: image search: the window frame inside a screenshot of the output.
if jq -e '.ext_window_capture_available' <(DISPLAY= "$bin/iwr-capture-probe" globals 2>/dev/null) >/dev/null; then
  start_wl_game
  DISPLAY= "$bin/iwr-capture-probe" window --app-id iwr-game --frames 1 --no-geometry --png-first "$log/window.png" >/dev/null 2>&1
  how="window frame from iwr-capture ExtImageCopyCapture"
else
  start_wl_game --dump "$log/window.png"
  how="window frame = the game's own first buffer (no toplevel capture here; a portal window stream in the product)"
fi
park_pointer; sleep 0.5
"$root/scripts/nested/shot.sh" "$state" "$log/screen.png"
cp "$log/window.png" "$out/$P-08-window-frame.png"
g=$(geo --provider image-search --window-png "$log/window.png" --screen-png "$log/screen.png" --repeat 3)
check 08-image-search "$(jq -c --arg how "$how" '. + {window_frame:$how}' <<<"$g")"
if [ "$comp" = niri ]; then
  # A tiled niri window: IPC cannot tell, so the chain must end in image search.
  g=$(geo --provider auto --app-id iwr-game --window-png "$log/window.png" --screen-png "$log/screen.png")
  check 09-auto-tiled-niri-image-search "$g"
fi
kill_games

{
  printf '{"compositor":"%s","display":%s,"pass":%s,"chain":%s,"tests":[%s]}\n' "$comp" "$disp" \
    "$([ $fail = 0 ] && echo true || echo false)" "$(jq -c .extra "$out/$P-detect.json")" "$(IFS=,; echo "${results[*]}")"
} | jq . >"$out/$P-results.json"
echo "$comp geometry: $([ $fail = 0 ] && echo ALL PASS || echo FAILURES)"
exit $fail
