#!/usr/bin/env bash
# Release QA on GNOME (docs/phase2/release-qa.md): headless GNOME Shell with
# the real xdg-desktop-portal-gnome (scripts/gnome/session.sh, displays N and
# N+1), the mini visual novel fullscreen as a Wayland client.
#
#   nix develop .#gnome -c scripts/qa/gnome.sh <display> <out-dir> native|flatpak
#
# native: the Nix package (.cache/packaging/nix-result) runs `run --capture
#   portal --translator opus-mt`; the portal's dialog is answered with
#   Mutter's own virtual pointer (Window tab, the game, Share). Checks: the X11
#   overlay through XWayland, portal capture that leaves the overlay out, a
#   translated line drawn, OCR never reading the overlay, the game keeping the
#   focus (Mutter's view), ctl pause/resume, idle CPU and memory.
# flatpak: the bundle from the scratch test installation. GNOME has no
#   layer-shell and the Flatpak has no X11 socket, so `probe` must report no
#   backend and `run` must exit with status 3 and say why (README "Platforms").
set -uo pipefail
disp=${1:?display}; outdir=${2:?out dir}; mode=${3:?native|flatpak}
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$outdir"; out=$(cd "$outdir" && pwd)
p=gnome-$mode
rm -f "$out/$p"-*
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
st=$root/.cache/sessions/qa-gnome-$disp
rm -rf "$st"; mkdir -p "$st"
rel=$root/target/release
nixpkg=$root/.cache/packaging/nix-result
fp_user=$root/.cache/packaging/flatpak-test-user
appid=com.lightningstudiosoft.iwannaread
main=$(cd "$root" && git rev-parse --path-format=absolute --git-common-dir)
devcache=$(dirname "$main")/.cache/models
fail=0; results=()
check() { local n=$1; shift; if "$@"; then results+=("{\"check\":\"$n\",\"pass\":true}"); echo "PASS $n"
  else results+=("{\"check\":\"$n\",\"pass\":false}"); echo "FAIL $n"; fail=1; fi; }
