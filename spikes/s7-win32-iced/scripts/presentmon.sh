#!/usr/bin/env bash
# S7 on real Windows, part 2, driven from Linux: PresentMon under the overlay
# and WDA_EXCLUDEFROMCAPTURE against Windows.Graphics.Capture and DXGI desktop
# duplication. From the repo root:
#
#   IWR_WIN_HOST=user@host nix develop -c spikes/s7-win32-iced/scripts/presentmon.sh [out-dir]
#
# 1. makes sure the pinned PresentMon console exe is in
#    ~/iwannaread-test/tools/presentmon on the PC (downloaded once from the
#    GameTechDev/PresentMon GitHub release, sha256 checked every run; no
#    installer, no service);
# 2. builds the S6 spike, this spike and iwr-novel there (scripts/windows/sync.sh,
#    one cargo at a time, -j 8) and stages the five programs in
#    ~/iwannaread-test/.cache/s7-pm/bin;
# 3. runs presentmon.ps1 on the logged-in desktop through S6's
#    windows-session.ps1 and waits for it;
# 4. fetches the results, keeps only the test's processes in the CSVs and the
#    test's windows in the logs, converts the crops to PNG and writes
#    presentmon-summary.tsv.
#
# The PC is a person's desktop (agent-notes/machines.md "Windows test machine"):
# presentmon.ps1 will not start if the desktop was used in the last minute
# (PMW_FORCE=1 overrides) and covers one monitor for about two minutes.
# Env: PMW_MONITOR, PMW_SECONDS, PMW_SKIP_BUILD=1, PMW_FETCH_ONLY=1.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${1:-$repo/.cache/s7-pm/latest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(grep -v 'post-quantum\|store now\|upgraded' >&2); }
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

# The pinned release: https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.0
pm_ver=2.6.0
pm_name=PresentMon-$pm_ver-x64.exe
pm_url=https://github.com/GameTechDev/PresentMon/releases/download/v$pm_ver/$pm_name
pm_sha=b2a706bc6ad475749e3b7e3409263aa1e6906d45bdcf993f6dbc0f660188f1af

home=$(ssh_ 'echo %USERPROFILE%' | tr -d '\r')
[ -n "$home" ] || {
  note "FATAL cannot reach $host"
  exit 1
}
tree="$home\\iwannaread-test"
run="$tree\\.cache\\s7-pm"
pm="$tree\\tools\\presentmon\\$pm_name"
note "# s7-win32-iced presentmon $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- spikes/s7-win32-iced spikes/win32-overlay || echo '+dirty')"
note "free memory: $(ssh_ 'systeminfo | find "Available Physical"' | tr -d '\r' | sed 's/  */ /g')"

# PMW_FETCH_ONLY=1: only fetch and process the last run's results again.
if [ "${PMW_FETCH_ONLY:-}" != 1 ]; then
# 1. PresentMon: download once, check the sha256 every run.
got=$(ssh_ "powershell -NoProfile -Command \"\$ErrorActionPreference='Stop'; \$f='$pm'; New-Item -ItemType Directory -Force (Split-Path \$f) | Out-Null; if (-not (Test-Path \$f)) { curl.exe -sSfL -o \$f '$pm_url' }; \$h=(Get-FileHash \$f -Algorithm SHA256).Hash.ToLower(); if (\$h -ne '$pm_sha') { Remove-Item -Force \$f }; \$h\"" | tr -d '\r')
if [ "$got" != "$pm_sha" ]; then
  note "FATAL $pm_name sha256 is '$got', expected $pm_sha (the file was removed)"
  exit 1
fi
note "presentmon $pm_name sha256 $got (pinned) at tools\\presentmon"

# 2. Build and stage.
if [ "${PMW_SKIP_BUILD:-}" != 1 ]; then
  for m in "--manifest-path spikes/win32-overlay/Cargo.toml" "--manifest-path spikes/s7-win32-iced/Cargo.toml" "-p iwr-minigames --bin iwr-novel"; do
    if "$repo/scripts/windows/sync.sh" run "build -j 8 $m" >/dev/null; then
      note "built $m: $(grep -E '^ *Finished' "$repo/.cache/windows/win-run.log" | tr -d '\r')"
    else
      note "FATAL build of $m failed (.cache/windows/win-run.log)"
      tail -30 "$repo/.cache/windows/win-run.log"
      exit 1
    fi
  done
fi
ssh_ "powershell -NoProfile -Command \"New-Item -ItemType Directory -Force '$run\\bin' | Out-Null; Copy-Item -Force '$tree\\spikes\\s7-win32-iced\\target\\debug\\iwr-s7-overlay.exe','$tree\\spikes\\s7-win32-iced\\target\\debug\\iwr-s7-capture.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-game.exe','$tree\\spikes\\win32-overlay\\target\\debug\\iwr-w32-probe.exe','$tree\\target\\debug\\iwr-novel.exe' '$run\\bin\\'; Get-FileHash '$run\\bin\\*.exe' -Algorithm SHA256 | ForEach-Object { \$_.Hash.ToLower() + '  ' + (Split-Path -Leaf \$_.Path) }\"" |
  tr -d '\r' | sed 's/^/  /' | tee -a "$summary"

