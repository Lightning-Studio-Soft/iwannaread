#!/usr/bin/env bash
# Phase 3 capture on real Windows, driven from Linux (docs/phase3/capture.md).
# From the repo root, with the Windows PC logged in and idle:
#
#   IWR_WIN_HOST=user@host nix develop -c tools/capture-probe/windows/run.sh [out-dir]
#
# 1. builds iwr-capture-probe, the S6 spike (iwr-w32-game, iwr-w32-probe) and
#    the S7 overlay there (scripts/windows/sync.sh, one cargo at a time, -j 8)
#    and stages them in ~/iwannaread-test/.cache/wincap/bin, so a rebuild never
#    overwrites a running .exe;
# 2. runs desktop.ps1 on the logged-in desktop through S6's
#    windows-session.ps1 and waits for it;
# 3. fetches the results, keeps only the test's windows in the logs, and
#    prints the checks.
#
# The PC is a person's desktop (agent-notes/machines.md "Windows test machine"):
# desktop.ps1 will not start if the desktop was used in the last minute
# (WINCAP_FORCE=1 passes -Force: only with a yes for that run from the person whose desktop it is).
# Env: WINCAP_SKIP_BUILD=1, WINCAP_FETCH_ONLY=1, WINCAP_MONITOR=primary|secondary
# (the fullscreen part on that monitor only; default: the first one free).
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
repo=$(cd "$(dirname "$0")/../../.." && pwd)
out=${1:-$repo/.cache/wincap/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || {
  note "FATAL cannot reach $host"
  exit 1
}
tree="$home\\iwannaread-test"
run="$tree\\.cache\\wincap"
note "# phase 3 capture on Windows $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- crates/capture tools/capture-probe || echo '+dirty')"

if [ "${WINCAP_FETCH_ONLY:-}" != 1 ]; then
  if [ "${WINCAP_SKIP_BUILD:-}" != 1 ]; then
    for m in "-p iwr-capture-probe" "--manifest-path spikes/win32-overlay/Cargo.toml" "--manifest-path spikes/s7-win32-iced/Cargo.toml"; do
      if "$repo/scripts/windows/sync.sh" run "build -j 8 $m" >/dev/null; then
        note "built $m: $(grep -E '^ *Finished' "$repo/.cache/windows/win-run.log" | tr -d '\r')"
      else
        note "FATAL build of $m failed (.cache/windows/win-run.log)"
        tail -30 "$repo/.cache/windows/win-run.log"
        exit 1
      fi
    done
  fi
  # The PC's copy is shared: start from an empty run folder, never an older run's files.
  ssh_ "powershell -NoProfile -Command \"Remove-Item -Recurse -Force -ErrorAction SilentlyContinue '$run'; New-Item -ItemType Directory -Force '$run\\bin' | Out-Null; Copy-Item -Force '$tree\\target\\debug\\iwr-capture-probe.exe','$tree\\spikes\\s7-win32-iced\\target\\debug\\iwr-s7-overlay.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-game.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-probe.exe' '$run\\bin\\'; Copy-Item -Force '$tree\\tools\\capture-probe\\windows\\desktop.ps1' '$run\\'; Get-FileHash '$run\\bin\\*.exe' -Algorithm SHA256 | ForEach-Object { \$_.Hash.ToLower() + '  ' + (Split-Path -Leaf \$_.Path) }\"" |
    tr -d '\r' | sed 's/^/  /' | tee -a "$summary"
  args="-Run $run"
  [ "${WINCAP_FORCE:-}" = 1 ] && args+=" -Force"
  [ -n "${WINCAP_MONITOR:-}" ] && args+=" -Monitor $WINCAP_MONITOR"
  ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$tree\\spikes\\win32-overlay\\scripts\\windows-session.ps1\" -Script \"$run\\desktop.ps1\" -Done \"$run\\done.txt\" -Timeout 600 -ScriptArgs \"$args\"" |
    tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
  # A test program can take a few seconds to leave the process list after
  # it quit (the overlay did, 3 s after the done file): look again up to 30 s.
  left=""
  for _ in 1 2 3 4 5 6; do
    sleep 5
    left=$(ssh_ 'tasklist /fo csv /nh' | tr -d '\r' | grep -i -E '^"iwr-[a-z0-9-]+\.exe"' | cut -d, -f1)
    [ -z "$left" ] && break
  done
  [ -n "$left" ] && echo "$left" | sed 's/^/still running: /' | tee -a "$summary" >/dev/null &&
    note "WARNING test programs still running on the PC 30 s after the run"
fi

rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-test/.cache/wincap/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin" "$r/launch.vbs" "$r/desktop.ps1"
for f in "$r"/*.txt "$r"/*.log "$r"/*.json "$r"/*.jsonl "$r"/*.err; do
  # CRLF and BOM off; the PC user's folder becomes %USERPROFILE% (paths in
  # logs and JSON name the account).
  [ -f "$f" ] && tr -d '\r' <"$f" | sed -E '1s/^\xEF\xBB\xBF//; s#[A-Za-z]:\\+Users\\+[^\\"]+#%USERPROFILE%#g' >"$f.tmp" && mv "$f.tmp" "$f"
done
if grep -l -i -E '[A-Za-z]:\\+Users\\+[^%]' "$r"/* 2>/dev/null; then
  note "FATAL a user folder survived the redaction"
  exit 1
fi
# Only the test's windows may be named (the probes print others as
# placeholders already; this enforces it).
redact='walk(if type == "object" and has("title") and has("class")
  and ((.title | tostring | test("^(GAME|iwannaread)")) | not)
  then {hwnd: "-", title: "(not the test'"'"'s)", class: "-", pid: 0} else . end)'
for f in "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  jq -c "$redact" "$f" >"$f.tmp" 2>/dev/null && mv "$f.tmp" "$f"
done
left=$({
  cat "$r"/*.json "$r"/*.jsonl 2>/dev/null | jq -r '.. | objects | select(has("title")) | .title | tostring' 2>/dev/null
  cat "$r"/*.txt "$r"/*.log 2>/dev/null | grep -o '"title":"[^"]*"' | sed 's/^"title":"//; s/"$//'
} | grep -v -E "^(GAME.*|iwannaread.*|\(not the test's\)|\(a window that is not the test's\)|\(none\)|)$" | sort -u)
if [ -n "$left" ]; then
  note "FATAL $(wc -l <<<"$left") window titles that are not the test's survived the redaction"
  exit 1
fi
cat "$r/checks.txt" >>"$summary" 2>/dev/null
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
! grep -q '^FAIL' "$r/checks.txt"
