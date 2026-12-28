#!/usr/bin/env bash
# The Win32 overlay backend on a real Windows desktop, driven from Linux
# (docs/phase3/win32-backend.md). From the repo root:
#
#   IWR_WIN_HOST=user@host nix develop -c scripts/windows/overlay-e2e.sh [out-dir]
#
# 1. copies the tree to ~/iwannaread-test on the Windows PC and builds there
#    natively (MSVC) with scripts/windows/sync.sh: `iwannaread`, and the S6
#    spike's test game and guarded probe (iwr-w32-game, iwr-w32-probe);
# 2. stages them in ~/iwannaread-test/.cache/win32-e2e/bin with ONNX
#    Runtime's DLL and the bundled CJK font (the dev shell's
#    IWR_FONT_REGULAR), so a rebuild never overwrites a running .exe;
# 3. runs overlay-e2e.ps1 on the logged-in desktop through
#    spikes/win32-overlay/scripts/windows-session.ps1 and waits for it;
# 4. fetches the logs and captures, keeps only the test's own windows in the
#    logs, converts the captures to PNG and adds the image checks.
#
# The PC is a person's desktop (agent-notes/machines.md "Windows test
# machine"): the test's windows cover its monitors for about two minutes,
# overlay-e2e.ps1 will not start if the desktop was used in the last minute,
# and every injected click is guarded to land only on the test's own windows.
# Run it under the machine's lock when other jobs share the PC.
#
# Env: W32E_MONITOR / W32E_OTHER (monitor indexes), W32E_SKIP_BUILD=1.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
repo=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$repo/.cache/win32-e2e/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
font=${IWR_FONT_REGULAR:?run inside nix develop (IWR_FONT_REGULAR names the bundled CJK font)}
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || {
  note "FATAL cannot reach the Windows PC"
  exit 1
}
tree="$home\\iwannaread-test"
run="$tree\\.cache\\win32-e2e"
note "# win32 overlay e2e $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD || echo '+dirty')"
note "free memory: $(ssh_ 'systeminfo | find "Available Physical"' | tr -d '\r' | sed 's/  */ /g')"

# 1. Build (one cargo at a time, -j 8, so the desktop stays usable). The spike
# builds into the workspace's target, which survives a clean of the copy.
if [ "${W32E_SKIP_BUILD:-}" != 1 ]; then
  for m in "-p iwannaread" "--manifest-path spikes/win32-overlay/Cargo.toml --target-dir target/w32-spike"; do
    if "$repo/scripts/windows/sync.sh" run "build -j 8 $m" >/dev/null; then
      note "built $m: $(grep -E '^ *Finished' "$repo/.cache/windows/win-run.log" | tr -d '\r')"
    else
      note "FATAL build of $m failed (.cache/windows/win-run.log)"
      tail -30 "$repo/.cache/windows/win-run.log"
      exit 1
    fi
  done
fi

# 2. Stage the programs, the DLL and the font.
ssh_ "powershell -NoProfile -Command \"New-Item -ItemType Directory -Force '$run\\bin' | Out-Null\""
if [ "$(ssh_ "powershell -NoProfile -Command \"if (Test-Path '$run\\bin\\NotoSansCJK-Regular.ttc') { (Get-Item '$run\\bin\\NotoSansCJK-Regular.ttc').Length }\"" | tr -dc '0-9')" != "$(stat -Lc %s "$font")" ]; then
  scp -q "$font" "$host:iwannaread-test/.cache/win32-e2e/bin/NotoSansCJK-Regular.ttc" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2)
