#!/usr/bin/env bash
# The iwr-bus tray item in a real tray host: waybar's tray module (its own
# StatusNotifierWatcher and host) on the harness's headless sway, private bus,
# no system bus. From the repo root:
#
#   nix develop -c scripts/e2e/bus-tray-waybar.sh [number=192] [out=docs/verification/phase1/bus]
#
# Asserts: the item registers with waybar's watcher; its icon is drawn in the
# bar (pixel probe for the icon's blue); a left click on it reaches the app as
# Activate; a right click opens the dbusmenu as a GTK menu (screenshot diff);
# Down+Enter in that menu delivers Arrange and Up+Enter delivers Quit; after
# Quit the icon is gone from the bar. Input is iwr-wl-input's persistent
# virtual pointer and keyboard.
#
# Evidence (prefix bus-tray-waybar-): screenshots and 4x zooms of the bar, the
# menu, the app's JSON log, waybar's log and a dbus-monitor trace of the SNI
# and dbusmenu traffic.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:-192}
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${2:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=bus-tray-waybar
rm -f "$out/$P"-*
work=$repo/.cache/$P-$num
state=$work/state
rm -rf "$work"; mkdir -p "$state" "$work/waybar"
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }
fails=0
check() {
  local name=$1; shift
  if "$@"; then note "PASS $name"; else note "FAIL $name"; fails=$((fails + 1)); fi
}
jqt() { jq -e "$@" >/dev/null 2>&1; }
font=$(fc-match -f '%{file}' 'DejaVu Sans')

note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet || echo '+dirty')"
cargo build --workspace -q || exit 1
cargo build -q -p iwr-bus --example tray || exit 1
waybar=$(nix build --builders "" --no-link --print-out-paths nixpkgs#waybar 2>/dev/null | head -n1)/bin/waybar
note "waybar: $("$waybar" --version 2>&1 | head -n1) ($waybar)"

cat >"$work/waybar/config.jsonc" <<'JSON'
{
  "layer": "top",
  "position": "top",
  "height": 32,
  "modules-left": [],
  "modules-center": [],
  "modules-right": ["tray"],
  "tray": { "icon-size": 24, "spacing": 8 }
}
JSON
cat >"$work/waybar/style.css" <<'CSS'
* { font-family: "DejaVu Sans"; font-size: 13px; }
window#waybar { background: #f0f0f0; }
#tray { padding: 0 8px; }
CSS

pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  "$repo/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1
}
trap cleanup EXIT
"$repo/scripts/nested/session.sh" start sway "$num" "$state" >>"$work/harness.log" 2>&1 || { note "FATAL sway did not start (see $work/harness.log)"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt"$num") ;; *) note "FATAL refusing XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"; exit 2 ;; esac
case "$DBUS_SESSION_BUS_ADDRESS" in "" | *"/run/user/"*) note "FATAL refusing session bus"; exit 2 ;; esac
note "session: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR WAYLAND_DISPLAY=$WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"

dbus-monitor --session \
  "interface='org.kde.StatusNotifierWatcher'" \
  "interface='org.kde.StatusNotifierItem'" \
  "interface='com.canonical.dbusmenu'" \
  >"$out/$P-dbus-monitor.txt" 2>&1 &
pids+=($!)
sleep 0.3

# GTK must not reach for the accessibility bus or dconf; logs stay in files.
NO_AT_BRIDGE=1 GSETTINGS_BACKEND=memory GDK_BACKEND=wayland \
  "$waybar" -c "$work/waybar/config.jsonc" -s "$work/waybar/style.css" -l debug \
  >"$work/waybar.log" 2>&1 </dev/null &
pids+=($!)
has_name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner "string:$1" 2>/dev/null | grep -q 'boolean true'; }
for _ in $(seq 100); do has_name org.kde.StatusNotifierWatcher && break; sleep 0.1; done
check "waybar owns org.kde.StatusNotifierWatcher" has_name org.kde.StatusNotifierWatcher

