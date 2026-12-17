#!/usr/bin/env bash
# Release QA on an Xorg session (docs/phase2/release-qa.md): Xvfb + Openbox
# (+ picom in x11-run.sh).
#
#   nix develop -c scripts/qa/x11.sh <display> <out-dir> native|flatpak
#
# native: scripts/e2e/x11-run.sh with the Nix package's `iwannaread` (the
#   test tools from target/): X11 overlay, X11 window capture, the XGrabKey
#   hotkey, pause, OCR never reading the overlay, the mini novel.
# flatpak: the bundle has no X11 socket (README "Platforms"): on a session
#   with no Wayland at all, `probe` must report no backend and `run` must
#   exit with status 3 and say why.
set -uo pipefail
disp=${1:?display}; outdir=${2:?out dir}; mode=${3:?native|flatpak}
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$outdir"; out=$(cd "$outdir" && pwd)
nixpkg=$root/.cache/packaging/nix-result
if [ "$mode" = native ]; then
  bin=$root/.cache/qa/x11-bin; rm -rf "$bin"; mkdir -p "$bin"
  # The package without the dev shell's fonts and libraries (the game keeps
  # them: iwr-stimulus --cjk-font needs IWR_FONT_REGULAR).
  printf '#!/bin/sh\nexec env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH -u ORT_LIB_LOCATION -u ORT_PREFER_DYNAMIC_LINK %s "$@"\n' \
    "$nixpkg/bin/iwannaread" >"$bin/iwannaread"
  chmod +x "$bin/iwannaread"
  for b in iwr-stimulus iwr-novel; do ln -s "$root/target/release/$b" "$bin/$b"; done
  ln -s "$root/target/debug/iwr-x11-probe" "$bin/iwr-x11-probe"
  main=$(cd "$root" && git rev-parse --path-format=absolute --git-common-dir)
  exec env IWR_MODELS_DIR="${IWR_MODELS_DIR:-$(dirname "$main")/.cache/models}" IWR_X11_E2E_BIN="$bin" \
    "$root/scripts/e2e/x11-run.sh" "$disp" "$out"
fi
p=x11-flatpak
st=$root/.cache/sessions/qa-x11-$disp
"$root/scripts/x11/session.sh" start "$disp" "$st" openbox >"$out/$p-harness.log" 2>&1 || { echo "x11 failed"; exit 1; }
trap '"$root/scripts/x11/session.sh" stop "$st" >>"$out/$p-harness.log" 2>&1' EXIT
# shellcheck disable=SC1091
source "$st/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS IWR_CONTROL_SOCKET
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
fphome=$st/home; mkdir -p "$fphome"
fp_user=$root/.cache/packaging/flatpak-test-user
fail=0; results=()
check() { local n=$1; shift; if "$@"; then results+=("{\"check\":\"$n\",\"pass\":true}"); echo "PASS $n"
  else results+=("{\"check\":\"$n\",\"pass\":false}"); echo "FAIL $n"; fail=1; fi; }
fprun() { (cd "$XDG_RUNTIME_DIR" && dbus-run-session -- env HOME="$fphome" FLATPAK_USER_DIR="$fp_user" timeout 120 flatpak run --user "$@"); }
fprun --command=iwannaread com.lightningstudiosoft.iwannaread probe >"$out/$p-probe.json" 2>"$out/$p-probe.stderr"; rc=$?
check probe_reports_no_backend test "$rc" -ne 0
check probe_sees_no_overlay_backend jq -e '.backend == null' "$out/$p-probe.json"
fprun --env=IWR_NO_SETUP=1 --env=IWR_NO_HOTKEYS=1 com.lightningstudiosoft.iwannaread run --translator opus-mt >"$out/$p-run.stdout" 2>"$out/$p-run.stderr"; rc=$?
echo "run exit status: $rc" >>"$out/$p-run.stderr"
check run_exits_3_not_a_crash test "$rc" -eq 3
check run_says_why grep -q "no implemented overlay backend" "$out/$p-run.stderr"
{ echo "{\"kind\":\"$p\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
