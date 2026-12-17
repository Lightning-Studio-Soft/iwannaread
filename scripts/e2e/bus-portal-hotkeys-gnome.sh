#!/usr/bin/env bash
# GlobalShortcuts portal hotkeys (iwr-bus PortalHotkeys) on real GNOME 50, in
# the harness's isolated headless GNOME Shell (private session bus, empty
# private system bus). From the repo root:
#
#   nix develop .#gnome -c scripts/e2e/bus-portal-hotkeys-gnome.sh [number=194] [out=docs/verification/phase1/bus]
#
# GNOME's BindShortcuts goes through gnome-control-center's
# org.gnome.Settings.GlobalShortcutsProvider (xdg-desktop-portal-gnome
# src/globalshortcuts.c), which shows the "Add Keyboard Shortcuts" dialog;
# gnome-shell then grabs the accelerators. On a real desktop D-Bus activates
# the provider; the private bus has no activation, so this script starts
# gnome-control-center-global-shortcuts-provider itself before each bind (it
# exits when idle), with gnome-shell's and mutter's GSettings schemas on
# XDG_DATA_DIRS (without them it aborts: "Settings schema
# 'org.gnome.shell.keybindings' is not installed").
#
# Run 1 binds Ctrl+Alt+Y, Ctrl+Alt+Shift+R and Ctrl+Alt+Shift+K, accepts the
# dialog by a click through Mutter's virtual pointer, re-registers in the same
# process (a fresh session: GNOME allows one BindShortcuts per session), then
# types the combos through Mutter's virtual keyboard. Ctrl+Alt+Shift+R is
# GNOME Shell's own screen-recording shortcut, so it is expected NOT to fire.
# Run 2 clears that Shell binding in the scratch settings and shows the same
# combo then fires: the conflict, not the input path, was the cause.
#
# Evidence prefix: bus-portal-gnome-.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:-194}
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${2:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=bus-portal-gnome
rm -f "$out/$P"-*
pp=$repo/spikes/capture/portal-persist/scripts
work=$repo/.cache/$P-$num
state=$work/state; persist=$work/persist
rm -rf "$work"; mkdir -p "$state" "$persist/data/applications"
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }
fails=0
check() {
  local name=$1; shift
  if "$@"; then note "PASS $name"; else note "FAIL $name"; fails=$((fails + 1)); fi
}
jqt() { jq -e "$@" >/dev/null 2>&1; }
command -v gnome-shell >/dev/null || { echo "run inside nix develop .#gnome" >&2; exit 2; }

app_id=io.github.iwannaread.HotkeyTest
example=$repo/target/debug/examples/portal_hotkeys
binds=(--bind "toggle-arrange=Ctrl+Alt+Y=Enter or leave Arrange"
  --bind "reread=Ctrl+Alt+Shift+R=Read the text again"
  --bind "next-line=Ctrl+Alt+Shift+K=Skip to the next line")
