#!/usr/bin/env bash
# A new user's first run, timed: `iwannaread run` with no settings file, the
# setup walked at a person's pace, then the PC steps after its sheet (click
# the game window, keep the suggested box), until the first translated line.
# The game is iwr-novel (tools/minigames) in a 1120x700 window, already on
# its first line, as a player would have it before starting iwannaread.
#
#   scripts/e2e/first-run.sh sway|x11|kde <display> <out-dir> [preset]
#
#   sway  nested headless sway: ext-image-copy-capture, no permission dialog
#   x11   Xvfb + openbox (scripts/x11/session.sh): X11 capture, no dialog
#   kde   the KDE Plasma VM's own session (run inside the guest, display
#         ignored): the ScreenCast portal, whose real dialog is the window
#         step. Input through KWin's fake input; IWR_LIVE_STATE is the state
#         dir (the guest's /repo is read-only). From the host:
#           scripts/vm/kde/run.sh ssh 'IWR_LIVE_STATE=/tmp/fr-state \
#             bash /repo/scripts/e2e/first-run.sh kde 0 /tmp/fr-out'
#   preset  visual-novel (default), learning, game, manga, books
#
# The sheet's buttons are pressed through `ctl setting` (what each button
# sends; the sheet has no on-screen positions in `ctl status`); the window
# click and the picker's "Subtitle bar" / "Translate here" are real pointer
# clicks. Pauses are a person reading each step (IWR_PACE=1 multiplies them).
# The engine is the built-in one (OPUS-MT). Build first:
#   cargo build --release -p iwannaread -p iwr-minigames --bins
#   cargo build -p iwr-wl-input
# Displays 300-304; runtime dirs /tmp/claude-1000/iwr-rt300..304.
#
# KDE only, IWR_FR_WINDOW (docs/phase2/kde-box.md):
#   windowed (default), maximized, fullscreen  the game's window state
#   twins   a second game window of the same app and size: the window picked
#           in the portal cannot be told apart, so the app must say it cannot
#           place it, skip the area step and translate in the subtitle bar.
set -uo pipefail

comp=${1:?sway or x11}; disp=${2:?display}; out=${3:?out dir}; preset=${4:-visual-novel}
case $comp in sway | x11 | kde) ;; *) echo "sway, x11 or kde" >&2; exit 2 ;; esac
appid=com.lightningstudiosoft.iwannaread
if [ "$comp" = kde ]; then
  # The guest's dev-shell libraries and fonts (agent-notes/machines.md "KDE Plasma VM").
  # shellcheck disable=SC1091
  source "$(dirname "$0")/../../.cache/vm/kde/devenv.sh"
  # KWin hands org_kde_kwin_fake_input only to executables whose .desktop file
  # asks for it, and the portal wants a .desktop file for the app id: both in
  # the real data dir, before this run's XDG dirs are set below.
  apps=${XDG_DATA_HOME:-$HOME/.local/share}/applications
  mkdir -p "$apps"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread test input\nExec=%s\nNoDisplay=true\nX-KDE-Wayland-Interfaces=org_kde_kwin_fake_input\n' \
    "$(cd "$(dirname "$0")/../.." && pwd)/target/debug/iwr-wl-input" >"$apps/iwr-wl-input.desktop"
  printf '[Desktop Entry]\nType=Application\nName=iwannaread\nExec=iwannaread\nNoDisplay=true\n' >"$apps/$appid.desktop"
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
else
  unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
fi
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
if [ "$comp" = kde ]; then state=${IWR_LIVE_STATE:-/tmp/iwr-first-run-kde}; rm -rf "$state"; fi
rel=$root/target/${IWR_E2E_PROFILE:-release}
dbg=$root/target/debug
for b in "$rel/iwannaread" "$rel/iwr-novel"; do
  [ -x "$b" ] || { echo "missing $b (see the header)" >&2; exit 2; }
done
pace=${IWR_PACE:-1}
wait_s() { sleep "$(awk -v a="$1" -v p="$pace" 'BEGIN { print a * p }')"; }
win=${IWR_FR_WINDOW:-}
case $win in '' | windowed | maximized | fullscreen | twins) ;; *) echo "IWR_FR_WINDOW: windowed, maximized, fullscreen or twins" >&2; exit 2 ;; esac
[ -n "$win" ] && [ "$comp" != kde ] && { echo "IWR_FR_WINDOW is for kde" >&2; exit 2; }
tag=$comp-$preset${win:+-$win}
p=$out/$tag
rm -f "$p"-* 2>/dev/null
mkdir -p "$state/config" "$state/data" "$state/cache"
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
unset IWR_NO_SETUP
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
cat /proc/loadavg >"$p-loadavg-start.txt"