pids=()
cleanup() {
  [ -n "${app_pid:-}" ] && { app_ctl quit >/dev/null 2>&1; sleep 2; kill "$app_pid" 2>/dev/null; }
  for x in "${pids[@]}"; do kill "$x" 2>/dev/null; done
  "$root/spikes/capture/portal-persist/scripts/portals.sh" stop "$st" >>"$out/$p-harness.log" 2>&1
  "$root/scripts/gnome/session.sh" stop "$st" >>"$out/$p-harness.log" 2>&1
}
trap cleanup EXIT
"$root/scripts/gnome/session.sh" start "$disp" "$st" >"$out/$p-harness.log" 2>&1 || { echo "gnome failed"; tail "$out/$p-harness.log"; exit 1; }
# shellcheck disable=SC1091
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "${DBUS_SESSION_BUS_ADDRESS:-}" in "" | */run/user/*) echo "refusing the bus" >&2; exit 2 ;; esac
"$root/spikes/capture/portal-persist/scripts/portals.sh" start gnome "$st" "$st/persist" >>"$out/$p-harness.log" 2>&1 \
  || { echo "portals failed"; exit 1; }
# shellcheck disable=SC1091
[ -f "$st/portal-env" ] && source "$st/portal-env"
export IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
gnome_shot() { "$root/scripts/gnome/shot.sh" "$st" "$out/$1"; }
gin() { "$root/scripts/gnome/input.sh" "$st" "$@" >/dev/null; }
la0=$(cat /proc/loadavg)

if [ "$mode" = flatpak ]; then
  unset IWR_CONTROL_SOCKET
  fphome=$st/home; mkdir -p "$fphome"
  fp() { HOME=$fphome FLATPAK_USER_DIR=$fp_user flatpak "$@"; }
  app_ctl() { :; }
  fp run --user --command=iwannaread "$appid" probe >"$out/$p-probe.json" 2>"$out/$p-probe.stderr"; rc=$?
  check probe_reports_no_backend test "$rc" -ne 0
  check probe_sees_no_overlay_backend jq -e '.backend == null' "$out/$p-probe.json"
  (cd "$XDG_RUNTIME_DIR" && timeout 120 env HOME="$fphome" FLATPAK_USER_DIR="$fp_user" flatpak run --user \
    --env=IWR_NO_SETUP=1 --env=IWR_NO_HOTKEYS=1 "$appid" run --translator opus-mt) >"$out/$p-run.stdout" 2>"$out/$p-run.stderr"; rc=$?
  echo "run exit status: $rc" >>"$out/$p-run.stderr"
  check run_exits_3_not_a_crash test "$rc" -eq 3
  check run_says_why grep -q "no implemented overlay backend" "$out/$p-run.stderr"
  gnome_shot "$p-01-no-overlay.png"
else
  app_cmd=(env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH -u ORT_LIB_LOCATION -u ORT_PREFER_DYNAMIC_LINK
    "IWR_MODELS_DIR=$devcache" "RUST_LOG=warn,iwannaread=info" "$nixpkg/bin/iwannaread")
  app_ctl() { "$nixpkg/bin/iwannaread" ctl "$@"; }
  "$rel/iwr-novel" --fullscreen --autoplay --hold 6000 --seed 7 --title "iwr-novel" --log "$out/$p-game.jsonl" >"$out/$p-game.stderr" 2>&1 &
  pids+=($!)
  sleep 6
  "${app_cmd[@]}" probe >"$out/$p-probe.json" 2>/dev/null
  check probe_picks_x11 jq -e '.backend == "x11"' "$out/$p-probe.json"
  (cd "$XDG_RUNTIME_DIR" && exec "${app_cmd[@]}" run --capture portal --translator opus-mt --tm off \
    --log "$out/$p-pipeline.jsonl" --overlay-log "$out/$p-overlay.jsonl") >"$out/$p-app.stdout" 2>"$out/$p-app.stderr" &
  app_pid=$!
  dialog_up() { "$root/scripts/gnome/windows.sh" "$st" 2>/dev/null | grep -q xdg-desktop-portal-gnome; }
  # Above the game: the dialog opens behind the fullscreen window.
  dialog_on_top() {
    "$root/scripts/gnome/windows.sh" "$st" 2>/dev/null | jq -e '.stack_bottom_to_top
      | (map(.wm_class == "xdg-desktop-portal-gnome") | index(true)) as $d | (map(.title == "iwr-novel") | index(true)) as $g
      | $d != null and $g != null and $d > $g' >/dev/null
  }
  for _ in $(seq 240); do dialog_up && break; sleep 0.5; done
  check portal_dialog_shown dialog_up
  for _ in $(seq 20); do
    "$root/scripts/gnome/eval.sh" "$st" 'global.get_window_actors().map(a => a.meta_window).filter(w => w.get_wm_class() == "xdg-desktop-portal-gnome").map(w => { w.raise(); w.activate(global.get_current_time()); return w.title; })' >/dev/null
    sleep 0.5
    dialog_on_top && break
  done
  check portal_dialog_raised dialog_on_top
  sleep 1
  gnome_shot "$p-01-portal-picker.png"
  gin click 900 488; sleep 1.2; gin click 760 604; sleep 0.8; gin click 1245 329
  plog=$out/$p-pipeline.jsonl
  for _ in $(seq 600); do grep -q '"event":"translation"' "$plog" 2>/dev/null && break; sleep 0.2; done
  check first_line_translated grep -q '"event":"translation"' "$plog"
  sleep 2; gin move 1914 1074; sleep 0.5
  app_ctl status >"$out/$p-status.json" 2>&1
  gnome_shot "$p-02-translated.png"
  "$root/scripts/gnome/windows.sh" "$st" >"$out/$p-windows.json" 2>&1
  check overlay_is_x11 jq -e '.backend == "x11"' "$out/$p-status.json"
  check overlay_shows_english jq -e '.text | test("[A-Za-z]{3,}")' "$out/$p-status.json"
  check capture_is_portal_window_without_overlay jq -e -s \
    'map(select(.event == "capture_started"))[0] | .backend == "portal" and .excludes_overlays' "$plog"
  check ocr_never_read_the_overlay jq -e -s \
    '[.[] | select(.event == "line_found") | .text] | length > 0 and all(test("[぀-ヿ一-鿿]"))' "$plog"
  check game_keeps_focus jq -e '.focus_window.title == "iwr-novel"' "$out/$p-windows.json"
  check overlay_above_the_game jq -e '.stack_bottom_to_top | (map(.title == "iwr-novel") | index(true)) as $g
    | (map(((.wm_class // "") + " " + (.title // "")) | test("iwannaread"; "i")) | rindex(true)) as $o
    | $g != null and $o != null and $o > $g' "$out/$p-windows.json"
  paused_is() { [ "$(app_ctl status 2>/dev/null | jq -r .paused)" = "$1" ]; }
  wait_paused() { local i; for i in $(seq 50); do paused_is "$1" && return 0; sleep 0.1; done; return 1; }
  app_ctl pause >/dev/null 2>&1; check ctl_pause wait_paused true
  app_ctl resume >/dev/null 2>&1; check ctl_resume wait_paused false
  apid=$(pgrep -P "$app_pid" -x .iwannaread-wra || pgrep -P "$app_pid" || echo "$app_pid")
  for c in $(pgrep -P "$app_pid"); do [ "$(cat /proc/$c/comm)" = ".iwannaread-wra" ] && apid=$c; done
  ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }
  t0=$(ticks "$apid"); sleep 20; t1=$(ticks "$apid")
  cpu=$(awk "BEGIN{printf \"%.1f\", 100 * ($t1 - $t0) / $(getconf CLK_TCK) / 20}")
  rss=$(awk '/^VmRSS/ {printf "%.0f", $2 / 1024}' "/proc/$apid/status")
  jq -n --argjson cpu "$cpu" --argjson rss "$rss" --arg la "$(cat /proc/loadavg)" --arg comm "$(cat /proc/$apid/comm)" \
    '{idle_cpu_percent_of_one_core: $cpu, rss_mb: $rss, seconds: 20, loadavg: $la, process: $comm, note: "the novel autoplays: lines keep changing"}' >"$out/$p-idle.json"
  check rss_under_1500_mb test "$rss" -lt 1500
fi
{ echo "{\"kind\":\"$p\",\"loadavg_start\":\"$la0\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
command -v oxipng >/dev/null && oxipng -o 3 --strip safe -q "$out/$p"-*.png 2>/dev/null
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
