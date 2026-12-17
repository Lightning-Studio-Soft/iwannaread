#!/usr/bin/env bash
# The mirror still takes clicks after the session is locked and unlocked
# (the real-card PC, 2026-10-18: after an automatic lock its grip took no clicks until
# the app was restarted). In the Fedora VM, logged in (scripts/vm/fedora/run.sh),
# with the Flatpak bundle from scripts/packaging/flatpak.sh. Run inside
# `nix develop`:
#
#   scripts/vm/fedora/lock-test.sh OUT
#
# A real click (QMP tablet) on the mirror's grip before the lock, the lock
# (loginctl), the password typed at the lock screen, then real clicks again.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
vm=$here/run.sh
out=${1:?out dir}; mkdir -p "$out"; out=$(cd "$out" && pwd)
APP=com.lightningstudiosoft.iwannaread
g() { "$vm" ssh "$*"; }
ctl() { g "flatpak run --command=iwannaread $APP ctl $*" 2>/dev/null; }
status() { ctl status | tee -a "$out/status.jsonl"; }
fail=0
results=()
check() {
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
rm -f "$out"/*.png "$out"/*.json "$out"/*.jsonl "$out"/*.txt

g "flatpak --user install -y --noninteractive --bundle /repo/.cache/packaging/iwannaread.flatpak >/tmp/iwr-install.log 2>&1; flatpak --user info $APP | grep Commit" | tee "$out/commit.txt"
ctl quit >/dev/null; sleep 1
log="~/.var/app/$APP/overlay-lock.jsonl"
g "rm -f $log; setsid flatpak run --env=IWR_NO_HOTKEYS=1 --command=iwannaread $APP overlay --log $log </dev/null >/tmp/iwr-overlay.log 2>&1 &"
for _ in $(seq 60); do ctl status >/dev/null && break; sleep 0.5; done
ctl external 1920 1080 >/dev/null
ctl area 0 0 1920 1080 copy >/dev/null
sleep 2
s=$(status)
read -r gx gy < <(jq -r '.panel | [.x + .width / 2, .y + 12] | map(floor) | @tsv' <<<"$s")
presses() { status | jq .pointer_presses; }
# A click on the grip enters Arrange; `ctl read` goes back.
click_grip() { "$vm" click "$gx" "$gy"; sleep 1; }

before=$(presses)
click_grip
check grip_takes_a_click_before_the_lock test "$(presses)" -gt "$before"
"$vm" shot "$out/01-clicked-before-lock.png"
ctl read >/dev/null; sleep 0.5

# Meta+L, as a person locks; the automatic lock is the same screen locker.
"$vm" key meta_l+l
sleep 6
"$vm" shot "$out/02-locked.png"
# A lock also turns the screens off after a while (energy saving), and a
# key or the mouse turns them on again at the lock screen.
if [ "${IWR_LOCK_DPMS:-1}" = 1 ]; then
  g "kscreen-doctor --dpms off" >/dev/null 2>&1
  sleep "${IWR_LOCK_DPMS_SECS:-20}"
  "$vm" shot "$out/02b-screens-off.png"
  g "kscreen-doctor --dpms on" >/dev/null 2>&1
  sleep 3
fi
check session_locked test "$(g 'loginctl show-session $(loginctl list-sessions --no-legend | awk "\$4 == \"seat0\" {print \$1}") -p LockedHint --value')" = yes
# The lock screen shows a clock; a click brings up the password field.
"$vm" click 640 400; sleep 2
printf 'tester\n' | "$vm" type
sleep 6
"$vm" shot "$out/03-unlocked.png"
check session_unlocked test "$(g 'loginctl show-session $(loginctl list-sessions --no-legend | awk "\$4 == \"seat0\" {print \$1}") -p LockedHint --value')" = no

before=$(presses)
click_grip
check grip_takes_a_click_after_unlock test "$(presses)" -gt "$before"
"$vm" shot "$out/04-clicked-after-unlock.png"
ctl read >/dev/null; sleep 0.5
before=$(presses)
"$vm" click 640 600; sleep 0.5   # a move elsewhere first, as a person would
click_grip
check grip_takes_a_second_click_after_unlock test "$(presses)" -gt "$before"

g "cat $log" >"$out/overlay.jsonl"
ctl quit >/dev/null
{
  echo '{"checks":['
  (IFS=,; echo "${results[*]}")
  echo ']}'
} | jq . >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
exit $fail