app_pid=; game_pid=; pids=()
finish() {
  if [ -n "$app_pid" ]; then
    ctl quit >/dev/null 2>&1
    for _ in $(seq 50); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done
    kill "$app_pid" 2>/dev/null
  fi
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  local q; for q in "${pids[@]}"; do kill "$q" 2>/dev/null; done
  case $comp in
    x11) "$root/scripts/x11/session.sh" stop "$state" ;;
    sway) e2e_cleanup ;;
  esac
}
trap finish EXIT
trap 'exit 1' TERM INT

# KDE: KWin scripts over the session bus; console.log goes to the user
# journal (the VM turns on the kwin_scripting debug category).
kwin_script() { # kwin_script <javascript>
  local js name id
  js=$state/kwin-$$-$RANDOM.js; name=iwr$$$RANDOM
  printf '%s\n' "$1" >"$js"
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript \
    "string:$js" "string:$name" | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null
  sleep 0.3
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "string:$name" >/dev/null
  rm -f "$js"
}
kde_windows() { # the window list as JSON: caption, resourceClass, geometry
  local tag="IWR-WINLIST-$$-$RANDOM" since
  since=$(date '+%Y-%m-%d %H:%M:%S')
  kwin_script "console.log(\"$tag \" + JSON.stringify(workspace.windowList().map(w => ({caption: w.caption,
    resourceClass: String(w.resourceClass), geometry: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height],
    client: [w.clientGeometry.x, w.clientGeometry.y, w.clientGeometry.width, w.clientGeometry.height],
    fullScreen: w.fullScreen, maximized: w.maximizeMode === 3}))));"
  for _ in $(seq 30); do
    journalctl --user --since "$since" -o cat 2>/dev/null | grep -o "$tag .*" | tail -n1 | cut -d' ' -f2- | grep . && return 0
    sleep 0.1
  done
  return 1
}

if [ "$comp" = sway ]; then
  e2e_start
elif [ "$comp" = kde ]; then
  mkdir -p "$state"
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwr-first-run-$$.sock
  use_wl_input=1; fifo=$state/input.fifo; rm -f "$fifo"; mkfifo "$fifo"
  "$root/target/debug/iwr-wl-input" 1280 800 <"$fifo" >"$out/kde-wl-input.log" 2>&1 &
  pids+=($!)
  exec 3>"$fifo"
  sleep 0.5
  grep -q kwin_fake_input "$out/kde-wl-input.log" || { echo "no fake input:"; cat "$out/kde-wl-input.log"; exit 1; }
  shot() { # the whole 1280x800 output
    local d=$state/shots f
    rm -rf "$d"; mkdir -p "$d"
    spectacle --background --nonotify --fullscreen --output "$d/full.png" >/dev/null 2>&1
    for _ in $(seq 30); do [ -s "$d/full.png" ] && break; sleep 0.1; done
    [ -s "$d/full.png" ] && mv "$d/full.png" "$out/$1"
    rm -rf "$d"
  }
else
  rt=/tmp/claude-1000/iwr-rt$disp
  rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
  unset WAYLAND_DISPLAY
  export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
  "$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 96 || exit 2
  # shellcheck disable=SC1091
  source "$state/env"
  export IWR_XVFB_DISPLAY=$DISPLAY IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
  dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
    3>"$state/bus" >/dev/null 2>&1 &
  pids+=($!)
  for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
  DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus"); export DBUS_SESSION_BUS_ADDRESS
  "${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
  pids+=($!)
  use_wl_input=0
  shot() { import -window root "$out/$1"; }
fi
# lib.sh's input tool is a debug build; the app and the game are $rel.
bin=$rel
# Screenshots are the test's, not the player's: their time is kept apart
# (spectacle in the loaded KDE VM takes seconds a shot).
eval "shot_raw() $(declare -f shot | tail -n +2)"
shot_s=0
shot() {
  local a; a=$(date +%s.%N)
  shot_raw "$@"
  shot_s=$(awk -v s="$shot_s" -v a="$a" -v b="$(date +%s.%N)" 'BEGIN { printf "%.2f", s + b - a }')
}
if [ "$comp" != kde ]; then
  case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
