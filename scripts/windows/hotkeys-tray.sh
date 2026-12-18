#!/usr/bin/env bash
# Hotkeys and tray on the real Windows PC, driven from Linux. From the repo root:
#
#   IWR_WIN_HOST=user@host nix develop --builders "" -c scripts/windows/hotkeys-tray.sh [out-dir]
#
# (the dev shell has jq and ImageMagick, which the last step needs)
#
# Hold the PC lock around it (docs/phase3/hotkeys-tray.md "How to run").
# 1. syncs the tree and builds the `win_hotkeys_probe` example natively
#    (scripts/windows/sync.sh); 2. syncs the S6 spike (the test game and the input
#    probe) and builds it; 3. runs scripts/windows/hotkeys-tray.ps1 on the logged-in
#    desktop (windows-session.ps1); 4. fetches the logs and replaces every window
#    title that is not the test's. The desktop is a person's: the run refuses if it
#    was used in the last minute and never takes -Force.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
repo=$(cd "$(dirname "$0")/../.." && pwd)
here=$repo/spikes/win32-overlay
out=${1:-$repo/.cache/hotkeys-tray/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || { note "FATAL cannot reach the PC"; exit 1; }
dir="$home\\iwannaread-s6"
run="$home\\iwannaread-hk-run"
note "# hotkeys-tray $(date -Is) commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD || echo '+dirty')"

# 1. The probe example, built natively from the synced tree.
if [ "${HK_SKIP_BUILD:-}" != 1 ]; then
  "$repo/scripts/windows/sync.sh" run build -p iwr-bus --example win_hotkeys_probe | tee -a "$summary"
  tail -3 "$repo/.cache/windows/win-run.log" | tee -a "$summary"
fi
# 2. The test game and the input probe (own workspace), then the three programs in one place.
ssh_ "if not exist iwannaread-s6 mkdir iwannaread-s6" >/dev/null
tar -C "$here" --exclude=target -cf - Cargo.toml Cargo.lock src scripts | ssh_ 'tar -xf - -C iwannaread-s6'
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$dir\\scripts\\windows-build.ps1\" -Run \"$run\"" |
  tr -d '\r' | sed 's/^/  /' | tee -a "$summary"
[ "${PIPESTATUS[0]}" = 0 ] || { note "FATAL build"; exit 1; }
ssh_ "copy /Y iwannaread-test\\target\\debug\\examples\\win_hotkeys_probe.exe \"$run\\bin\\\" && copy /Y iwannaread-test\\scripts\\windows\\hotkeys-tray.ps1 \"$run\\\"" >/dev/null
# 3. Run on the desktop.
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$dir\\scripts\\windows-session.ps1\" -Script \"$run\\hotkeys-tray.ps1\" -Done \"$run\\done.txt\" -Timeout 300 -ScriptArgs \"-Run $run\"" |
  tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
# 4. Results; titles that are not the test's are replaced.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-hk-run/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin"
redact='walk(if type == "object" and has("title") and has("class")
  and ((.title | tostring | test("^(GAME|iwannaread)")) | not)
  then {hwnd: "-", title: "(not the test'"'"'s)", class: "-", pid: 0} else . end)'
for f in "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  tr -d '\r' <"$f" | jq -c "$redact" >"$f.tmp" && mv "$f.tmp" "$f"
done
tr -d '\r' <"$r/checks.txt" >"$r/checks.unix.txt" && mv "$r/checks.unix.txt" "$r/checks.txt"
left=$({ cat "$r"/*.jsonl | jq -r '.. | objects | select(has("title")) | .title | tostring'; } 2>/dev/null |
  grep -v -E "^(GAME.*|iwannaread.*|\(not the test's\)|\(a window that is not the test's\)|\(none\)|)$" | sort -u)
if [ -n "$left" ]; then
  note "FATAL $(wc -l <<<"$left") window titles that are not the test's survived the redaction"
  exit 1
fi
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
for b in "$r"/shots/*.bmp; do
  [ -f "$b" ] || continue
  magick "$b" "${b%.bmp}.png" && rm "$b"
done
