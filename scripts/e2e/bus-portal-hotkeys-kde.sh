#!/usr/bin/env bash
# GlobalShortcuts portal hotkeys (iwr-bus PortalHotkeys) on real KDE, in an
# isolated session: KWin --virtual with xdg-desktop-portal-kde on a private
# bus, no system bus. From the repo root:
#
#   nix develop -c scripts/e2e/bus-portal-hotkeys-kde.sh [number=190] [out=docs/verification/phase1/bus]
#
# Steps, each asserted:
#   1. detect_provider picks the portal (GlobalShortcuts version from KDE).
#   2. A first BindShortcuts opens KDE's "Global Shortcuts Requested" dialog;
#      an injected click on OK (org_kde_kwin_fake_input) accepts it.
#   3. Ctrl+Alt+Y and Ctrl+Alt+Shift+R, typed through the same fake input
#      device, each produce an Activated signal with the right shortcut id;
#      Ctrl+Alt+U (not bound) produces none.
#   4. A second process binds the same shortcuts with no dialog (KDE binds
#      "returning" shortcuts silently), re-registers in a fresh session (also
#      silent), and Ctrl+Alt+Y fires again.
#
# The stimulus "game" (tools/stimulus) is the focused window throughout, as in
# real use: its input log shows KWin consumed the bound combos (the game never
# sees their letter key) while the unbound Ctrl+Alt+U reached it.
#
# Evidence (prefix bus-portal-kde-): screenshots of the dialog and after OK,
# both runs' JSON logs, a dbus-monitor trace of the portal traffic, the
# backend's log lines, KWin's kglobalshortcutsrc entry, and a summary.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:-190}
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${2:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=bus-portal-kde
rm -f "$out/$P"-*
pp=$repo/spikes/capture/portal-persist/scripts
work=$repo/.cache/$P-$num
state=$work/state; persist=$work/persist
rm -rf "$work"; mkdir -p "$state" "$persist/data/applications"
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }
fails=0
check() { # check <name> <command...>
  local name=$1; shift
  if "$@"; then note "PASS $name"; else note "FAIL $name"; fails=$((fails + 1)); fi
}

app_id=io.github.iwannaread.HotkeyTest
example=$repo/target/debug/examples/portal_hotkeys
binds=(--bind "toggle-arrange=Ctrl+Alt+Y=Enter or leave Arrange" --bind "reread=Ctrl+Alt+Shift+R=Read the text again")

note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet || echo '+dirty')"
note "loadavg $(cat /proc/loadavg)"
cargo build --workspace -q || exit 1
cargo build -q -p iwr-bus --example portal_hotkeys || exit 1
(cd "$repo/spikes/capture/portal-persist" && cargo build --release -q --bin iwr-kwin-shot) || exit 1

# The portal frontend accepts a registered host app id only with a .desktop file.
printf '[Desktop Entry]\nType=Application\nName=iwannaread hotkey test\nExec=%s\nNoDisplay=true\n' "$example" \
  >"$persist/data/applications/$app_id.desktop"

mon_pid=""
game_pid=""
cleanup() {
  [ -n "$mon_pid" ] && kill "$mon_pid" 2>/dev/null
  [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null
  "$pp/input.sh" kde "$state" stop >/dev/null 2>&1
  "$pp/portals.sh" stop "$state" >/dev/null 2>&1
  "$pp/kwin-virtual.sh" stop "$state" >/dev/null 2>&1
}
trap cleanup EXIT

"$pp/kwin-virtual.sh" start "$num" "$state" >>"$work/harness.log" 2>&1 || { note "FATAL kwin did not start (see $work/harness.log)"; exit 1; }
"$pp/portals.sh" start kde "$state" "$persist" >>"$work/harness.log" 2>&1 || { note "FATAL portal stack did not start"; exit 1; }
"$pp/input.sh" kde "$state" start >>"$work/harness.log" 2>&1 || { note "FATAL input driver did not start"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"; source "$state/portal-env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt"$num") ;; *) note "FATAL refusing XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"; exit 2 ;; esac
case "$DBUS_SESSION_BUS_ADDRESS" in "" | *"/run/user/"*) note "FATAL refusing session bus $DBUS_SESSION_BUS_ADDRESS"; exit 2 ;; esac
note "session: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
sed 's/^/  /' "$state/portal-versions.txt" >>"$summary"

