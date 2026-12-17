#!/usr/bin/env bash
# The S6 Win32 overlay test, inside the sandbox (spikes/hooked-wine/scripts/sandbox.sh).
# Started by scripts/run.sh, which passes everything through S6_* variables:
#
#   HW_SCRATCH HW_DISPLAY   scratch root and private X display (hooked-wine env.sh)
#   S6_VARIANT              xvfb:  Xvfb 1280x800, one monitor (the main suite)
#                           multi: rootless Xorg + dummy driver, two RandR outputs,
#                                  then 144 DPI
#   S6_SPIKE                spikes/win32-overlay
#   S6_RUN                  logs, checks and raw screenshots go here
#   S6_BIN                  the three .exe files
#   S6_WINE S6_XCOMPMGR S6_XORG S6_DUMMY S6_XRANDR S6_XDPYINFO   store paths
#
# Writes $S6_RUN/checks.txt: one "PASS name", "FAIL name" or "INFO text" per line.
# Checks named "wine: ..." assert what Wine does differently from Windows.
set -uo pipefail
source "$S6_SPIKE/../hooked-wine/scripts/env.sh"
export PATH=$S6_WINE/bin:$S6_XCOMPMGR/bin:$S6_XRANDR/bin:$S6_XDPYINFO/bin:$PATH
run=$S6_RUN
mkdir -p "$run/shots"
app=$WINEPREFIX/drive_c/s6
checks=$run/checks.txt
matrix=$run/hit-matrix.tsv
: >"$checks"

log() { echo "$(date +%T.%3N) $*" | tee -a "$run/driver.log"; }
info() {
  echo "INFO $*" >>"$checks"
  log "INFO $*"
}
check() { # NAME COMMAND... (a command or a shell function)
  local name=$1
  shift
  if "$@" >>"$run/check-cmds.log" 2>&1; then
    echo "PASS $name" >>"$checks"
    log "PASS $name"
  else
    echo "FAIL $name" >>"$checks"
    log "FAIL $name"
  fi
}
shot() { import -window root "$run/shots/$1.png" 2>>"$run/import.log" && log "screenshot $1"; }
wait_for() { # SECONDS DESCRIPTION COMMAND...
  local t=$1 d=$2 end
  shift 2
  end=$((SECONDS + t))
  until "$@" >/dev/null 2>&1; do
    if ((SECONDS >= end)); then
      log "timeout ($t s) waiting for: $d"
      return 1
    fi
    sleep 0.2
  done
  log "ok: $d"
}
fail() {
  log "FATAL $*"
  echo "FAIL fatal: $*" >>"$checks"
  shot zz-failure
  wineserver -k
  exit 1
}
park() { xdotool mousemove "$park_x" "$park_y"; }

# Wine processes: argv[0] is the Windows path, so match it (never `pgrep -f`,
# which matches this shell too). kill_game TITLE kills the game with that title.
wpids() {
  local p a
  for p in /proc/[0-9]*; do
    a=$(tr '\0' '\n' <"$p/cmdline" 2>/dev/null | head -n1)
    case "$a" in *"$1") echo "${p#/proc/}" ;; esac
  done
}
kill_game() {
  local p
  for p in $(wpids iwr-w32-game.exe); do
    tr '\0' '\n' <"/proc/$p/cmdline" | grep -qx -- "$1" && kill "$p"
  done
}

# Every wine command's output goes to a file (wineserver inherits stdio).
ctl() { (cd "$app" && wine iwr-w32-overlay.exe ctl "$@") >>"$run/ctl.log" 2>&1; }
probe() { # OUTFILE ARGS...
  local o=$1
  shift
  (cd "$app" && wine iwr-w32-probe.exe "$@") >"$o" 2>>"$run/probe.err"
}
start_game() { # TITLE ARGS... (log: game-TITLE.jsonl)
  local n=$1
  shift
  (cd "$app" && exec wine iwr-w32-game.exe --log "Z:$run/game-$n.jsonl" --title "$n" "$@") >"$run/game-$n.out" 2>&1 &
  wait_for 60 "game $n window" grep -q window_created "$run/game-$n.jsonl"
}
start_overlay() { # ARGS...
  (cd "$app" && exec wine iwr-w32-overlay.exe run --log "Z:$run/overlay.jsonl" "$@") >>"$run/overlay.out" 2>&1 &
  wait_for 60 "overlay status" grep -q '"why":"start"' "$run/overlay.jsonl"
}
status() { jq -c 'select(.event == "status")' "$run/overlay.jsonl" | tail -n1; }
jq_status() { status | jq -e "$1"; }
# Pixel at X,Y of a screenshot as "r,g,b".
pixel() { magick "$1" -format "%[fx:round(255*p{$2,$3}.r)],%[fx:round(255*p{$2,$3}.g)],%[fx:round(255*p{$2,$3}.b)]" info:; }
near() { # "r,g,b" "R,G,B" TOL
  local a b i d
  IFS=, read -ra a <<<"$1"
  IFS=, read -ra b <<<"$2"
  for i in 0 1 2; do
    d=$((a[i] - b[i]))
    ((d < 0)) && d=$((-d))
    ((d <= $3)) || return 1
  done
}
pixel_near() { near "$(pixel "$1" "$2" "$3")" "$4" "$5"; } # FILE X Y "R,G,B" TOL
nclick() { grep -c '"event":"click"' "$1" 2>/dev/null || true; }
# Win32 z-order from `probe windows` (EnumWindows order, top first).
zpos() { jq -r --arg t "$2" '[.windows[].window.title] | index($t)' "$1"; }
above() { # FILE TITLE-A TITLE-B: A is above B
  local a b
  a=$(zpos "$1" "$2")
  b=$(zpos "$1" "$3")
  [ "$a" != null ] && [ "$b" != null ] && [ "$a" -lt "$b" ]
}