fi
park() { move 1275 6; }
wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
step_is() { [ "$(ctl status 2>/dev/null | jq -r '.setup_step // "none"')" = "$1" ]; }
countlog() { local n; n=$(grep -c "\"event\":\"$2\"" "$1" 2>/dev/null); echo "${n:-0}"; }
# logged <log> <event> [n]: at least n such events (a function, so a wait re-reads the log).
logged() { [ "$(countlog "$1" "$2")" -ge "${3:-1}" ]; }
picking_over() { [ "$(ctl status | jq -r .picking)" = false ]; }
now() { date +%s.%N; }
since() { awk -v a="$1" -v b="$(now)" 'BEGIN { printf "%.1f", b - a }'; }

# The game, on its first line.
title=iwr-first-run
game_log=$p-game.jsonl
"$bin/iwr-novel" --size 1120x700 --title "$title" --log "$game_log" >"$p-game.stderr" 2>&1 &
game_pid=$!
wait_for_event "$game_log" screen 100 || { echo "the game did not start"; exit 1; }
if [ "$win" = twins ]; then
  # Same app, same size, another title: KWin's portal names the node by app.
  "$bin/iwr-novel" --size 1120x700 --title "$title-twin" --log "$p-twin.jsonl" >"$p-twin.stderr" 2>&1 &
  twin_pid=$!; pids+=("$twin_pid")
  wait_for_event "$p-twin.jsonl" screen 100 || { echo "the twin did not start"; exit 1; }
fi
if [ "$comp" = sway ]; then
  for _ in $(seq 20); do
    swaymsg "[title=\"^$title\$\"] floating enable, resize set 1120 700, move position 80 50" >/dev/null 2>&1
    sleep 0.5
    read -r gx gy gw gh <<<"$(swaymsg -t get_tree | jq -r --arg t "$title" \
      '.. | objects | select(.name? == $t) | [.rect.x + .window_rect.x, .rect.y + .window_rect.y, .window_rect.width, .window_rect.height] | map(tostring) | join(" ")' | head -n1)"
    [ "${gw:-0}" -lt 1200 ] && [ "${gx:-0}" -gt 40 ] && break
  done
elif [ "$comp" = kde ]; then
  for _ in $(seq 20); do
    kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$title\") { w.frameGeometry = {x: 80, y: 50, width: w.frameGeometry.width, height: w.frameGeometry.height}; workspace.activeWindow = w; }"
    sleep 0.5
    read -r gx gy gw gh <<<"$(kde_windows | jq -r --arg t "$title" '.[] | select(.caption == $t) | .client | map(floor | tostring) | join(" ")' | head -n1)"
    [ "${gw:-0}" -gt 0 ] && [ "${gx:-0}" -gt 40 ] && break
  done
  case $win in
    maximized) kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$title\") { w.setMaximize(true, true); workspace.activeWindow = w; }" ;;
    fullscreen) kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$title\") { w.fullScreen = true; workspace.activeWindow = w; }" ;;
    twins) kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$title-twin\") { w.frameGeometry = {x: 20, y: 10, width: w.frameGeometry.width, height: w.frameGeometry.height}; } for (const w of workspace.windowList()) if (w.caption === \"$title\") workspace.activeWindow = w;" ;;
  esac
  sleep 1
  kde_windows >"$p-windows-before.json"
  read -r gx gy gw gh <<<"$(jq -r --arg t "$title" '.[] | select(.caption == $t) | .client | map(floor | tostring) | join(" ")' "$p-windows-before.json" | head -n1)"
  # What KWin's window capture shows: the frame, title bar included.
  read -r fx fy fw fh <<<"$(jq -r --arg t "$title" '.[] | select(.caption == $t) | .geometry | map(floor | tostring) | join(" ")' "$p-windows-before.json" | head -n1)"
  echo "game frame at $fx,$fy ${fw}x$fh ($win)"
else
  for _ in $(seq 100); do w=$(xdotool search --name "^$title\$" 2>/dev/null | head -n1); [ -n "$w" ] && break; sleep 0.2; done
  xdotool windowmove "$w" 80 50; sleep 1
  eval "$(xdotool getwindowgeometry --shell "$w")"
  gx=$X; gy=$Y; gw=$WIDTH; gh=$HEIGHT