fi
# A rerun without a build keeps the staged programs: by then the shared copy's
# target may hold another branch's build.
copy="Copy-Item -Force '$tree\\target\\debug\\iwannaread.exe','$tree\\target\\w32-spike\\debug\\iwr-w32-game.exe','$tree\\target\\w32-spike\\debug\\iwr-w32-probe.exe','$tree\\.cache\\ort\\pkg\\runtimes\\win-x64\\native\\onnxruntime.dll' '$run\\bin\\';"
[ "${W32E_SKIP_BUILD:-}" = 1 ] && copy=
ssh_ "powershell -NoProfile -Command \"$copy Get-FileHash '$run\\bin\\*.exe','$run\\bin\\*.ttc' -Algorithm SHA256 | ForEach-Object { \$_.Hash.ToLower() + '  ' + (Split-Path -Leaf \$_.Path) }\"" |
  tr -d '\r' | sed 's/^/  /' | tee -a "$summary"
note "font: $(basename "$font") ($(sha256sum "$font" | cut -c1-64))"

# The scripts go next to the programs: another job may empty the shared copy
# between a build and a run (W32E_SKIP_BUILD=1 reruns from the staging folder).
scp -q "$repo/scripts/windows/overlay-e2e.ps1" "$repo/spikes/win32-overlay/scripts/windows-session.ps1" \
  "$host:iwannaread-test/.cache/win32-e2e/" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2)
# 3. Run on the desktop.
args="-Run $run"
[ -n "${W32E_MONITOR:-}" ] && args+=" -Monitor $W32E_MONITOR"
[ -n "${W32E_OTHER:-}" ] && args+=" -Other $W32E_OTHER"
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$run\\windows-session.ps1\" -Script \"$run\\overlay-e2e.ps1\" -Done \"$run\\done.txt\" -Timeout 900 -ScriptArgs \"$args\"" |
  tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
# Nothing of ours may stay running there (give exiting processes a moment).
sleep 3
ssh_ 'tasklist /fi "imagename eq iwannaread.exe" /fo csv /nh & tasklist /fi "imagename eq iwr-w32-game.exe" /fo csv /nh' |
  tr -d '\r' | grep -i '\.exe' && note "WARNING test programs still running on the PC"

