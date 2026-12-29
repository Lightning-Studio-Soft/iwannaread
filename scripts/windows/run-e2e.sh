#!/usr/bin/env bash
# `iwannaread run` end to end on a real Windows desktop, driven from Linux
# (docs/phase3/app-windows.md). From the repo root, under the PC's lock:
#
#   IWR_WIN_HOST=user@host nix develop --builders '' -c scripts/windows/run-e2e.sh [out-dir]
#
# 1. copies the tree to ~/iwannaread-test on the Windows PC and builds there
#    natively (MSVC) with scripts/windows/sync.sh: `iwannaread` and the test
#    visual novel `iwr-stimulus`, then the S6 spike's guarded probe
#    (iwr-w32-probe);
# 2. stages them in ~/iwannaread-test/.cache/win-run-e2e/bin with ONNX
#    Runtime's DLL, the bundled CJK font (the dev shell's IWR_FONT_REGULAR) and
#    the VN script, so a rebuild never overwrites a running .exe;
# 3. runs run-e2e.ps1 on the logged-in desktop through
#    spikes/win32-overlay/scripts/windows-session.ps1 and waits for it;
# 4. fetches the logs and captures, keeps only the test's own windows in them,
#    converts the captures to PNG, adds the image checks and the latency table.
#
# The OCR and OPUS-MT models must be installed on the PC already (the
# platform models folder, %LOCALAPPDATA%\iwannaread\models); otherwise the
# app downloads them first (134 MB). The PC is a person's desktop
# (agent-notes/machines.md "Windows test machine"): run-e2e.ps1 will not start
# if the desktop was used in the last minute, and every injected click or key
# lands only on the test's own windows. Env: W32E_SKIP_BUILD=1, W32E_PROFILE=release
# (the app and the game; the default is debug), W32E_MONITOR (monitor index;
# default: the primary one), W32E_CARGO_EXTRA (more cargo
# arguments for the app's build, e.g. `--config profile.release.debug=1` for a
# release build whose crash stacks in crash.log have function names and lines).
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
repo=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$repo/.cache/win-run-e2e/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
font=${IWR_FONT_REGULAR:?run inside nix develop (IWR_FONT_REGULAR names the bundled CJK font)}
quiet() { grep -v 'post-quantum\|store now\|upgraded' >&2; }
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(quiet); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || {
  note "FATAL cannot reach the Windows PC"
  exit 1
}
tree="$home\\iwannaread-test"
run="$tree\\.cache\\win-run-e2e"
note "# iwannaread run e2e on Windows $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD || echo '+dirty')"

# 1. Build (one cargo at a time, -j 8, so the desktop stays usable).
prof=${W32E_PROFILE:-debug}
rel=; [ "$prof" = release ] && rel="--release "
note "profile: $prof"
if [ "${W32E_SKIP_BUILD:-}" != 1 ]; then
  for m in "$rel${W32E_CARGO_EXTRA:+$W32E_CARGO_EXTRA }-p iwannaread -p iwannaread-cli -p iwr-stimulus" "--manifest-path spikes/win32-overlay/Cargo.toml --target-dir target/w32-spike --bin iwr-w32-probe"; do
    if "$repo/scripts/windows/sync.sh" run "build -j 8 $m" >/dev/null; then
      note "built $m: $(grep -E '^ *Finished' "$repo/.cache/windows/win-run.log" | tr -d '\r')"
    else
      note "FATAL build of $m failed (.cache/windows/win-run.log)"
      tail -30 "$repo/.cache/windows/win-run.log"
      exit 1
    fi
  done
fi

# 2. Stage the programs, the DLL, the font and the script.
ssh_ "powershell -NoProfile -Command \"New-Item -ItemType Directory -Force '$run\\bin' | Out-Null\""
if [ "$(ssh_ "powershell -NoProfile -Command \"if (Test-Path '$run\\bin\\NotoSansCJK-Regular.ttc') { (Get-Item '$run\\bin\\NotoSansCJK-Regular.ttc').Length }\"" | tr -dc '0-9')" != "$(stat -Lc %s "$font")" ]; then
  scp -q "$font" "$host:iwannaread-test/.cache/win-run-e2e/bin/NotoSansCJK-Regular.ttc" 2> >(quiet)
fi
scp -q "$repo/scripts/e2e/pipeline-vn.txt" "$host:iwannaread-test/.cache/win-run-e2e/bin/" 2> >(quiet)
copy="Copy-Item -Force '$tree\\target\\$prof\\iwannaread.exe','$tree\\target\\$prof\\iwr-stimulus.exe','$tree\\target\\w32-spike\\debug\\iwr-w32-probe.exe','$tree\\.cache\\ort\\pkg\\runtimes\\win-x64\\native\\onnxruntime.dll' '$run\\bin\\'; Copy-Item -Force '$tree\\target\\$prof\\iwannaread-cli.exe' '$run\\bin\\iwannaread.com';"
[ "${W32E_SKIP_BUILD:-}" = 1 ] && copy=
ssh_ "powershell -NoProfile -Command \"$copy Get-FileHash '$run\\bin\\*.exe','$run\\bin\\*.com','$run\\bin\\*.dll' -Algorithm SHA256 | ForEach-Object { \$_.Hash.ToLower() + '  ' + (Split-Path -Leaf \$_.Path) }\"" |
  tr -d '\r' | sed 's/^/  /' | tee -a "$summary"
