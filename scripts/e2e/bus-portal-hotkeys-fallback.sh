#!/usr/bin/env bash
# The hotkey ladder's fallback on a real portal without GlobalShortcuts:
# nested COSMIC with xdg-desktop-portal-cosmic on a private bus. From the repo root:
#
#   nix develop -c scripts/e2e/bus-portal-hotkeys-fallback.sh [number=191] [out=docs/verification/phase1/bus]
#
# Asserts that the running frontend exports no org.freedesktop.portal.GlobalShortcuts
# (its introspection data and cosmic.portal are saved), that detect_provider
# therefore picks the CLI-verb rung and says why, and that registering returns
# the `iwannaread ctl <verb>` commands to bind in the compositor.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:-191}
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${2:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=bus-portal-cosmic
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

app_id=io.github.iwannaread.HotkeyTest
example=$repo/target/debug/examples/portal_hotkeys
note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet || echo '+dirty')"
cargo build -q -p iwr-bus --example portal_hotkeys || exit 1
printf '[Desktop Entry]\nType=Application\nName=iwannaread hotkey test\nExec=%s\nNoDisplay=true\n' "$example" \
  >"$persist/data/applications/$app_id.desktop"

cleanup() {
  "$pp/portals.sh" stop "$state" >/dev/null 2>&1
  "$repo/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1
}
trap cleanup EXIT
"$repo/scripts/nested/session.sh" start cosmic "$num" "$state" >>"$work/harness.log" 2>&1 || { note "FATAL cosmic did not start (see $work/harness.log)"; exit 1; }
"$pp/portals.sh" start cosmic "$state" "$persist" >>"$work/harness.log" 2>&1 || { note "FATAL portal stack did not start"; exit 1; }
# shellcheck disable=SC1091
source "$state/env"; source "$state/portal-env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt"$num") ;; *) note "FATAL refusing XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"; exit 2 ;; esac
case "$DBUS_SESSION_BUS_ADDRESS" in "" | *"/run/user/"*) note "FATAL refusing session bus"; exit 2 ;; esac
note "session: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SYSTEM_BUS_ADDRESS"
sed 's/^/  /' "$state/portal-versions.txt" >>"$summary"
backend=$(sed -n 's/^backend: //p' "$state/portal-versions.txt")
cp "$backend/share/xdg-desktop-portal/portals/cosmic.portal" "$out/$P-cosmic.portal"

dbus-send --session --print-reply --dest=org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop \
  org.freedesktop.DBus.Introspectable.Introspect >"$out/$P-frontend-introspect.txt" 2>&1
grep -o 'interface name="[^"]*"' "$out/$P-frontend-introspect.txt" | sort >"$out/$P-frontend-interfaces.txt"
check "the frontend is up and exports ScreenCast" grep -q 'org.freedesktop.portal.ScreenCast' "$out/$P-frontend-interfaces.txt"
check "the frontend exports no GlobalShortcuts" bash -c "! grep -q 'org.freedesktop.portal.GlobalShortcuts' '$out/$P-frontend-interfaces.txt'"
check "cosmic.portal lists no GlobalShortcuts" bash -c "! grep -q GlobalShortcuts '$out/$P-cosmic.portal'"

"$example" --app-id "$app_id" --bind "toggle-arrange=Ctrl+Alt+Y=Enter or leave Arrange" \
  >"$out/$P-run.jsonl" 2>"$work/run.stderr"
rc=$?
check "detect_provider falls back to CLI verbs" \
  jqt 'select(.event == "detected") | .rung == "CliVerbs" and .provider == "cli-verbs"' "$out/$P-run.jsonl"
check "and says the portal lacks GlobalShortcuts" \
  jqt 'select(.event == "detected") | .reason | test("has no org.freedesktop.portal.GlobalShortcuts")' "$out/$P-run.jsonl"
note "  $(jq -r 'select(.event == "detected") | .reason' "$out/$P-run.jsonl")"
check "register returns the ctl command to bind" \
  jqt 'select(.event == "bound") | .shortcuts == [["toggle-arrange", "iwannaread ctl toggle-arrange"]]' "$out/$P-run.jsonl"
check "the driver exits 0" test "$rc" -eq 0

cleanup; trap - EXIT
sleep 1
if left=$("$repo/scripts/e2e/leftovers.sh" "/tmp/claude-1000/iwr-rt$num"); then
  note "PASS no process left in the session"
else
  note "FAIL processes left: $left"; fails=$((fails + 1))
fi
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