# click_case LABEL X Y EXPECT [race]: click once and record who received it
# (game, overlay, none). The pointer rests 0.5 s first, and WindowFromPoint
# is recorded. "race": jump there from the transparent area and click at
# once, 3 times, with no hover time.
click_case() {
  local label=$1 x=$2 y=$3 expect=$4 mode=${5:-hover} g0 o0 g1 o1 dg do got wfp=- n=1
  g0=$(nclick "$game_log")
  o0=$(nclick "$run/overlay.jsonl")
  if [ "$mode" = race ]; then
    n=3
    for _ in 1 2 3; do
      xdotool mousemove "$away_x" "$away_y" sleep 0.4 mousemove "$x" "$y" click 1 sleep 0.4
    done
  else
    xdotool mousemove "$x" "$y" sleep 0.25 mousemove $((x + 1)) "$y" sleep 0.25
    probe "$run/wfp.json" point $((x + 1)) "$y"
    wfp=$(jq -r '.window.title // "null"' "$run/wfp.json")
    xdotool click 1
  fi
  sleep 0.6
  g1=$(nclick "$game_log")
  o1=$(nclick "$run/overlay.jsonl")
  dg=$((g1 - g0)) do=$((o1 - o0))
  if ((dg == n && do == 0)); then
    got=game
  elif ((do == n && dg == 0)); then
    got=overlay
  elif ((dg == 0 && do == 0)); then
    got=none
  else
    got="mixed(game=$dg,overlay=$do)"
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$hit" "$label" "$x,$y" "$expect" "$got" "$wfp" \
    "$([ "$got" = "$expect" ] && echo ok || echo differs)" >>"$matrix"
  log "click $hit/$label ($x,$y): expected $expect, got $got, WindowFromPoint=$wfp"
}
cell() { awk -F'\t' -v h="$1" -v c="$2" -v k="$3" '$1 == h && $2 == c {print $k}' "$matrix"; }
got() { cell "$1" "$2" 5; }
case_ok() { [ "$(cell "$1" "$2" 7)" = ok ]; }
expected() { cell "$1" "$2" 4; }

# Panel geometry in screen coordinates, from the overlay's latest status.
geometry() {
  local s
  s=$(status)
  mon_x=$(jq '.monitor.rect[0]' <<<"$s")
  mon_y=$(jq '.monitor.rect[1]' <<<"$s")
  read -r px py pw ph < <(jq -r '.panel | @tsv' <<<"$s")
  read -r gx gy gw gh < <(jq -r '.grip_rect | @tsv' <<<"$s")
  px=$((px + mon_x)) py=$((py + mon_y)) gx=$((gx + mon_x)) gy=$((gy + mon_y))
  body_x=$((px + pw / 2)) body_y=$((py + ph - ph / 4)) # panel body, under the text
  grip_x=$((gx + gw / 2)) grip_y=$((gy + gh / 2))
  bg_x=$((px + 15)) bg_y=$((py + ph - 12)) # bare panel background, bottom-left
  away_x=$((px + pw / 2)) away_y=$((py - 250)) # transparent area above the panel
  log "geometry: panel $px,$py ${pw}x$ph grip $gx,$gy ${gw}x$gh body $body_x,$body_y bg $bg_x,$bg_y away $away_x,$away_y"
}

