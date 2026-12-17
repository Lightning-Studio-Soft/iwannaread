#!/usr/bin/env bash
# S6 on real Windows, driven from Linux. From the repo root:
#
#   IWR_WIN_HOST=user@host nix develop -c spikes/win32-overlay/scripts/windows.sh [out-dir]
#
# 1. copies spikes/win32-overlay to ~/iwannaread-s6 on the Windows PC;
# 2. builds it there natively (MSVC, windows-build.ps1);
# 3. runs windows.ps1 on the logged-in desktop (windows-session.ps1: programs
#    started over SSH have no desktop) and waits for it;
# 4. fetches the logs and screen captures, converts the captures to PNG and
#    adds the checks that need image tools.
#
# The PC is a person's desktop (agent-notes/machines.md "Windows test machine"): the
# test's windows cover its monitors for about two minutes, windows.ps1 will
# not start if the desktop was used in the last minute (S6W_FORCE=1 overrides),
# and every injected click is guarded to land only on the test's own windows.
#
# Env: S6W_MONITOR / S6W_OTHER (monitor indexes, default: primary / the next),
# S6W_SKIP_BUILD=1.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${1:-$repo/.cache/s6-windows/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

# Windows paths, as the PC's home directory names them.
home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || {
  note "FATAL cannot reach $host"
  exit 1
}
dir="$home\\iwannaread-s6"
run="$dir\\run"
note "# s6-win32-windows $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- spikes/win32-overlay || echo '+dirty')"

# 1. Sources (the spike is its own Cargo workspace).
ssh_ "if not exist iwannaread-s6 mkdir iwannaread-s6" >/dev/null
tar -C "$here" --exclude=target -cf - Cargo.toml Cargo.lock src scripts | ssh_ 'tar -xf - -C iwannaread-s6'

# 2. Build.
if [ "${S6W_SKIP_BUILD:-}" != 1 ]; then
  ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$dir\\scripts\\windows-build.ps1\" -Run \"$run\"" \
    | tr -d '\r' | sed 's/^/  /' | tee -a "$summary"
  [ "${PIPESTATUS[0]}" = 0 ] || {
    note "FATAL build (see $run\\build.log on the PC)"
    exit 1
  }
fi

# 3. Run on the desktop.
# Paths without spaces: -ScriptArgs passes through cmd and powershell -File.
args="-Run $run"
[ -n "${S6W_MONITOR:-}" ] && args+=" -Monitor $S6W_MONITOR"
[ -n "${S6W_OTHER:-}" ] && args+=" -Other $S6W_OTHER"
[ "${S6W_FORCE:-}" = 1 ] && args+=" -Force"
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$dir\\scripts\\windows-session.ps1\" -Script \"$dir\\scripts\\windows.ps1\" -Done \"$run\\done.txt\" -Timeout 900 -ScriptArgs \"$args\"" \
  | tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"

# 4. Results.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-s6/run/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin"
tr -d '\r' <"$r/checks.txt" >"$r/checks.unix.txt" && mv "$r/checks.unix.txt" "$r/checks.txt"
# The probe lists every visible window on the desktop, and the overlay logs the
# windows above it: keep only the test's own windows (GAME*, iwannaread*) by
# name; every other window becomes a placeholder before anything is kept.
redact='walk(if type == "object" and has("title") and has("class")
  and ((.title | tostring | test("^(GAME|iwannaread)")) | not)
  then {hwnd: "-", title: "(not the test'"'"'s)", class: "-", pid: 0} else . end)'
for f in "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  tr -d '\r' <"$f" | jq -c "$redact" >"$f.tmp" && mv "$f.tmp" "$f"
done
left=$({
  cat "$r"/*.json "$r"/*.jsonl 2>/dev/null | jq -r '.. | objects | select(has("title")) | .title | tostring'
  # Titles quoted in the text logs, and the WindowFromPoint column.
  cat "$r"/*.txt "$r"/*.log 2>/dev/null | grep -o '"title":"[^"]*"' | sed 's/^"title":"//; s/"$//'
  tail -n +2 "$r/hit-matrix.tsv" 2>/dev/null | cut -f6 | grep -v -x -e - -e null
} | grep -v -E "^(GAME.*|iwannaread.*|\(not the test's\)|\(a window that is not the test's\)|\(none\)|)$" | sort -u)
if [ -n "$left" ]; then
  note "FATAL $(wc -l <<<"$left") window titles that are not the test's survived the redaction"
  exit 1
fi
for b in "$r"/shots/*.bmp; do
  [ -f "$b" ] || continue
  magick "$b" "${b%.bmp}.png" && rm "$b"
done
pcheck() { local name=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS $name" >>"$r/checks.txt"; else echo "FAIL $name" >>"$r/checks.txt"; fi; }
for p in "$r"/shots/*.png; do
  [ -f "$p" ] || continue
  n=$(basename "$p" .png)
  if [ "$n" = 02-excluded ]; then
    # Taken with WDA_EXCLUDEFROMCAPTURE on: only the game may be in it.
    pcheck "the capture taken with WDA_EXCLUDEFROMCAPTURE holds only the game (one colour, 40,120,200)" \
      test "$(magick "$p" -format '%k %[fx:round(255*p{0,0}.r)],%[fx:round(255*p{0,0}.g)],%[fx:round(255*p{0,0}.b)]' info:)" = "1 40,120,200"
  else
    pcheck "screen capture $n is not blank (more than one colour)" \
      test "$(magick "$p" -format '%k' info:)" -gt 1
  fi
done
# The panel text: white pixels in the middle of the panel (the capture is the
# panel with 40 px left and right and room above it; the panel is its bottom part).
if [ -f "$r/shots/01-reading.png" ]; then
  read -r w h < <(magick "$r/shots/01-reading.png" -format '%w %h' info:)
  pcheck "the translation text is drawn (white pixels in the panel, 01-reading)" \
    test "$(magick "$r/shots/01-reading.png" -crop "$((w / 2))x$((h / 6))+$((w / 4))+$((h - h / 4))" -colorspace gray -format '%[fx:round(255*maxima)]' info:)" -ge 240
fi
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