note "models on the PC: $(ssh_ 'powershell -NoProfile -Command "if (Test-Path $env:LOCALAPPDATA\iwannaread\models) { (Get-ChildItem $env:LOCALAPPDATA\iwannaread\models -Directory).Name -join \" \" } else { \"none\" }"' | tr -d '\r')"
scp -q "$repo/scripts/windows/run-e2e.ps1" "$repo/spikes/win32-overlay/scripts/windows-session.ps1" \
  "$host:iwannaread-test/.cache/win-run-e2e/" 2> >(quiet)

# 3. Run on the desktop.
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$run\\windows-session.ps1\" -Script \"$run\\run-e2e.ps1\" -Done \"$run\\done.txt\" -Timeout 4800 -ScriptArgs \"-Run $run${W32E_MONITOR:+ -Monitor $W32E_MONITOR}\"" |
  tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
sleep 3
ssh_ 'tasklist /fi "imagename eq iwannaread.exe" /fo csv /nh & tasklist /fi "imagename eq iwr-stimulus.exe" /fo csv /nh & tasklist /fi "imagename eq llama-server.exe" /fo csv /nh' |
  tr -d '\r' | grep -i '\.exe' && note "WARNING test programs still running on the PC"

# 4. Results.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-test/.cache/win-run-e2e/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin" "$r/cfg-backup" "$r/launch.vbs" "$r"/*.ps1 "$r"/tm.sqlite*
for f in "$r"/*.txt "$r"/*.log "$r"/*.json "$r"/*.jsonl; do
  [ -f "$f" ] || continue
  sed -i '1s/^\xEF\xBB\xBF//; s/\r$//' "$f"
  # The account's name: its home folder and the control pipe named after it.
  perl -pi -e 's/([A-Za-z]:(?:\\\\|\\)Users(?:\\\\|\\))[^\\"\s\/]+/${1}USER/g;
    s/(pipe(?:\\\\|\\)iwannaread-)[A-Za-z0-9_.-]+/${1}USER/g;
    s/(https?:\/\/)[0-9.]+(:[0-9]+)/${1}HOST${2}/g' "$f"
done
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
} | grep -v -E "^(GAME.*|iwannaread.*|\(not the test's\)|\(a window that is not the test's\)|\(none\)|)$" | sort -u)
if [ -n "$left" ]; then
  note "FATAL $(wc -l <<<"$left") window titles that are not the test's survived the redaction"
  exit 1
fi
for b in "$r"/shots/*.bmp; do
  [ -f "$b" ] || continue
  magick "$b" "${b%.bmp}.png" && rm "$b"
done
# Dialog captures: grey out what can show a person's names and folders (the
# rectangles run-e2e.ps1 wrote, "x y w h" relative to the capture).
for g in "$r"/shots/*.grey.txt; do
  [ -f "$g" ] || continue
  p=${g%.grey.txt}.png
  [ -f "$p" ] || continue
  draw=()
  while read -r x y w h; do
    [ "${w:-0}" -gt 0 ] && [ "${h:-0}" -gt 0 ] && draw+=(-draw "rectangle $x,$y $((x + w - 1)),$((y + h - 1))")
  done < <(tr -d '\r' <"$g")
  magick "$p" -fill '#808080' "${draw[@]}" "$p"
  note "greyed out $((${#draw[@]} / 2)) regions in $(basename "$p")"
done
pcheck() {
  local name=$1
  shift
  if "$@" >/dev/null 2>&1; then echo "PASS $name" >>"$r/checks.txt"; else echo "FAIL $name" >>"$r/checks.txt"; fi
}
for p in "$r"/shots/*.png; do
  [ -f "$p" ] || continue
  n=$(basename "$p" .png)
  pcheck "screen capture $n is a picture (more than 16 colours)" test "$(magick "$p" -format '%k' info:)" -gt 16
done
pcheck "the first line the pipeline read is Japanese (kana or kanji)" \
  jq -e -s '[.[] | select(.event == "line_found")][0].text | test("[぀-ヿ一-鿿]")' "$r/pipeline.jsonl"
pcheck "every translation is English by OPUS-MT or the translation memory" \
  jq -e -s '[.[] | select(.event == "translation")] | length > 0 and all(.translator == "opus-mt" or .translator == "translation-memory")' "$r/pipeline.jsonl"
# Latency: from the game putting a line on screen (line_shown, mono_ns) to the
# overlay presenting its translation (overlay_presented, t_ns), the same QPC
# clock. Lines the pipeline did not translate (paused) have no row.
if [ -f "$r/events.jsonl" ] && [ -f "$r/game.jsonl" ]; then
  jq -s -r --slurpfile ev "$r/events.jsonl" '
    [ $ev[] | select(.stage == "overlay_presented") | .t_ns ] as $pres
    | [ .[] | select(.event == "line_shown") | .mono_ns as $t
        | { n, shown_ns: $t, presented_ns: ([ $pres[] | select(. > $t) ] | min) } ]
    | (.[1:] | map(select(.presented_ns != null) | (.presented_ns - .shown_ns) / 1e6)) as $ms
    | "line_shown to overlay_presented (ms), lines 2+: " + ($ms | map(floor) | tostring)
      + "; median " + (($ms | sort | .[(length / 2 | floor)]) // "n/a" | tostring)' \
    "$r/game.jsonl" | tee -a "$summary" >"$r/latency.txt"
fi
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
! grep -q '^FAIL' "$r/checks.txt"