# Focus, from the game's own log after line FROM.
game_lost_focus() { # LOG FROM
  tail -n +"$2" "$1" | jq -e -s '[.[] | select((.event == "foreground" and .self == false)
     or (.event == "activate" and .state == "inactive") or .event == "killfocus"
     or (.event == "ncactivate" and .active == false) or (.event == "activateapp" and .active == false))] | length > 0'
}
kept_focus() { ! game_lost_focus "$@"; }
never_to_overlay() { # LOG: no foreground change or activation ever went to an overlay window
  jq -e -s '[.[] | select(.event == "foreground" or .event == "activate" or .event == "killfocus")
     | (.fg // .other // .to // {}) | .title // ""] | all(test("^iwannaread") | not)' "$1"
}
count_of() { status | jq -r '.counts' | sed -n "s/.*[{,] $1: \([0-9]*\).*/\1/p"; }
never_activated() { [ "$(count_of activate)" = 0 ] && [ "$(count_of setfocus)" = 0 ] && [ "$(count_of keydown)" = 0 ]; }
typed_since() { tail -n +"$2" "$1" | jq -r 'select(.event == "char") | .ch' | tr -d '\n'; }
fg_self_on_input() { tail -n +"$2" "$1" | jq -e -s '[.[] | select(.event == "click" or .event == "key") | .fg_self] | length > 0 and all'; }
log_has() { tail -n +"$2" "$1" | jq -e -s "[.[] | select($3)] | length > 0"; } # LOG FROM FILTER

log "sandbox pid $$, variant $S6_VARIANT, DISPLAY=$DISPLAY, net $(ip -br addr | tr -s ' ' | paste -sd ';')"

# 1. The X server.
case $S6_VARIANT in
xvfb)
  Xvfb ":$HW_DISPLAY" -screen 0 1280x800x24 -nolisten tcp >"$run/xserver.log" 2>&1 &
  wait_for 20 "Xvfb $DISPLAY" xwininfo -root || fail "no X server"
  Xvfb -version >"$run/xserver-version.txt" 2>&1
  ;;
multi)
  # Xvfb has one RandR output, and without RandR Wine 11 puts every Xinerama
  # head at 0,0 with the primary's size. The dummy driver has 16 RandR
  # outputs; two are enabled side by side.
  Xorg ":$HW_DISPLAY" -config "$S6_SPIKE/scripts/xorg-dummy.conf" \
    -modulepath "$S6_XORG/lib/xorg/modules,$S6_DUMMY/lib/xorg/modules" \
    -logfile "$run/xorg.log" -nolisten tcp -noreset -novtswitch -sharevts >"$run/xserver.log" 2>&1 &
  wait_for 30 "Xorg (dummy) $DISPLAY" xwininfo -root || fail "no X server"
  Xorg -version >"$run/xserver-version.txt" 2>&1
  xrandr --addmode DUMMY1 1024x768
  xrandr --output DUMMY0 --mode 1280x800 --pos 0x0 --primary --output DUMMY1 --mode 1024x768 --pos 1280x0
  xrandr --listmonitors >"$run/xrandr-monitors.txt" 2>&1
  ;;
esac
xdpyinfo >"$run/xdpyinfo.txt" 2>&1
read -r root_w root_h < <(xwininfo -root | awk '/Width:/ {w=$2} /Height:/ {h=$2} END {print w, h}')
park_x=$((root_w - 2)) park_y=$((root_h - 2))
park

# 2. A fresh prefix. No virtual desktop: one X window per top-level window,
# and no window manager, so Wine itself does all the window management.
wine --version >"$run/wine-version.txt" 2>&1
wineboot -i >"$run/wine-setup.log" 2>&1
wineserver -w
ln -sf "$IWR_FONT_REGULAR" "$WINEPREFIX/drive_c/windows/Fonts/NotoSansCJK-Regular.ttc"
mkdir -p "$app"
cp "$S6_BIN"/iwr-w32-{overlay,game,probe}.exe "$app/"
log "prefix ready: $(cat "$run/wine-version.txt")"