sp() { nix build --builders "" --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -vE -- '-(man|dev|doc)$' | head -n1; }
gcc_pkg=$(sp gnome-control-center); shell_pkg=$(sp gnome-shell); mutter_pkg=$(sp mutter)
provider_bin=$gcc_pkg/libexec/gnome-control-center-global-shortcuts-provider
schemas=$(ls -d "$shell_pkg"/share/gsettings-schemas/* | head -n1):$(ls -d "$mutter_pkg"/share/gsettings-schemas/* | head -n1)

note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet || echo '+dirty')"
note "gnome-shell $(gnome-shell --version 2>/dev/null); provider $provider_bin"
cargo build -q -p iwr-bus --example portal_hotkeys || exit 1
printf '[Desktop Entry]\nType=Application\nName=iwannaread hotkey test\nExec=%s\nNoDisplay=true\n' "$example" \
  >"$persist/data/applications/$app_id.desktop"

mon_pid=""; prov_pid=""
cleanup() {
  [ -n "$mon_pid" ] && kill "$mon_pid" 2>/dev/null
  [ -n "$prov_pid" ] && kill "$prov_pid" 2>/dev/null
  "$pp/portals.sh" stop "$state" >/dev/null 2>&1
  "$repo/scripts/gnome/session.sh" stop "$state" >/dev/null 2>&1
}
trap cleanup EXIT
"$repo/scripts/gnome/session.sh" start "$num" "$state" >>"$work/harness.log" 2>&1 || { note "FATAL gnome-shell did not start (see $work/harness.log)"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt"$num") ;; *) note "FATAL refusing XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"; exit 2 ;; esac
case "$DBUS_SESSION_BUS_ADDRESS" in *"$XDG_RUNTIME_DIR"*) ;; *) note "FATAL refusing session bus $DBUS_SESSION_BUS_ADDRESS"; exit 2 ;; esac
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR

has_name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.NameHasOwner "string:$1" 2>/dev/null | grep -q 'boolean true'; }
start_provider() { # the provider exits when idle; start it before each bind
  [ -n "$prov_pid" ] && kill "$prov_pid" 2>/dev/null
  for _ in $(seq 30); do has_name org.gnome.Settings.GlobalShortcutsProvider || break; sleep 0.1; done
  GDK_BACKEND=wayland XDG_SESSION_TYPE=wayland XDG_DATA_DIRS="$schemas${XDG_DATA_DIRS:+:$XDG_DATA_DIRS}" \
    "$provider_bin" >>"$work/provider.log" 2>&1 &
  prov_pid=$!
  for _ in $(seq 50); do has_name org.gnome.Settings.GlobalShortcutsProvider && return 0; sleep 0.1; done
  return 1
}
check "the shortcuts provider owns its name" start_provider
"$pp/portals.sh" start gnome "$state" "$persist" >>"$work/harness.log" 2>&1 || { note "FATAL portal stack did not start"; exit 1; }
# shellcheck disable=SC1091
source "$state/portal-env"
note "session: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
sed 's/^/  /' "$state/portal-versions.txt" >>"$summary"

dbus-monitor --session \
  "interface='org.freedesktop.host.portal.Registry'" \
  "interface='org.freedesktop.portal.GlobalShortcuts'" \
  "interface='org.freedesktop.impl.portal.GlobalShortcuts'" \
  "interface='org.freedesktop.portal.Request'" \
  "interface='org.gnome.Settings.GlobalShortcutsProvider'" \
  "member='GrabAccelerators'" "member='UngrabAccelerators'" \
  "member='AcceleratorActivated'" \
  >"$out/$P-dbus-monitor.txt" 2>&1 &
mon_pid=$!
sleep 0.5

dialog_rect() { "$repo/scripts/gnome/windows.sh" "$state" 2>/dev/null |
  jq -r '.stack_bottom_to_top[] | select(.wm_class == "org.gnome.Settings.GlobalShortcutsProvider") | .rect | map(tostring) | join(" ")' 2>/dev/null | head -n1; }
shot() { "$repo/scripts/gnome/shot.sh" "$state" "$out/$P-$1.png" >/dev/null 2>&1; }
gs() { XDG_DATA_DIRS="$schemas" gsettings "$@"; }
wait_line() {
  local deadline=$((SECONDS + $3))
  until jqt "select($2)" "$1" && [ -n "$(jq -c "select($2)" "$1" 2>/dev/null)" ]; do
    ((SECONDS >= deadline)) && return 1; sleep 0.1
  done
}
count() { jq -c "select($2)" "$1" 2>/dev/null | wc -l; }
accept_dialog() { # accept_dialog <shot-name>: wait for the dialog, screenshot, click Add
  local r="" x=0 y=0 w=0 h=0 try
  # A just-mapped window reports a 0x0 rect; a click computed from it lands on
  # the Activities hot corner and opens the Overview.
  for _ in $(seq 100); do
    r=$(dialog_rect)
    [ -n "$r" ] && read -r x y w h <<<"$r" && [ "$w" -gt 0 ] && [ "$h" -gt 0 ] && break
    sleep 0.2
  done
  [ "$w" -gt 0 ] && [ "$h" -gt 0 ] || return 1
  sleep 1
  r=$(dialog_rect); read -r x y w h <<<"$r"
  shot "$1"
  # "Add" sits 39 px from the right and 23 px from the top of the dialog's
  # header bar, measured on 01-bind-dialog.png.
  for try in 1 2; do
    note "  dialog at [$x,$y ${w}x$h]; click Add at $((x + w - 39)),$((y + 23)) (try $try)"
    [ $((x + w - 39)) -gt 0 ] && [ $((y + 23)) -gt 0 ] || return 1
    "$repo/scripts/gnome/input.sh" "$state" click $((x + w - 39)) $((y + 23)) >/dev/null
    for _ in $(seq 25); do [ -z "$(dialog_rect)" ] && return 0; sleep 0.2; done
  done
  return 1
}
combo() { "$repo/scripts/gnome/input.sh" "$state" combo "$1" >/dev/null; sleep 1; }

# Detection.
"$example" --app-id "$app_id" --detect-only >"$out/$P-detect.jsonl" 2>"$work/detect.stderr"
check "detect_provider picks the GlobalShortcuts portal" \
  jqt 'select(.event == "detected") | .rung == "Portal"' "$out/$P-detect.jsonl"
note "  $(jq -r 'select(.event == "detected") | .reason' "$out/$P-detect.jsonl")"
note "  gnome-shell show-screen-recording-ui = $(gs get org.gnome.shell.keybindings show-screen-recording-ui 2>&1)"

# Run 1.
run1=$out/$P-run1.jsonl
start_provider >/dev/null
"$example" --app-id "$app_id" "${binds[@]}" --rebind --expect 2 --timeout 120 >"$run1" 2>"$work/run1.stderr" &
run1_pid=$!
check "first BindShortcuts opens GNOME's 'Add Keyboard Shortcuts' dialog" accept_dialog 01-bind-dialog
check "BindShortcuts returns all three with GNOME's trigger text" wait_line "$run1" \
  '.event == "bound" and .shortcuts == [["toggle-arrange","Press <Control><Alt>y"],["reread","Press <Shift><Control><Alt>r"],["next-line","Press <Shift><Control><Alt>k"]]' 20
check "re-registering in a fresh session succeeds without a dialog" wait_line "$run1" '.event == "rebound" and (.shortcuts | length) == 3' 10
check "no dialog after the re-register" test -z "$(dialog_rect)"
shot 02-after-add
combo Control_L+Alt_L+y
check "Ctrl+Alt+Y fires Activated(toggle-arrange)" wait_line "$run1" '.event == "activated" and .id == "toggle-arrange"' 5
combo Control_L+Alt_L+Shift_L+r
check "Ctrl+Alt+Shift+R does not fire: GNOME Shell's screen-recording shortcut has it" \
  test "$(count "$run1" '.event == "activated" and .id == "reread"')" -eq 0
combo Control_L+Alt_L+Shift_L+k
check "Ctrl+Alt+Shift+K fires Activated(next-line)" wait_line "$run1" '.event == "activated" and .id == "next-line"' 5
wait "$run1_pid"; rc=$?
check "run 1 exits 0 after two activations" test "$rc" -eq 0

# Run 2: without the Shell's binding, the same combo fires.
gs set org.gnome.shell.keybindings show-screen-recording-ui "[]"
note "  cleared show-screen-recording-ui in the scratch settings: $(gs get org.gnome.shell.keybindings show-screen-recording-ui 2>&1)"
run2=$out/$P-run2.jsonl
start_provider >/dev/null
"$example" --app-id "$app_id" "${binds[@]}" --expect 1 --timeout 60 >"$run2" 2>"$work/run2.stderr" &
run2_pid=$!
saw=0
for _ in $(seq 40); do
  jqt 'select(.event == "bound")' "$run2" && break
  if [ -n "$(dialog_rect)" ]; then saw=1; accept_dialog 03-second-dialog; break; fi
  sleep 0.2
done
note "  second process: GNOME $([ "$saw" = 1 ] && echo "asked again (dialog)" || echo "bound silently")"
check "second BindShortcuts returns" wait_line "$run2" '.event == "bound"' 20
combo Control_L+Alt_L+Shift_L+r
check "with the Shell binding cleared, Ctrl+Alt+Shift+R fires Activated(reread)" \
  wait_line "$run2" '.event == "activated" and .id == "reread"' 5
wait "$run2_pid"; rc=$?
check "run 2 exits 0" test "$rc" -eq 0

kill "$mon_pid" 2>/dev/null; mon_pid=""
grep -iE 'globalshortcut|accelerator|shortcut' "$state/portal-log/backend.log" >"$out/$P-backend.log" || true
check "trace shows the provider's BindShortcuts, GrabAccelerators and Activated" \
  bash -c "grep -q 'interface=org.gnome.Settings.GlobalShortcutsProvider; member=BindShortcuts' '$out/$P-dbus-monitor.txt' && grep -q 'member=GrabAccelerators' '$out/$P-dbus-monitor.txt' && grep -q 'interface=org.freedesktop.portal.GlobalShortcuts; member=Activated' '$out/$P-dbus-monitor.txt'"
magick montage -font "$(fc-match -f '%{file}' 'DejaVu Sans')" -label '%f' "$out/$P"-0*.png \
  -tile 2x -geometry 960x540+6+6 "$out/$P-overview.png"

cleanup; trap - EXIT
sleep 1
if left=$("$repo/scripts/e2e/leftovers.sh" "/tmp/claude-1000/iwr-rt$num"); then
  note "PASS no process left in the session"
else
  note "FAIL processes left: $left"; fails=$((fails + 1))
fi
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