# 3. Run on the desktop.
args="-Run $run -PresentMon $pm"
[ -n "${PMW_MONITOR:-}" ] && args+=" -Monitor $PMW_MONITOR"
[ -n "${PMW_SECONDS:-}" ] && args+=" -Seconds $PMW_SECONDS"
[ "${PMW_FORCE:-}" = 1 ] && args+=" -Force"
ssh_ "powershell -NoProfile -ExecutionPolicy Bypass -File \"$tree\\spikes\\win32-overlay\\scripts\\windows-session.ps1\" -Script \"$tree\\spikes\\s7-win32-iced\\scripts\\presentmon.ps1\" -Done \"$run\\done.txt\" -Timeout 600 -ScriptArgs \"$args\"" |
  tr -d '\r' | sed 's/^/session: /' | tee -a "$summary"
sleep 3
ssh_ 'tasklist /fo csv /nh' | tr -d '\r' | grep -i -E '^"(iwr-[a-z0-9-]+|PresentMon-[0-9.]+-x64)\.exe"' | cut -d, -f1 |
  sed 's/^/still running: /' | tee -a "$summary" | grep -q . && note "WARNING test programs still running on the PC"
fi

# 4. Results.
rm -rf "$out/run"
mkdir -p "$out/run"
scp -q -r "$host:iwannaread-test/.cache/s7-pm/*" "$out/run/" 2>/dev/null
r=$out/run
rm -rf "$r/bin" "$r/launch.vbs"
for f in "$r"/*.txt "$r"/*.log "$r"/*.csv "$r"/*.json "$r"/*.jsonl "$r"/*.err; do
  [ -f "$f" ] && tr -d '\r' <"$f" | sed '1s/^\xEF\xBB\xBF//' >"$f.tmp" && mv "$f.tmp" "$f"
done
# CSVs: only the test's processes (PresentMon was told to record only them;
# this enforces it), by the Application column.
for f in "$r"/pm-*.csv; do
  [ -f "$f" ] || continue
  awk -F, 'NR == 1 { for (i = 1; i <= NF; i++) if ($i == "Application") a = i; print; next }
    a && ($a == "iwr-novel.exe" || $a == "iwr-s7-overlay.exe") { print }' "$f" >"$f.tmp" && mv "$f.tmp" "$f"
done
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
foreign=$(cat "$r"/pm-*.log 2>/dev/null | grep -o -i -E '[a-z0-9_. -]+\.exe' | grep -v -i -E '^ *(iwr-novel|iwr-s7-overlay|PresentMon-[0-9.]+-x64)\.exe$' | sort -u)
if [ -n "$foreign" ]; then
  note "FATAL PresentMon's logs name $(wc -l <<<"$foreign") processes that are not the test's"
  exit 1
fi
for b in "$r"/shots/*.bmp; do
  [ -f "$b" ] || continue
  magick "$b" "${b%.bmp}.png" && rm "$b"
done
# Per case and process: frames, present modes, and the frame times.
{
  printf 'case\tapplication\tframes\tpresent_modes\truntime\tsync_interval\tms_between_presents_median\tp95\tms_between_display_change_median\tms_until_displayed_median\tdropped\n'
  for f in "$r"/pm-*.csv; do
    [ -f "$f" ] || continue
    c=$(basename "$f" .csv)
    c=${c#pm-}
    awk -F, -v c="$c" '
      NR == 1 { for (i = 1; i <= NF; i++) h[$i] = i; next }
      { app = $h["Application"]; n[app]++
        mode[app, $h["PresentMode"]]++; modes[app] = modes[app] SUBSEP $h["PresentMode"]
        rt[app] = $h["Runtime"]; si[app] = $h["SyncInterval"]
        bp[app, n[app]] = $h["msBetweenPresents"] + 0
        if ($h["msBetweenDisplayChange"] != "" && $h["msBetweenDisplayChange"] + 0 > 0) { nd[app]++; bd[app, nd[app]] = $h["msBetweenDisplayChange"] + 0 }
        if ($h["msUntilDisplayed"] != "" && $h["msUntilDisplayed"] + 0 > 0) { nu[app]++; ud[app, nu[app]] = $h["msUntilDisplayed"] + 0 }
        dr[app] += ($h["Dropped"] + 0) }
      function sortq(arr, app, k, q,   i, j, t, v) {
        if (k == 0) return "-"
        for (i = 1; i <= k; i++) v[i] = arr[app, i]
        for (i = 2; i <= k; i++) { t = v[i]; for (j = i - 1; j >= 1 && v[j] > t; j--) v[j + 1] = v[j]; v[j + 1] = t }
        i = int(q * (k - 1)) + 1
        return sprintf("%.2f", v[i])
      }
      END { for (app in n) {
          s = ""; split(modes[app], ms, SUBSEP); delete seen
          for (i in ms) if (ms[i] != "" && !(ms[i] in seen)) { seen[ms[i]] = 1; s = s (s == "" ? "" : "; ") ms[i] " x" mode[app, ms[i]] }
          printf "%s\t%s\t%d\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%d\n", c, app, n[app], s, rt[app], si[app],
            sortq(bp, app, n[app], 0.5), sortq(bp, app, n[app], 0.95), sortq(bd, app, nd[app], 0.5), sortq(ud, app, nu[app], 0.5), dr[app] } }' "$f"
  done
} >"$r/presentmon-summary.tsv"
column -t -s $'\t' "$r/presentmon-summary.tsv" | tee -a "$summary"
note "checks: $(grep -c '^PASS' "$r/checks.txt") passed, $(grep -c '^FAIL' "$r/checks.txt") failed"
grep '^FAIL' "$r/checks.txt" | tee -a "$summary"
! grep -q '^FAIL' "$r/checks.txt"