fi
echo "game at $gx,$gy ${gw}x$gh"
check game_window_found test -n "${gw:-}"
# Past the title card to the first line, as the player would be.
lines() { jq -s '[.[] | select(.event == "text_complete" and .kind == "dialogue")] | length' "$game_log" 2>/dev/null || echo 0; }
# One click: the card goes, and the first line types out.
click $((gx + gw / 2)) $((gy + gh / 2))
lines_shown() { [ "$(lines)" -ge 1 ]; }
wait_until 300 lines_shown
first_line=$(jq -sc '[.[] | select(.event == "text_complete" and .kind == "dialogue")] | last | {text, en, speaker}' "$game_log")
echo "on screen: $first_line" | tee "$p-first-line.json"
park; sleep 0.5
shot "$tag-00-game-before.png"

# First start.
t0=$(now); shot_s=0
"$bin/iwannaread" run --log "$p-pipeline.jsonl" --overlay-log "$p-overlay.jsonl" >"$p-app.stderr" 2>&1 &
app_pid=$!
wait_until 300 step_is welcome || { echo "no setup"; exit 1; }
echo "setup open after $(since "$t0") s"
check setup_opens_on_first_run true  # the wait above; asking again can race a slow `ctl status`
park; wait_s 1.5
shot "$tag-01-welcome.png"
wait_s 2.5; ctl setting language English >/dev/null; ctl setting setup next >/dev/null
wait_until 30 step_is preset; check preset_step_second step_is preset
wait_s 2; shot "$tag-02-preset.png"
wait_s 3; ctl setting preset "$preset" >/dev/null; wait_s 1
shot "$tag-03-preset-picked.png"
ctl setting setup next >/dev/null
wait_until 30 step_is source; wait_s 3; ctl setting source pc >/dev/null; ctl setting setup next >/dev/null
wait_until 30 step_is permission; check permission_preview_on_the_pc_path step_is permission
wait_s 1.5; shot "$tag-04-permission.png"
wait_s 3; ctl setting setup next >/dev/null
wait_until 30 step_is engine; wait_s 2; ctl setting engine built-in >/dev/null; wait_s 1.5; ctl setting setup next >/dev/null
wait_until 30 step_is names; wait_s 2.5; ctl setting setup next >/dev/null
wait_until 30 step_is phone; wait_s 2.5; ctl setting setup next >/dev/null
wait_until 30 step_is done; wait_s 1; shot "$tag-05-done.png"; wait_s 2
check nothing_captured_during_the_sheet test "$(countlog "$p-pipeline.jsonl" capture_started)" = 0
ctl setting setup finish >/dev/null
t_sheet=$(since "$t0")

