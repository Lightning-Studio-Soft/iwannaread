#!/usr/bin/env bash
# S7 on real Windows, driven from Linux. From the repo root:
#
#   IWR_WIN_HOST=user@host nix develop -c spikes/s7-win32-iced/scripts/windows.sh [out-dir]
#
# 1. copies the tree to ~/iwannaread-test on the Windows PC and builds there
#    natively (MSVC) with scripts/windows/sync.sh: the S6 spike (its test game
#    and guarded probe), this one, and the novel mini game;
# 2. copies the four programs to ~/iwannaread-test/.cache/s7-run/bin, so a
#    rebuild never overwrites a running .exe;
# 3. runs windows.ps1 on the logged-in desktop through S6's
#    windows-session.ps1 and waits for it;
# 4. fetches the logs and captures, redacts every window that is not the
#    test's, converts the captures to PNG and adds the image checks.
#
# The PC is a person's desktop (agent-notes/machines.md "Windows test machine"): the
# test's windows cover its monitors for about two minutes, windows.ps1 will
# not start if the desktop was used in the last minute (S7W_FORCE=1
# overrides), and every injected click is guarded to land only on the test's
# own windows.
#
# Env: S7W_MONITOR / S7W_OTHER (monitor indexes), S7W_SKIP_BUILD=1.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${1:-$repo/.cache/s7-windows/latest}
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
run="$tree\\.cache\\s7-run"
note "# s7-win32-iced windows $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- spikes/s7-win32-iced spikes/win32-overlay || echo '+dirty')"
note "free memory: $(ssh_ 'systeminfo | find "Available Physical"' | tr -d '\r' | sed 's/  */ /g')"

# 1. Build (one cargo at a time, -j 8, so the desktop stays usable).
if [ "${S7W_SKIP_BUILD:-}" != 1 ]; then
  for m in "--manifest-path spikes/win32-overlay/Cargo.toml" "--manifest-path spikes/s7-win32-iced/Cargo.toml" "-p iwr-minigames --bin iwr-novel"; do
    if "$repo/scripts/windows/sync.sh" run "build -j 8 $m" >/dev/null; then
      note "built $m: $(grep -E '^ *Finished' "$repo/.cache/windows/win-run.log" | tr -d '\r')"
      # Warnings in the spikes themselves (the workspace's vendored iced_winit warns).
      note "  warnings outside third_party/: $(grep -A3 -E '^warning' "$repo/.cache/windows/win-run.log" | grep -E '^ *--> ' | grep -c -v -i -e third_party -e '[.]cargo')"
    else
      note "FATAL build of $m failed (.cache/windows/win-run.log)"
      tail -30 "$repo/.cache/windows/win-run.log"
      exit 1
    fi
  done
fi

# 2. Stage the programs.
ssh_ "powershell -NoProfile -Command \"New-Item -ItemType Directory -Force '$run\\bin' | Out-Null; Copy-Item -Force '$tree\\spikes\\s7-win32-iced\\target\\debug\\iwr-s7-overlay.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-game.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-probe.exe','$tree\\target\\debug\\iwr-novel.exe' '$run\\bin\\'; Get-FileHash '$run\\bin\\*.exe' -Algorithm SHA256 | ForEach-Object { \$_.Hash.ToLower() + '  ' + (Split-Path -Leaf \$_.Path) }\"" |
  tr -d '\r' | sed 's/^/  /' | tee -a "$summary"

# 3. Run on the desktop.
args="-Run $run"
[ -n "${S7W_MONITOR:-}" ] && args+=" -Monitor $S7W_MONITOR"
[ -n "${S7W_OTHER:-}" ] && args+=" -Other $S7W_OTHER"
[ "${S7W_FORCE:-}" = 1 ] && args+=" -Force"
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$tree\\spikes\\win32-overlay\\scripts\\windows-session.ps1\" -Script \"$tree\\spikes\\s7-win32-iced\\scripts\\windows.ps1\" -Done \"$run\\done.txt\" -Timeout 900 -ScriptArgs \"$args\"" |
  tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
# Nothing of ours may stay running there (give exiting processes a moment).
sleep 3
ssh_ 'tasklist /fi "imagename eq iwr-s7-overlay.exe" /fo csv /nh & tasklist /fi "imagename eq iwr-w32-game.exe" /fo csv /nh' |
  tr -d '\r' | grep -i '\.exe' && note "WARNING test programs still running on the PC"

# 4. Results.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-test/.cache/s7-run/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin" "$r/launch.vbs"
tr -d '\r' <"$r/checks.txt" >"$r/checks.unix.txt" && mv "$r/checks.unix.txt" "$r/checks.txt"
# The probe lists every visible window and the logs record the foreground
# window: keep only the test's own windows (GAME*, iwannaread*) by name.
redact='walk(if type == "object" and has("title") and has("class")
  and ((.title | tostring | test("^(GAME|iwannaread)")) | not)
  then {hwnd: "-", title: "(not the test'"'"'s)", class: "-", pid: 0} else . end)'
for f in "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  tr -d '\r' <"$f" | jq -c "$redact" >"$f.tmp" && mv "$f.tmp" "$f"
done
left=$({
  cat "$r"/*.json "$r"/*.jsonl 2>/dev/null | jq -r '.. | objects | select(has("title")) | .title | tostring'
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
pcheck() {
  local name=$1
  shift
  if "$@" >/dev/null 2>&1; then echo "PASS $name" >>"$r/checks.txt"; else echo "FAIL $name" >>"$r/checks.txt"; fi
}
# Brightest and darkest grey levels in a crop (W H X Y) of a capture.
maxgrey() { magick "$1" -crop "$2" -colorspace gray -format '%[fx:round(255*maxima)]' info:; }
mingrey() { magick "$1" -crop "$2" -colorspace gray -format '%[fx:round(255*minima)]' info:; }
for p in "$r"/shots/*.png; do
  [ -f "$p" ] || continue
  n=$(basename "$p" .png)
  if [ "$n" = 03-excluded ]; then
    pcheck "the capture taken with WDA_EXCLUDEFROMCAPTURE holds only the game (one colour, 40,120,200)" \
      test "$(magick "$p" -format '%k %[fx:round(255*p{0,0}.r)],%[fx:round(255*p{0,0}.g)],%[fx:round(255*p{0,0}.b)]' info:)" = "1 40,120,200"
  else
    pcheck "screen capture $n is not blank (more than one colour)" test "$(magick "$p" -format '%k' info:)" -gt 1
  fi
done
# Text drawn by iced: white translation pixels in the panel (the capture is the
# panel with a 40 px margin; the text is in its middle band), dark block text.
if [ -f "$r/shots/01-reading.png" ]; then
  read -r w h < <(magick "$r/shots/01-reading.png" -format '%w %h' info:)
  pcheck "iced drew the translation (white pixels in the panel, 01-reading)" \
    test "$(maxgrey "$r/shots/01-reading.png" "$((w / 2))x$((h / 3))+$((w / 4))+$((h / 3))")" -ge 240
fi
if [ -f "$r/shots/02-block.png" ]; then
  read -r w h < <(magick "$r/shots/02-block.png" -format '%w %h' info:)
  pcheck "iced drew the in-place block's text (dark pixels in the block, 02-block)" \
    test "$(mingrey "$r/shots/02-block.png" "$((w / 2))x$((h / 3))+$((w / 6))+$((h / 3))")" -le 60
fi
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
! grep -q '^FAIL' "$r/checks.txt"