# The persistent virtual pointer and keyboard.
mkfifo "$work/input.fifo"
sleep infinity >"$work/input.fifo" &
pids+=($!)
"$repo/target/debug/iwr-wl-input" 1280 800 <"$work/input.fifo" >"$work/input.log" 2>&1 &
pids+=($!)
send() { echo "$*" >"$work/input.fifo"; sleep 0.15; }
send "move 640 600"
shot() { grim "$out/$P-$1.png"; }
bar() { # bar <name>: the bar strip and a 4x zoom of its right end
  magick "$out/$P-$1.png" -crop 1280x32+0+0 +repage "$out/$P-$1-bar.png"
  magick "$out/$P-$1.png" -crop 200x32+1080+0 +repage -filter point -resize 400% "$out/$P-$1-zoom.png"
}
color_px() { # color_px <png> <color>: pixels of that colour (±6%) in the bar strip
  magick "$1" -crop 1280x32+0+0 +repage -fuzz 6% -fill black +opaque "$2" -fill white -opaque "$2" \
    -format '%[fx:mean*w*h]' info: | awk '{print int($1)}'
}
blue_px() { color_px "$1" 'rgb(37,99,235)'; } # the icon's tile; grey (110,110,120) when paused
blue_box() { # x y w h of the blue pixels in the bar strip
  magick "$1" -crop 1280x32+0+0 +repage -fuzz 6% -fill black +opaque 'rgb(37,99,235)' -fill white -opaque 'rgb(37,99,235)' \
    -bordercolor black -border 1 -format '%@' info: | awk -F'[x+]' '{print $3-1, $4-1, $1, $2}'
}

sleep 1
shot 00-bar-empty
check "the bar has no icon before the item exists" test "$(blue_px "$out/$P-00-bar-empty.png")" -lt 10

app=$out/$P-app.jsonl
"$repo/target/debug/examples/tray" --timeout 60 >"$app" 2>"$work/app.stderr" &
app_pid=$!
pids+=($app_pid)
for _ in $(seq 100); do jqt 'select(.event == "ready")' "$app" && break; sleep 0.1; done
check "the tray item started" jqt 'select(.event == "ready")' "$app"
items=$(dbus-send --session --print-reply --dest=org.kde.StatusNotifierWatcher /StatusNotifierWatcher \
  org.freedesktop.DBus.Properties.Get string:org.kde.StatusNotifierWatcher string:RegisteredStatusNotifierItems 2>&1)
echo "$items" >"$out/$P-registered-items.txt"
check "waybar's watcher lists the item" grep -q 'org.kde.StatusNotifierItem-' "$out/$P-registered-items.txt"

sleep 1.5
shot 01-icon
bar 01-icon
px=$(blue_px "$out/$P-01-icon.png")
note "  icon-blue pixels in the bar: $px"
check "the icon is drawn in the bar" test "$px" -gt 200
read -r ix iy iw ih <<<"$(blue_box "$out/$P-01-icon.png")"
note "  icon box: ${iw}x$ih at $ix,$iy"
cx=$((ix + iw / 2)); cy=$((iy + ih / 2))

# Left click: Activate.
send "move $cx $((cy + 2))"; send "move $cx $cy"; send click
for _ in $(seq 50); do jqt 'select(.event == "action" and .action == "Activate")' "$app" && break; sleep 0.1; done
check "a left click on the icon delivers Activate" jqt 'select(.event == "action" and .action == "Activate")' "$app"

# Right click: the menu. sway does not route the virtual keyboard into
# waybar's GTK popup, so the menu is driven with the pointer, like a user.
open_menu() { send "move $cx $((cy + 2))"; send "move $cx $cy"; send rclick; sleep 1; }
want() {
  for _ in $(seq 50); do jqt "select(.event == \"action\" and .action == \"$1\")" "$app" && return 0; sleep 0.1; done
  return 1
}
open_menu
shot 02-menu
diff=$(magick compare -metric AE -fuzz 3% "$out/$P-01-icon.png" "$out/$P-02-menu.png" null: 2>&1 | awk '{print int($1)}')
note "  pixels changed by the right click: $diff"
check "a right click opens the menu" test "$diff" -gt 2000
magick "$out/$P-01-icon.png" "$out/$P-02-menu.png" -compose difference -composite -threshold 5% \
  -format '%@' info: >"$work/menu-box.txt" 2>/dev/null