if [ "$comp" = kde ]; then
  # The portal: KDE's own "Share a window" dialog is the window step.
  r=
  for _ in $(seq 100); do
    r=$(kde_windows | jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(floor | tostring) | join(" ")' 2>/dev/null | head -n1)
    [ -n "$r" ] && break
    sleep 0.3
  done
  echo "portal dialog at: ${r:-none}"
  check portal_dialog_is_the_window_step test -n "$r"
  check nothing_captured_before_the_pick test "$(countlog "$p-pipeline.jsonl" capture_started)" = 0
  park; wait_s 1; shot "$tag-06-portal-dialog.png"
  kde_windows >"$p-windows-at-dialog.json"
  wait_s 1.5
  # The game's card: IWR_KDE_CARD_DY px below the dialog's top (504 in
  # KWin 6.7 at 1280x800 with one window to share, as in pipeline-live.sh).
  read -r px py pw _ <<<"$r"
  # Two windows: two cards side by side; the game is the left one.
  cx=$((px + pw / 2)); [ "$win" = twins ] && cx=$((px + pw / 4))
  click "$cx" $((py + ${IWR_KDE_CARD_DY:-504}))
  wait_until 300 logged "$p-pipeline.jsonl" capture_started
  check capture_started_on_a_window_stream \
    jq -se 'any(.[]; .event == "capture_started" and .backend == "portal" and .excludes_overlays == true)' "$p-pipeline.jsonl"
  # The node KWin named, and the window looked for (portal_started's stats).
  jq -sc '[.[] | select(.event == "portal_started")] | first | .stats | {geometry_query, node_name: .pipewire.node_name, size: .pipewire.size}' \
    "$p-pipeline.jsonl" >"$p-portal-pick.json"
else
  # Click the game window.
  wait_until 50 step_is window
  check window_click_step_after_start step_is window
  check nothing_captured_before_the_click test "$(countlog "$p-pipeline.jsonl" capture_started)" = 0
  park; wait_s 1; shot "$tag-06-click-the-game.png"
  wait_s 1.5
  click $((gx + gw / 2)) $((gy + gh / 3))
  wait_until 300 logged "$p-pipeline.jsonl" capture_started
  check capture_started_on_the_clicked_window \
    jq -se --arg t "$title" 'any(.[]; .event == "capture_started" and .window.title == $t)' "$p-pipeline.jsonl"
fi

if [ "$win" = twins ]; then
  # Nothing can tell the two windows apart: no place, no area step, a notice.
  wait_until 300 logged "$p-overlay.jsonl" game_unplaced
  check pipeline_said_it_cannot_place_the_game logged "$p-pipeline.jsonl" game_unplaced
  check setup_area_step_skipped \
    jq -se 'any(.[]; .event == "game_unplaced" and .setup_area_skipped == true)' "$p-overlay.jsonl"
  park; wait_s 0.5; s=$(status)
  shot "$tag-07-cannot-place.png"
  jq -c '{unplaced, badge, area, picking, display}' <<<"$s" >"$p-unplaced-status.json"
  check notice_shown jq -e '.unplaced != null and .badge == .unplaced' "$p-unplaced-status.json"
  check no_area_no_picker jq -e '.area == null and .picking == false' "$p-unplaced-status.json"
  check no_window_rect_sent test "$(countlog "$p-pipeline.jsonl" geometry)" = 0
  check no_setup_box test "$(countlog "$p-overlay.jsonl" setup_area)" = 0
  # The picker is refused, with the notice.
  ctl select >/dev/null; sleep 1
  check picker_refused jq -se 'any(.[]; .event == "picker_refused_unplaced")' "$p-overlay.jsonl"
  check picker_stays_shut test "$(status | jq -r .picking)" = false
  wait_until 600 logged "$p-pipeline.jsonl" translation
  t_first=$(since "$t0")
  park; sleep 1.5
  shot "$tag-08-first-translation.png"
  jq -sc '[.[] | select(.event == "translation")] | first | {text, translator, raw}' "$p-pipeline.jsonl" >"$p-first-translation.json"
  check translated_in_the_subtitle_bar jq -e '.text | length > 0' "$p-first-translation.json"
  check still_no_area test "$(status | jq -c .area)" = null
  kill "$twin_pid" 2>/dev/null
  results_file=$p-results.json
  ctl quit >/dev/null 2>&1; sleep 0.5
  {
    echo "{\"compositor\":\"$comp\",\"preset\":\"$preset\",\"window\":\"$win\",\"first_translation_s\":$t_first,\"checks\":["
    (IFS=,; echo "${results[*]}")
    echo "]}"
  } | jq . >"$results_file"
  echo "results: $results_file (fail=$fail)"
  exit $fail
fi
if [ "$comp" = kde ]; then
  # KWin placed the window: the pipeline's rect is KWin's frame.
  wait_until 100 logged "$p-pipeline.jsonl" geometry
  jq -sc '[.[] | select(.event == "geometry")] | first' "$p-pipeline.jsonl" >"$p-geometry.json"
  check game_placed_by_kwin jq -e --argjson f "[$fx,$fy,$fw,$fh]" \
    '(.provider == "kwin-script" or .provider == "fullscreen")
     and ((.content.x - $f[0]) | fabs) <= 1 and ((.content.y - $f[1]) | fabs) <= 1
     and ((.content.width - $f[2]) | fabs) <= 1 and ((.content.height - $f[3]) | fabs) <= 1' "$p-geometry.json"
  check never_placed_at_the_corner jq -se --argjson f "[$fx,$fy]" \
    'all(.[]; .event != "geometry" or (.content.x == $f[0] or $f[0] == 0))' "$p-pipeline.jsonl"
fi

# The area: the suggested box, kept.
wait_until 300 logged "$p-overlay.jsonl" setup_area
check area_step_opens_with_a_suggested_box \
  jq -se 'any(.[]; .event == "setup_area" and .suggested.width > 0)' "$p-overlay.jsonl"
park; wait_s 1; s=$(status)
shot "$tag-07-suggested-box.png"
jq -c '{selection, picker_bar}' <<<"$s" >"$p-suggested.json"
# The box is on the game's window and holds the line's start, as the game
# drew it (window-local, from the client area's corner gx,gy). On KDE before
# the fix it sat at the screen's left edge.
check suggested_box_on_the_game_window jq -e --argjson g "[$gx,$gy,$gw,$gh]" \
  '.selection as $s | $s.x >= $g[0] - 1 and $s.y >= $g[1] - 40
   and $s.x + $s.width <= $g[0] + $g[2] + 1 and $s.y + $s.height <= $g[1] + $g[3] + 1' "$p-suggested.json"
line_rect=$(jq -sc '[.[] | select(.event == "text_complete" and .kind == "dialogue")] | last | .rect' "$game_log")
check suggested_box_holds_the_line jq -e --argjson g "[$gx,$gy]" --argjson t "$line_rect" \
  '.selection as $s | ($g[0] + $t.x + 4) as $x | ($g[1] + $t.y + 4) as $y
   | $x >= $s.x and $x <= $s.x + $s.width and $y >= $s.y and $y <= $s.y + $s.height' "$p-suggested.json"
wait_s 2.5
case $preset in
  game | manga) want=in_place; dx=40 ;;   # "Translate here"
  books) want=copy; dx=175 ;;            # "Translated copy"
  *) want=subtitle; dx=305 ;;            # "Subtitle bar"