dbus-monitor --session \
  "interface='org.freedesktop.host.portal.Registry'" \
  "interface='org.freedesktop.portal.GlobalShortcuts'" \
  "interface='org.freedesktop.impl.portal.GlobalShortcuts'" \
  "interface='org.freedesktop.portal.Request'" \
  "interface='org.freedesktop.impl.portal.Request'" \
  "interface='org.freedesktop.portal.Session'" \
  "interface='org.kde.kglobalaccel.Component'" \
  >"$out/$P-dbus-monitor.txt" 2>&1 &
mon_pid=$!
sleep 0.5

jqt() { jq -e "$@" >/dev/null 2>&1; }
windows() { "$pp/windows.sh" kde "$state" 2>/dev/null; }
dialog_rect() { jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(tostring) | join(" ")' <<<"$1" | head -n1; }
shot() { "$pp/shot.sh" kde "$state" "$out/$P-$1.png"; }
send() { echo "$*" >"$state/input.fifo"; }
park() { send "move 1270 790"; sleep 0.2; }
wait_line() { # wait_line <file> <jq filter> <seconds>
  local deadline=$((SECONDS + $3))
  until jq -e "select($2)" "$1" >/dev/null 2>&1 && [ -n "$(jq -c "select($2)" "$1" 2>/dev/null)" ]; do
    ((SECONDS >= deadline)) && return 1; sleep 0.1
  done
}
count() { jq -c "select($2)" "$1" 2>/dev/null | wc -l; }

# The focused "game".
game_log=$work/game.jsonl
"$repo/target/debug/iwr-stimulus" --title "Stimulus VN" --line "GLOBAL SHORTCUT TEST" --size 800x500 \
  --log "$game_log" >"$work/game.stderr" 2>&1 </dev/null &
game_pid=$!
for _ in $(seq 100); do windows | jqt 'any(.[]; .caption == "Stimulus VN")' && break; sleep 0.2; done
check "the stimulus game is up and focused" bash -c "'$pp/windows.sh' kde '$state' | jq -e 'any(.[]; .caption == \"Stimulus VN\" and .active)' >/dev/null"
park; sleep 0.5
shot 00-game-focused

# 1. Detection
dbus-send --session --print-reply --dest=org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
  org.freedesktop.DBus.Introspectable.Introspect 2>&1 | grep -o 'interface name="[^"]*"' | sort >"$out/$P-frontend-interfaces.txt"
check "the KDE frontend exports GlobalShortcuts" grep -q 'org.freedesktop.portal.GlobalShortcuts' "$out/$P-frontend-interfaces.txt"
"$example" --app-id "$app_id" --detect-only >"$out/$P-detect.jsonl" 2>"$work/detect.stderr"
check "detect_provider picks the GlobalShortcuts portal" \
  jqt 'select(.event == "detected") | .rung == "Portal" and .provider == "portal-global-shortcuts"' "$out/$P-detect.jsonl"
note "  $(jq -r 'select(.event == "detected") | .reason' "$out/$P-detect.jsonl")"

# 2. First bind: the dialog, accepted by an injected click on OK.
run1=$out/$P-run1.jsonl
park
"$example" --app-id "$app_id" "${binds[@]}" --expect 2 --timeout 120 >"$run1" 2>"$work/run1.stderr" &
run1_pid=$!
dialog=""
for _ in $(seq 100); do
  w=$(windows); r=$(dialog_rect "$w")
  if [ -n "$r" ]; then dialog=$r; echo "$w" >"$out/$P-windows-dialog.json"; break; fi
  sleep 0.2
done
check "first BindShortcuts opens KDE's dialog" test -n "$dialog"
if [ -n "$dialog" ]; then
  read -r dx dy dw dh <<<"$dialog"
  note "  dialog \"$(jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .caption' "$out/$P-windows-dialog.json")\" at [$dx,$dy ${dw}x$dh]"
  sleep 1
  shot 01-bind-dialog
  # OK sits 142 px from the right and 34 px from the bottom of the 504x576
  # dialog (Cancel to its right), measured on 01-bind-dialog.png.
  ok_x=$((dx + dw - 142)); ok_y=$((dy + dh - 34))
  note "  click OK at $ok_x,$ok_y"
  "$pp/input.sh" kde "$state" click "$ok_x" "$ok_y" >/dev/null
  park
fi
check "BindShortcuts returns both shortcuts with KDE's trigger text" wait_line "$run1" \
  '.event == "bound" and .shortcuts == [["toggle-arrange","Ctrl+Alt+Y"],["reread","Ctrl+Alt+Shift+R"]]' 15
sleep 0.5
windows >"$out/$P-windows-after-ok.json"
check "the dialog closed" jqt 'all(.[]; .resourceClass != "org.freedesktop.impl.portal.desktop.kde")' "$out/$P-windows-after-ok.json"
check "the game has keyboard focus again" jqt 'any(.[]; .caption == "Stimulus VN" and .active)' "$out/$P-windows-after-ok.json"
shot 02-after-ok
keys_before=$(wc -l <"$game_log")

# 3. Key combos through org_kde_kwin_fake_input.
send "combo ctrl+alt+y"
check "Ctrl+Alt+Y fires Activated(toggle-arrange)" wait_line "$run1" '.event == "activated" and .id == "toggle-arrange"' 5
send "combo ctrl+alt+u"
sleep 1.5
check "Ctrl+Alt+U (not bound) fires nothing" test "$(count "$run1" '.event == "activated"')" -eq 1
send "combo ctrl+alt+shift+r"
check "Ctrl+Alt+Shift+R fires Activated(reread)" wait_line "$run1" '.event == "activated" and .id == "reread"' 5
wait "$run1_pid"; rc=$?
check "run 1 exits 0 after two activations" test "$rc" -eq 0
sleep 0.5
tail -n +"$((keys_before + 1))" "$game_log" >"$out/$P-game-input.jsonl"
check "the game got the unbound Ctrl+Alt+U" jqt -s 'any(.[]; .event == "key_press" and (.key | test("\"u\"")))' "$out/$P-game-input.jsonl"
check "the game never saw Y or R: KWin consumed the bound combos" \
  jqt -s 'all(.[]; (.key // "") | test("\"[yYrR]\"") | not)' "$out/$P-game-input.jsonl"

# 4. Second process: returning shortcuts bind silently.
run2=$out/$P-run2.jsonl
"$example" --app-id "$app_id" "${binds[@]}" --rebind --expect 1 --timeout 30 >"$run2" 2>"$work/run2.stderr" &
run2_pid=$!
check "second BindShortcuts returns without a dialog" wait_line "$run2" '.event == "bound"' 10
saw_dialog=0
for _ in $(seq 10); do
  [ -n "$(dialog_rect "$(windows)")" ] && saw_dialog=1
  sleep 0.2
done
check "no dialog window during the second run" test "$saw_dialog" -eq 0
note "  second bind took $(jq -r 'select(.event == "bound") | .ms' "$run2") ms"
check "re-registering in the same process binds again in a fresh session, no dialog" wait_line "$run2" '.event == "rebound" and (.shortcuts | length) == 2' 10
note "  re-register took $(jq -r 'select(.event == "rebound") | .ms' "$run2") ms"
shot 03-second-run-no-dialog
send "combo ctrl+alt+y"
check "Ctrl+Alt+Y fires again in the second session" wait_line "$run2" '.event == "activated" and .id == "toggle-arrange"' 5
wait "$run2_pid"; rc=$?
check "run 2 exits 0" test "$rc" -eq 0

# What KDE stored, and what its portal logged.
awk -v c="[$app_id]" '$0 == c {p=1; print; next} /^\[/ {p=0} p' "$XDG_CONFIG_HOME/kglobalshortcutsrc" >"$out/$P-kglobalshortcutsrc.txt"
check "kglobalaccel stored both shortcuts under the app id" grep -q '^toggle-arrange=Ctrl+Alt+Y' "$out/$P-kglobalshortcutsrc.txt"
grep -iE 'globalshortcut|BindShortcuts|CreateSession|shortcut' "$state/portal-log/backend.log" >"$out/$P-backend.log" || true
grep -iE 'globalshortcut|registry|Register|activated' "$state/portal-log/frontend.log" >"$out/$P-frontend.log" || true

magick montage -font "$(fc-match -f '%{file}' 'DejaVu Sans')" -label '%f' \
  "$out/$P"-0[0-3]-*.png -tile 2x2 -geometry 640x400+6+6 "$out/$P-overview.png"
kill "$mon_pid" 2>/dev/null; mon_pid=""
check "trace shows Registry.Register, CreateSession, BindShortcuts and Activated" \
  bash -c "grep -q 'member=Register' '$out/$P-dbus-monitor.txt' && grep -q 'member=CreateSession' '$out/$P-dbus-monitor.txt' && grep -q 'member=BindShortcuts' '$out/$P-dbus-monitor.txt' && grep -q 'member=Activated' '$out/$P-dbus-monitor.txt'"

cleanup; trap - EXIT
sleep 1
if left=$("$repo/scripts/e2e/leftovers.sh" "/tmp/claude-1000/iwr-rt$num"); then
  note "PASS no process left in the session"
else
  note "FAIL processes left: $left"; fails=$((fails + 1))
fi
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
