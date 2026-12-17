#!/usr/bin/env bash
# The mirror still takes clicks after the seat's input devices come and go.
# On the real-card PC its grip stopped taking clicks after the screens had slept: the
# compositor announces the seat's capabilities again when devices leave or
# come back (a monitor's USB hub sleeps), and layershellev then released its
# pointer (patches/exwlshelleventloop/0003-…). In the Fedora VM started with
# `IWR_VM_HOTPLUG=1 scripts/vm/fedora/run.sh start`, logged in, with the
# Flatpak bundle from scripts/packaging/flatpak.sh. Run inside `nix develop`:
#
#   scripts/vm/fedora/seat-test.sh OUT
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
log="~/.var/app/$APP/overlay-seat.jsonl"
g "rm -f $log; setsid flatpak run --env=IWR_NO_HOTKEYS=1 --command=iwannaread $APP overlay --log $log </dev/null >/tmp/iwr-overlay.log 2>&1 &"
for _ in $(seq 60); do ctl status >/dev/null && break; sleep 0.5; done
ctl external 1920 1080 >/dev/null
ctl area 0 0 1920 1080 copy >/dev/null
sleep 2
s=$(status)
read -r gx gy < <(jq -r '.panel | [.x + .width / 2, .y + 12] | map(floor) | @tsv' <<<"$s")
presses() { status | jq .pointer_presses; }
# A click on the grip enters Arrange; `ctl read` goes back.
clicks() { # clicks NAME: a real click on the grip arrives
  local before
  before=$(presses)
  "$vm" click 640 600; sleep 0.3   # a move elsewhere first, as a person would
  "$vm" click "$gx" "$gy"; sleep 1
  check "$1" test "$(presses)" -gt "$before"
  ctl read >/dev/null; sleep 0.5
}

clicks grip_takes_a_click_at_first
"$vm" unplug kbd; sleep 3
clicks grip_takes_a_click_with_the_keyboard_gone
"$vm" plug kbd; sleep 3
clicks grip_takes_a_click_with_the_keyboard_back
"$vm" unplug tablet; sleep 3
"$vm" plug tablet; sleep 3
clicks grip_takes_a_click_with_the_pointer_back
"$vm" shot "$out/01-after-the-devices-came-back.png"

g "cat $log" >"$out/overlay.jsonl"
check pointer_entered_after_the_devices_came_back \
  test "$(jq -s '[.[] | select(.event == "pointer_enter")] | length' "$out/overlay.jsonl")" -ge 4
ctl quit >/dev/null
{
  echo '{"checks":['
  (IFS=,; echo "${results[*]}")
  echo ']}'
} | jq . >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
exit $fail