mbox=$(cat "$work/menu-box.txt"); mw=${mbox%%x*}; rest=${mbox#*x}; mh=${rest%%+*}; mx=$(cut -d+ -f2 <<<"$mbox"); my=$(cut -d+ -f3 <<<"$mbox")
note "  menu box: ${mw}x$mh at $mx,$my"
check "the menu box is plausible for four items" test "$mh" -ge 90 -a "$mh" -le 140 -a "$mw" -ge 80
zoom_menu() {
  magick "$out/$P-$1.png" -crop "$((mw + 40))x$((mh + 40))+$((mx > 20 ? mx - 20 : 0))+0" +repage \
    -filter point -resize 200% "$out/$P-$1-zoom.png"
}
zoom_menu 02-menu
# Row centres below the menu's top edge, measured on 02-menu-zoom.png:
# Arrange 18, Settings 42, Pause 67, (separator), Quit 93.
pick() {
  local x=$((mx + mw / 2)) y=$((my + $1))
  send "move $x $((y + 2))"; send "move $x $y"; sleep 0.2; send click; sleep 0.3
}
pick 18
check "menu: Arrange is delivered" want "Arrange"
open_menu; pick 42
check "menu: Settings is delivered" want "Settings"
open_menu; pick 67
check "menu: Pause is delivered as paused=true" want "Pause { paused: true }"
send "move 640 600"
sleep 1.5
shot 03-paused
bar 03-paused
grey=$(color_px "$out/$P-03-paused.png" 'rgb(110,110,120)')
note "  paused icon: grey pixels $grey, blue pixels $(blue_px "$out/$P-03-paused.png")"
check "the icon turns grey while paused (NewIcon reached the host)" test "$grey" -gt 200 -a "$(blue_px "$out/$P-03-paused.png")" -lt 10
open_menu
shot 04-menu-paused
zoom_menu 04-menu-paused
pick 93
check "menu: Quit is delivered" want "Quit"
wait "$app_pid"; rc=$?
check "the app exits 0 after Quit" test "$rc" -eq 0
send "move 640 600"
sleep 1.5
shot 05-after-quit
bar 05-after-quit
check "the icon left the bar with the app" test "$(color_px "$out/$P-05-after-quit.png" 'rgb(110,110,120)')" -lt 10 -a "$(blue_px "$out/$P-05-after-quit.png")" -lt 10

grep -iE 'tray|sni|item|watcher|dbusmenu|error|warn' "$work/waybar.log" | grep -v '^$' >"$out/$P-waybar.log" || true
check "trace shows RegisterStatusNotifierItem, Activate and dbusmenu Event" \
  bash -c "grep -q 'member=RegisterStatusNotifierItem' '$out/$P-dbus-monitor.txt' && grep -q 'member=Activate' '$out/$P-dbus-monitor.txt' && grep -q 'member=Event' '$out/$P-dbus-monitor.txt'"
# Label the evidence images.
for f in 01-icon-zoom 03-paused-zoom 05-after-quit-zoom; do
  [ -f "$out/$P-$f.png" ] && magick "$out/$P-$f.png" -gravity south -background white -splice 0x22 -font "$font" -pointsize 14 \
    -annotate +0+3 "waybar tray, 4x: $f" "$out/$P-$f.png"
done

magick montage -font "$font" -label '%f' "$out/$P-01-icon-zoom.png" "$out/$P-02-menu-zoom.png" \
  "$out/$P-03-paused-zoom.png" "$out/$P-04-menu-paused-zoom.png" "$out/$P-05-after-quit-zoom.png" \
  "$out/$P-01-icon.png" -tile 2x3 -geometry 600x300+6+6 "$out/$P-overview.png"

cleanup; trap - EXIT
sleep 1
if left=$("$repo/scripts/e2e/leftovers.sh" "/tmp/claude-1000/iwr-rt$num"); then
  note "PASS no process left in the session"
else
  note "FAIL processes left: $left"; fails=$((fails + 1))
fi
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