if [ "$S6_VARIANT" = xvfb ]; then
  game_log=$run/game-GAME.jsonl
  # 3. The game: a borderless WS_POPUP covering the monitor, foreground.
  start_game GAME --fullscreen || fail "the game did not start"
  sleep 1
  probe "$run/monitors.json" monitors
  probe "$run/fg-0.json" fg
  check "Wine reports one 1280x800 monitor at 96 DPI; Per-Monitor V2 accepted" \
    jq -e '.per_monitor_v2 and (.monitors | length == 1) and .monitors[0].rect == [0,0,1280,800] and .monitors[0].dpi == [96,96]' "$run/monitors.json"
  check "the game is a borderless monitor-sized WS_POPUP" jq -e 'select(.event == "window_created") | .rect == [0,0,1280,800] and .fullscreen' "$game_log"
  check "the game is the foreground window" jq -e '.fg.title == "GAME"' "$run/fg-0.json"
  shot 01-game-only

  # 4. The overlay: Reading mode, the grip as input region, the split strategy.
  g_mark=$(($(wc -l <"$game_log") + 1))
  start_overlay --hit split --affinity exclude --reassert none || fail "the overlay did not start"
  sleep 1.5
  geometry
  park
  sleep 0.5
  shot 02-reading-no-compositor
  check "overlay extended styles: LAYERED TRANSPARENT TOPMOST NOACTIVATE TOOLWINDOW" \
    jq_status '.ex_style == ["LAYERED","TRANSPARENT","TOPMOST","NOACTIVATE","TOOLWINDOW"]'
  check "overlay style is WS_POPUP|WS_VISIBLE|WS_CLIPSIBLINGS (0x94000000)" jq_status '.style == "0x94000000"'
  check "the overlay covers its monitor (one surface per output)" jq_status '.window_rect == [0,0,1280,800]'
  check "the overlay runs Per-Monitor V2 DPI aware (thread awareness 2)" \
    jq -e 'select(.event == "start") | .set_ok and .thread_awareness == 2' "$run/overlay.jsonl"
  # Without a compositing manager Wine still cuts alpha-0 pixels out (an X
  # bounding shape built from the alpha), but draws the rest opaque.
  p_out=$(pixel "$run/shots/02-reading-no-compositor.png" "$away_x" "$away_y")
  p_bg=$(pixel "$run/shots/02-reading-no-compositor.png" "$bg_x" "$bg_y")
  info "no compositing manager: transparent area $p_out, panel background $p_bg (the premultiplied 8,8,14, unblended)"
  check "wine: with no compositing manager, alpha-0 pixels show the game (X shape) and alpha 180 is drawn opaque" \
    eval 'near "$p_out" 40,120,200 0 && near "$p_bg" 8,8,14 2'

  # 5. A compositing manager, standing in for DWM.
  xcompmgr >"$run/xcompmgr.log" 2>&1 &
  sleep 2
  park
  shot 03-reading
  r=$run/shots/03-reading.png
  p_out=$(pixel "$r" "$away_x" "$away_y")
  p_bg=$(pixel "$r" "$bg_x" "$bg_y")
  p_grip=$(pixel "$r" $((gx + 2)) $((gy + 2)))
  text_max=$(magick "$r" -crop "$((pw / 2))x$((ph / 3))+$((px + pw / 4))+$((py + ph / 3))" -colorspace gray -format "%[fx:round(255*maxima)]" info:)
  info "composited: transparent area $p_out, panel background $p_bg (expected 20,43,73), grip $p_grip (expected 234,138,20), brightest text pixel $text_max"
  check "per-pixel alpha: the game shows unchanged through the transparent area (40,120,200)" near "$p_out" 40,120,200 0
  check "per-pixel alpha: the panel background is the alpha-180 blend over the game (20,43,73 +-3)" near "$p_bg" 20,43,73 3
  check "per-pixel alpha: the grip is the alpha-230 blend (234,138,20 +-3)" near "$p_grip" 234,138,20 3
  check "the translation text is drawn (white pixels in the panel)" test "$text_max" -ge 240
  probe "$run/windows-start.json" windows
  check "Win32 z-order: the overlay is above the game" above "$run/windows-start.json" iwannaread-overlay GAME
  # How Wine realizes it on X: a 32-bit ARGB window, a bounding shape from the alpha.
  ov_xid=$(xwininfo -root -tree | awk '$2 == "\"iwannaread-overlay\":" {print $1; exit}')
  {
    echo "# xwininfo -root -tree"
    xwininfo -root -tree
    echo "# xwininfo -shape -id $ov_xid (the overlay)"
    xwininfo -shape -id "$ov_xid"
    echo "# xprop -id $ov_xid"
    xprop -id "$ov_xid"
  } >"$run/x11-windows.txt" 2>&1
  check "wine: the overlay's X window is 32-bit ARGB with a bounding shape (alpha-0 pixels cut out)" \
    eval 'grep -q "Depth: 32" "$run/x11-windows.txt" && grep -q "Window shape extents" "$run/x11-windows.txt"'
  check "starting the overlay did not move the foreground, activation or focus" kept_focus "$game_log" "$g_mark"

  # 6. Display affinity: Wine's SetWindowDisplayAffinity is a stub.
  check "wine: SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) returns FALSE with ERROR_NOT_ENOUGH_MEMORY (stub)" \
    jq -e 'select(.event == "affinity") | .requested == "exclude" and .set_ok == false and .last_error == 8' "$run/overlay.jsonl"
  check "wine: GetWindowDisplayAffinity reports WDA_NONE" jq -e 'select(.event == "affinity") | .get_ok and .get_value == 0' "$run/overlay.jsonl"
  probe "$run/gdi-pixels.json" pixels "$bg_x,$bg_y" "$away_x,$away_y"
  probe "$run/gdi-capture.json" capture 0 0 1280 800 "Z:$run/gdi-capture.bmp"
  magick "$run/gdi-capture.bmp" "$run/shots/04-gdi-capture.png" 2>>"$run/import.log"
  gdi_plain=$(jq -r '.pixels[0].bitblt | join(",")' "$run/gdi-pixels.json")
  gdi_cblt=$(jq -r '.pixels[0].captureblt | join(",")' "$run/gdi-pixels.json")
  check "wine: a GDI screen capture (BitBlt with and without CAPTUREBLT) contains the overlay" \
    eval 'near "$gdi_plain" 20,43,73 3 && near "$gdi_cblt" 20,43,73 3'

  # 7. The input region: five hit-testing strategies, in Reading (grip) and Arrange (panel).
  printf 'strategy\tcase\tpoint\texpected\tgot\tWindowFromPoint\tresult\n' >"$matrix"
  g_mark=$(($(wc -l <"$game_log") + 1))
  for hit in alpha nchittest poll llhook split; do
    ctl hit "$hit" && ctl read || fail "ctl hit $hit"
    click_case reading-panel-body "$body_x" "$body_y" game
    click_case reading-transparent "$away_x" "$away_y" game
    click_case reading-grip "$grip_x" "$grip_y" overlay
    click_case reading-grip-race "$grip_x" "$grip_y" overlay race
    click_case reading-body-race "$body_x" "$body_y" game race
    ctl arrange
    click_case arrange-panel "$body_x" "$body_y" overlay
    click_case arrange-outside "$away_x" "$away_y" game
    # Drag the panel 200 px up by its body, then put it back.
    xdotool mousemove $((body_x - 200)) "$body_y" sleep 0.3 mousemove $((body_x - 199)) "$body_y" sleep 0.3 mousedown 1 sleep 0.2
    for dy in 20 50 80 120 160 190 200; do xdotool mousemove $((body_x - 199)) $((body_y - dy)) sleep 0.05; done
    xdotool sleep 0.2 mouseup 1 sleep 0.5
    jq -c 'select(.event == "drag_end")' "$run/overlay.jsonl" | tail -n1 >"$run/drag-$hit.json"
    if [ "$hit" = split ]; then
      park
      sleep 0.3
      shot 05-arrange-dragged
    fi
    ctl panel $((px - mon_x)) $((py - mon_y)) "$pw" "$ph"
    ctl read
    park
  done
  column -t -s $'\t' "$matrix" >"$run/hit-matrix.txt"
  for c in reading-panel-body reading-transparent reading-grip reading-grip-race reading-body-race arrange-panel arrange-outside; do
    check "split: $c reaches the $(expected split $c)" case_ok split "$c"
  done
  check "split: WindowFromPoint is the input window at the grip and the game at the panel body" \
    eval '[ "$(cell split reading-grip 6)" = iwannaread-overlay-input ] && [ "$(cell split reading-panel-body 6)" = GAME ]'
  for h in poll llhook; do
    check "$h: every click after the pointer rested reaches the right window (5 cases)" \
      eval "case_ok $h reading-panel-body && case_ok $h reading-transparent && case_ok $h reading-grip && case_ok $h arrange-panel && case_ok $h arrange-outside"
    info "$h: clicks right after jumping onto the grip went to: $(got $h reading-grip-race) (the WS_EX_TRANSPARENT toggle races Wine's X-level input routing)"
  done
  check "alpha: alpha-0 pixels let clicks through to the game, in both modes" \
    eval '[ "$(got alpha reading-transparent)" = game ] && [ "$(got alpha arrange-outside)" = game ]'
  check "alpha: the visible panel takes clicks in Reading mode (it cannot be visible and click-through)" \
    test "$(got alpha reading-panel-body)" = overlay
  check "wine: nchittest: HTTRANSPARENT over another process's window drops the click (nobody gets it)" \
    test "$(got nchittest reading-panel-body)" = none
  for h in alpha nchittest poll llhook split; do
    check "$h: an Arrange-mode drag moved the panel 200 px up" jq -e --argjson y $((py - mon_y - 200)) '.panel[1] == $y' "$run/drag-$h.json"
  done
  info "new owned input windows created below their owner (Win32 z-order), per creation: $(jq -c -s '[.[] | select(.event == "input_window") | .created_below_owner]' "$run/overlay.jsonl")"
  check "after an explicit SetWindowPos(HWND_TOPMOST), every input window is above the visual surface" \
    jq -e -s '[.[] | select(.event == "input_window") | .below_owner_after_raise] | length > 0 and all(. == false)' "$run/overlay.jsonl"
  info "API requirement met, per strategy (7 cases):$(for h in alpha nchittest poll llhook split; do printf '%s %s/7; ' "$h" "$(awk -F'\t' -v h=$h '$1 == h && $7 == "ok"' "$matrix" | wc -l)"; done)"

  # 8. Focus never moved, and keys still reach the game.
  hit=split
  ctl arrange
  click_case arrange-panel-before-typing "$body_x" "$body_y" overlay
  k_mark=$(($(wc -l <"$game_log") + 1))
  xdotool mousemove "$away_x" "$away_y" sleep 0.3 type --delay 80 s6win
  sleep 1
  check "keys typed right after clicking the overlay reach the game" test "$(typed_since "$game_log" "$k_mark")" = s6win
  # With no window manager the X focus is PointerRoot: X sends a key to the X
  # window under the pointer, and wineserver queues it on that window's
  # thread (server/queue.c, queue_hardware_message), whose focus is empty
  # because the overlay is never activated: the key is dropped. Windows sends
  # keys to the foreground thread. A window manager focuses the active
  # window's X window, which xdotool windowfocus stands in for.
  k_mark=$(($(wc -l <"$game_log") + 1))
  xdotool mousemove "$body_x" "$body_y" sleep 0.3 type --delay 80 lost
  sleep 1
  info "X input focus with no window manager: $(xdotool getwindowfocus 2>&1 | head -n1)"
  check "wine: with PointerRoot X focus, keys typed with the pointer over the overlay's input window are dropped" \
    test -z "$(typed_since "$game_log" "$k_mark")"
  game_xid=$(xwininfo -root -tree | awk '$2 == "\"GAME\":" {print $1; exit}')
  xdotool windowfocus "$game_xid"
  k_mark=$(($(wc -l <"$game_log") + 1))
  xdotool mousemove "$body_x" "$body_y" sleep 0.3 type --delay 80 kept
  sleep 1
  check "with X focus on the game's X window (as a window manager sets it), keys typed over the overlay reach the game" \
    test "$(typed_since "$game_log" "$k_mark")" = kept
  ctl read
  ctl status
  check "the game never lost foreground, activation or focus during all clicks, drags and keys" kept_focus "$game_log" "$g_mark"
  check "the overlay was never activated, focused or sent a key (activate, setfocus, keydown = 0)" never_activated
  check "WM_MOUSEACTIVATE was answered MA_NOACTIVATE on the overlay's clicks" test "$(count_of mouseactivate)" -gt 0
  check "every game click and key logged GetForegroundWindow() == the game" fg_self_on_input "$game_log" "$g_mark"
  info "overlay counters: $(status | jq -r '.counts')"

  # 9. Topmost.
  probe "$run/windows-after-clicks.json" windows
  check "after all those game clicks the overlay is still above the game (Win32 z-order)" \
    above "$run/windows-after-clicks.json" iwannaread-overlay GAME
  park
  shot 06-after-clicks
  check "and on screen: the panel background pixel is still the blend" pixel_near "$run/shots/06-after-clicks.png" "$bg_x" "$bg_y" 20,43,73 3
  # A game that is itself WS_EX_TOPMOST, started after the overlay, no re-assertion.
  ctl reassert none
  start_game GAME2 --fullscreen --topmost --color 200,60,40 || fail "GAME2"
  sleep 1.5
  probe "$run/windows-topmost-game.json" windows
  check "a later WS_EX_TOPMOST game that activates goes above the overlay (same band, Windows semantics)" \
    above "$run/windows-topmost-game.json" GAME2 iwannaread-overlay
  park
  shot 07-topmost-game-covers
  kill_game GAME2
  sleep 2
  probe "$run/fg-after-game2.json" fg
  check "when that game exits, the foreground does not go to the overlay" jq -e '(.fg.title // "") | test("^iwannaread") | not' "$run/fg-after-game2.json"
  # Re-assertion on EVENT_SYSTEM_FOREGROUND alone: the event arrives during
  # the game's activation, which can still raise the game after our raise.
  ctl reassert event
  w_mark=$(($(wc -l <"$run/overlay.jsonl") + 1))
  start_game GAME2b --fullscreen --topmost --color 200,60,40 || fail "GAME2b"
  sleep 1.5
  probe "$run/windows-event-only.json" windows
  check "SetWinEventHook(EVENT_SYSTEM_FOREGROUND) fires under Wine when the topmost game activates" \
    log_has "$run/overlay.jsonl" "$w_mark" '.event == "winevent_foreground" and .hwnd.title == "GAME2b"'
  check "the overlay raises itself (HWND_TOPMOST) on that event" \
    log_has "$run/overlay.jsonl" "$w_mark" '.event == "raise" and .why == "foreground event"'
  info "event-only re-assertion, 1.5 s later: overlay $(above "$run/windows-event-only.json" iwannaread-overlay GAME2b && echo above || echo below) GAME2b (racy: the game's activation may raise it after the event)"
  kill_game GAME2b
  sleep 1.5
  # Event plus the 250 ms z-order check: the combination the backend needs.
  ctl reassert both
  w_mark=$(($(wc -l <"$run/overlay.jsonl") + 1))
  start_game GAME2c --fullscreen --topmost --color 200,60,40 || fail "GAME2c"
  sleep 1.5
  probe "$run/windows-reasserted.json" windows
  check "event + 250 ms z-order check: the overlay is back above the topmost game (Win32 z-order)" \
    above "$run/windows-reasserted.json" iwannaread-overlay GAME2c
  check "and the grip's input window is above the topmost game too" \
    above "$run/windows-reasserted.json" iwannaread-overlay-input GAME2c
  probe "$run/wfp-reasserted.json" point "$grip_x" "$grip_y"
  check "WindowFromPoint at the grip agrees: the overlay's input window" jq -e '.window.title == "iwannaread-overlay-input"' "$run/wfp-reasserted.json"
  info "raises after GAME2c started: $(tail -n +"$w_mark" "$run/overlay.jsonl" | jq -c -s '[.[] | select(.event == "raise") | .why]')"
  park
  shot 08-reasserted-x-stacking
  p=$(pixel "$run/shots/08-reasserted-x-stacking.png" "$bg_x" "$bg_y")
  info "after the re-assertion the screen shows $p at the panel (the topmost game's red is 200,60,40)"
  check "wine: with no window manager, the X stacking does not follow that re-raise (winex11 restacks only a new top window, once)" \
    near "$p" 200,60,40 0
  kill_game GAME2c
  sleep 1.5


  probe "$run/fg-after-topmost-games.json" fg
  info "foreground after the topmost games exited: $(jq -c '.fg' "$run/fg-after-topmost-games.json") (Wine activates no other window)"

  # 10. Is the MA_NOACTIVATE answer needed? Click the game to activate it
  # again, then let DefWindowProc answer WM_MOUSEACTIVATE and click the overlay.
  xdotool mousemove "$away_x" "$away_y" sleep 0.3 click 1 sleep 0.8
  probe "$run/fg-before-defwindowproc.json" fg
  check "a click on the game makes it the foreground window again" jq -e '.fg.title == "GAME"' "$run/fg-before-defwindowproc.json"
  check "up to here, no foreground change or activation in the game's log went to an overlay window" never_to_overlay "$game_log"
  f_mark=$(($(wc -l <"$game_log") + 1))
  ctl mouseactivate default
  ctl arrange
  hit=split-defwindowproc
  click_case arrange-panel "$body_x" "$body_y" overlay
  probe "$run/fg-defwindowproc.json" fg
  check "wine: with DefWindowProc answering WM_MOUSEACTIVATE (MA_ACTIVATE), a click activates the overlay despite WS_EX_NOACTIVATE" \
    eval 'jq -e ".fg.title | test(\"^iwannaread\")" "$run/fg-defwindowproc.json" && game_lost_focus "$game_log" "$f_mark"'
  ctl mouseactivate noactivate
  ctl read
  park

  # 11. Click the game to activate it again, then quit the overlay.
  xdotool mousemove "$away_x" "$away_y" sleep 0.3 click 1 sleep 0.8
  ctl quit
  sleep 1.5
  probe "$run/fg-end.json" fg
  check "after a click on the game and the overlay quitting, the game is the foreground window" jq -e '.fg.title == "GAME"' "$run/fg-end.json"
  park
  shot 09-final