esac
bx=$(jq '.picker_bar.x | floor' <<<"$s"); by=$(jq '.picker_bar.y + 23 | floor' <<<"$s")
click $((bx + dx)) "$by"
wait_until 30 picking_over
s=$(status)
check suggested_box_kept_as_the_area test "$(jq -c '.area | [.x,.y,.width,.height] | map(round)' <<<"$s")" \
  = "$(jq -c '.selection | [.x,.y,.width,.height] | map(round)' "$p-suggested.json")"
check display_is_the_presets test "$(jq -r .display <<<"$s")" = "$want"
check setup_steps_over test "$(jq -r '.setup_step // "none"' <<<"$s")" = none

# The first translated line.
wait_until 600 logged "$p-pipeline.jsonl" translation
t_first=$(since "$t0")
t_user=$(awk -v t="$t_first" -v s="$shot_s" 'BEGIN { printf "%.1f", t - s }')
cat /proc/loadavg >"$p-loadavg-end.txt"
park; sleep 1.5
shot "$tag-08-first-translation.png"
if [ "$want" = in_place ]; then
  # The translated blocks are drawn over the game's line.
  blocks_in() { [ "$(status | jq '.blocks | length')" -gt 0 ]; }
  wait_until 300 blocks_in
  status | jq -c '{area, blocks}' >"$p-blocks.json"
  check blocks_over_the_line jq -e --argjson g "[$gx,$gy,$gw,$gh]" --argjson t "$line_rect" \
    '($g[0] + $t.x) as $lx | ($g[1] + $t.y) as $ly
     | (.blocks | length > 0)
     and all(.blocks[]; .rect.x >= $g[0] - 1 and .rect.x + .rect.width <= $g[0] + $g[2] + 1
                        and .rect.y >= $g[1] - 1 and .rect.y + .rect.height <= $g[1] + $g[3] + 1)
     and any(.blocks[]; .rect.x < $lx + $t.width and .rect.x + .rect.width > $lx
                        and .rect.y < $ly + $t.height and .rect.y + .rect.height > $ly)' "$p-blocks.json"
fi
jq -sc '[.[] | select(.event == "translation")] | first | {text, translator, raw}' "$p-pipeline.jsonl" >"$p-first-translation.json"
echo "first translation after $t_first s, $t_user s without the test's $shot_s s of screenshots (sheet done at $t_sheet s): $(cat "$p-first-translation.json")"
check first_translation_under_60_s awk -v t="$t_user" 'BEGIN { exit !(t < 60) }'
check translated_with_the_built_in_engine \
  jq -e '.translator == "opus-mt"' "$p-first-translation.json"
cp "$XDG_CONFIG_HOME/iwannaread/config.toml" "$p-saved-config.toml" 2>/dev/null
check saved_preset grep -q "preset = \"$preset\"" "$p-saved-config.toml"
printf '{"preset":"%s","compositor":"%s","sheet_done_s":%s,"first_translation_s":%s,"screenshots_s":%s,"first_translation_less_screenshots_s":%s,"pace":%s}\n' \
  "$preset" "$comp" "$t_sheet" "$t_first" "$shot_s" "$t_user" "$pace" >"$p-timing.json"
results_file=$p-results.json
ctl quit >/dev/null 2>&1; sleep 0.5
{
  echo "{\"compositor\":\"$comp\",\"preset\":\"$preset\",\"first_translation_s\":$t_first,\"first_translation_less_screenshots_s\":$t_user,\"checks\":["
  (IFS=,; echo "${results[*]}")
  echo "]}"
} | jq . >"$results_file"
echo "results: $results_file (fail=$fail)"
exit $fail