# 4. Results.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-test/.cache/win32-e2e/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "${r:?}/bin" "$r/launch.vbs" "$r"/*.ps1
for f in "$r"/*.txt "$r"/*.log "$r"/*.tsv "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  # PowerShell writes a BOM with -Encoding UTF8, and CRLF.
  sed -i '1s/^\xEF\xBB\xBF//; s/\r$//' "$f"
  # The account's name: its home folder (paths in logs and the status's
  # settings file) and the control pipe, which is named after it.
  perl -pi -e 's/([A-Za-z]:(?:\\\\|\\)Users(?:\\\\|\\))[^\\"\s\/]+/${1}USER/g;
    s/(pipe(?:\\\\|\\)iwannaread-)[A-Za-z0-9_.-]+/${1}USER/g' "$f"
  # The backend logs the class of a window covering the overlay: keep
  # Windows' own shell classes, write any other program's as "app".
  perl -pi -e 's/\bclass="(?!(?:Shell_TrayWnd|Shell_SecondaryTrayWnd|ThumbnailDeviceHelperWnd|Progman|WorkerW|Windows\.UI\.Core\.CoreWindow|ApplicationFrameWindow|NotifyIconOverflowWindow|TopLevelWindowForOverflowXamlIsland|XamlExplorerHostIslandWindow|tooltips_class32|#32768|Xaml_WindowedPopupClass|Shell_InputSwitchTopLevelWindow|IwrLayerInput|IwrLayer[A-Za-z]*)")[^"]*"/class="app"/g' "$f"
done
# The probe lists every visible window and the logs record the foreground
# window: keep only the test's own windows (GAME*, iwannaread*) by name.
redact='walk(if type == "object" and has("title") and has("class")
  and ((.title | tostring | test("^(GAME|iwannaread)")) | not)
  then {hwnd: "-", title: "(not the test'"'"'s)", class: "-", pid: 0} else . end)'
for f in "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  jq -c "$redact" "$f" >"$f.tmp" 2>/dev/null && mv "$f.tmp" "$f" || rm -f "$f.tmp"
done
left=$({
  cat "$r"/*.json "$r"/*.jsonl 2>/dev/null | jq -r '.. | objects | select(has("title")) | .title | tostring' 2>/dev/null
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
for p in "$r"/shots/*.png; do
  [ -f "$p" ] || continue
  n=$(basename "$p" .png)
  case $n in
    00-game-only)
      # The test game draws its own dialogue box: its colour is the main one.
      pcheck "screen capture $n is the game (mostly 40,120,200)" \
        test "$(magick "$p" -format %c histogram:info:- | sort -rn | head -1 | grep -o 'srgb([0-9,]*)')" = "srgb(40,120,200)" ;;
    06-hidden)
      pcheck "screen capture $n shows only the game (one colour, 40,120,200)" \
        test "$(magick "$p" -format '%k %[fx:round(255*p{0,0}.r)],%[fx:round(255*p{0,0}.g)],%[fx:round(255*p{0,0}.b)]' info:)" = "1 40,120,200" ;;
    10-excluded)
      pcheck "the capture of the overlay excluded from capture holds only the game (one colour, 40,120,200)" \
        test "$(magick "$p" -format '%k %[fx:round(255*p{0,0}.r)],%[fx:round(255*p{0,0}.g)],%[fx:round(255*p{0,0}.b)]' info:)" = "1 40,120,200" ;;
    *)
      pcheck "screen capture $n shows the overlay (more than 16 colours)" test "$(magick "$p" -format '%k' info:)" -gt 16
      # Text drawn: near-white pixels somewhere in the capture.
      pcheck "screen capture $n has white text pixels" \
        test "$(magick "$p" -colorspace gray -format '%[fx:round(255*maxima)]' info:)" -ge 230 ;;
  esac
done
# The theme's colours on the screen (overlay-e2e.ps1 "colours:" checks read the
# pixels live; these read the committed captures): the bar's backplate covers
# much of 01b, and the settings sheet's background shows between its cards in
# 08b (the cards are the commonest colour there). An sRGB surface format drew
# about 50,57,70 and 70,73,84 instead: 50 % and 14 % of those two captures, and
# none of the theme's colours.
# A histogram line is "count: (r,g,b[,a]) #hex name", the name `srgba(...)`
# for a capture with alpha or a word like `black`: read the numbers.
dominant() {
  magick "$1" -format %c histogram:info:- | sort -rn |
    sed -E 's/^ *[0-9]+: \(([0-9]+),([0-9]+),([0-9]+).*/\1,\2,\3/' | grep -v -x '40,120,200' | head -1
}
share() { # image want tol: the whole percentage of pixels within tol of want on each channel
  magick "$1" -format %c histogram:info:- |
    sed -E 's/^ *([0-9]+): \(([0-9]+),([0-9]+),([0-9]+).*/\1 \2 \3 \4/' |
    awk -v w="$2" -v t="$3" 'BEGIN { split(w, a, ",") } { n += $1; ok = 1; for (i = 1; i <= 3; i++) { d = $(i + 1) - a[i]; if (d < 0) d = -d; if (d > t) ok = 0 } if (ok) m += $1 } END { printf "%d\n", n ? 100 * m / n : 0 }'
}
for c in "01b-subtitle-opaque 8,10,15 20" "08b-settings-sheet 15,17,23 5"; do
  set -- $c
  [ -f "$r/shots/$1.png" ] || continue
  pct=$(share "$r/shots/$1.png" "$2" 6)
  echo "colour $1: the theme's $2 (within 6) covers $pct %; the commonest non-game colour is $(dominant "$r/shots/$1.png")" >>"$summary"
  pcheck "screen capture $1: the theme's $2 (within 6) covers $pct % of it, at least $3 %" test "$pct" -ge "$3"
done
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
! grep -q '^FAIL' "$r/checks.txt"