fi

if [ "$S6_VARIANT" = multi ]; then
  xcompmgr >"$run/xcompmgr.log" 2>&1 &
  sleep 1
  probe "$run/monitors.json" monitors
  check "Wine reports both RandR outputs: DISPLAY1 1280x800 at 0,0 (primary), DISPLAY2 1024x768 at 1280,0" \
    jq -e '(.monitors | length == 2) and .monitors[0].rect == [0,0,1280,800] and .monitors[0].primary and .monitors[1].rect == [1280,0,1024,768] and .monitors[1].device == "\\\\.\\DISPLAY2"' "$run/monitors.json"
  # A game on each monitor; the one on the second monitor starts last (foreground).
  start_game GAME-M0 --fullscreen --monitor 0 --color 40,160,90 || fail "GAME-M0"
  start_game GAME-M1 --fullscreen --monitor 1 || fail "GAME-M1"
  game_log=$run/game-GAME-M1.jsonl
  sleep 1
  probe "$run/fg-0.json" fg
  check "GAME-M1, on the second monitor, is the foreground window" jq -e '.fg.title == "GAME-M1"' "$run/fg-0.json"
  g_mark=$(($(wc -l <"$game_log") + 1))
  start_overlay --monitor active --hit split --affinity exclude --reassert none || fail "the overlay did not start"
  sleep 1.5
  geometry
  park
  shot 10-active-monitor
  check "--monitor active picks the foreground game's monitor (DISPLAY2) and covers it" \
    jq_status '.monitor.device == "\\\\.\\DISPLAY2" and .window_rect == [1280,0,1024,768]'
  check "the panel is drawn on the second monitor, blended over its game (20,43,73 +-3)" \
    pixel_near "$run/shots/10-active-monitor.png" "$bg_x" "$bg_y" 20,43,73 3
  printf 'strategy\tcase\tpoint\texpected\tgot\tWindowFromPoint\tresult\n' >"$matrix"
  hit=split
  click_case m1-reading-panel-body "$body_x" "$body_y" game
  click_case m1-reading-grip "$grip_x" "$grip_y" overlay
  ctl arrange
  click_case m1-arrange-panel "$body_x" "$body_y" overlay
  click_case m1-arrange-outside "$away_x" "$away_y" game
  ctl read
  park
  for c in m1-reading-panel-body m1-reading-grip m1-arrange-panel m1-arrange-outside; do
    check "second monitor, split: $c reaches the $(expected split $c)" case_ok split "$c"
  done
  # Move the same window to the other monitor, then back by device name.
  ctl monitor 0
  sleep 0.5
  geometry
  park
  shot 11-moved-to-monitor-0
  check "ctl monitor 0 moves the same HWND to DISPLAY1 (window rect 0,0 1280x800)" jq_status '.window_rect == [0,0,1280,800]'
  check "the panel is now over GAME-M0 (blend 20,55,40 +-3)" pixel_near "$run/shots/11-moved-to-monitor-0.png" "$bg_x" "$bg_y" 20,55,40 3
  game_log=$run/game-GAME-M0.jsonl
  click_case m0-reading-panel-body "$body_x" "$body_y" game
  click_case m0-reading-grip "$grip_x" "$grip_y" overlay
  game_log=$run/game-GAME-M1.jsonl
  check "on DISPLAY1 the panel body passes clicks to GAME-M0 and the grip's input window moved along" \
    eval 'case_ok split m0-reading-panel-body && case_ok split m0-reading-grip'
  ctl monitor '\\.\DISPLAY2'
  sleep 0.5
  check "ctl monitor \\\\.\\DISPLAY2 (by device name) moves it back" jq_status '.window_rect == [1280,0,1024,768]'
  info "GAME-M1 lost the foreground to GAME-M0 when GAME-M0 was clicked (expected); never to the overlay:"
  check "no foreground change or activation in either game's log went to an overlay window" \
    eval 'never_to_overlay "$run/game-GAME-M0.jsonl" && never_to_overlay "$run/game-GAME-M1.jsonl"'
  check "the overlay was never activated, focused or sent a key" never_activated
  info "WM_DPICHANGED: not testable here; Wine gives every monitor the same DPI (one X server)"

  # 150% scaling: LogPixels 144, everything restarted.
  ctl quit
  wineserver -k
  sleep 1
  wine reg add 'HKCU\Control Panel\Desktop' /v LogPixels /t REG_DWORD /d 144 /f >>"$run/wine-setup.log" 2>&1
  wineserver -k
  sleep 1
  mv "$run/overlay.jsonl" "$run/overlay-96dpi.jsonl"
  probe "$run/monitors-144.json" monitors
  probe "$run/monitors-144-unaware.json" --unaware monitors
  check "at LogPixels 144 a Per-Monitor V2 process sees 144 DPI on both monitors and physical rects" \
    jq -e '.system_dpi == 144 and ([.monitors[].dpi] == [[144,144],[144,144]]) and .monitors[1].rect == [1280,0,1024,768]' "$run/monitors-144.json"
  check "a DPI-unaware process sees virtualized rects (853x533; 683x512 at 853,0)" \
    jq -e '.monitors[0].rect == [0,0,853,533] and .monitors[1].rect == [853,0,683,512]' "$run/monitors-144-unaware.json"
  start_game GAME-M0-144 --fullscreen --monitor 0 --color 40,160,90 || fail "GAME-M0 at 144"
  start_game GAME-M1-144 --fullscreen --monitor 1 || fail "GAME-M1 at 144"
  game_log=$run/game-GAME-M1-144.jsonl
  start_overlay --monitor active --hit split --affinity none --reassert none || fail "overlay at 144"
  sleep 1.5
  geometry
  park
  shot 12-dpi-144
  check "at 144 DPI the overlay scales panel and grip by 1.5 (panel height 255, grip 54)" \
    jq_status '[.dpi, .dpi_for_window, .panel[3], .grip_rect[2]] == [144,144,255,54]'
  hit=split-144dpi
  click_case reading-panel-body "$body_x" "$body_y" game
  click_case reading-grip "$grip_x" "$grip_y" overlay
  check "at 144 DPI the panel body is click-through and the grip takes the click" \
    eval 'case_ok split-144dpi reading-panel-body && case_ok split-144dpi reading-grip'
  column -t -s $'\t' "$matrix" >"$run/hit-matrix.txt"
fi

wineserver -k
log "done"
