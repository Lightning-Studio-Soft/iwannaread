#!/usr/bin/env bash
# Verify the vendored layershellev patch: on a compositor without layer-shell
# (Weston), iced_layershell returns an error instead of panicking, and normal
# startup detection refuses layer-shell with a clear reason.
#   scripts/e2e/no-panic.sh <display-number> <out-dir>      (inside nix develop)
set -uo pipefail
disp=${1:?display}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$out"; state=$root/.cache/sessions/no-panic-$disp; rm -rf "$state"
"$root/scripts/nested/session.sh" start weston "$disp" "$state" || exit 1
source "$state/env"
trap '"$root/scripts/nested/session.sh" stop "$state"' EXIT
fail=0
{
  echo "## wayland-info: layer-shell global present?"
  if wayland-info | grep -q zwlr_layer_shell_v1; then echo "yes"; else echo "no (expected on Weston)"; fi
  echo
  echo "## iwannaread probe"
  "$root/target/debug/iwannaread" probe; echo "exit=$?"
  echo
  echo "## iwannaread overlay (normal detection)"
  timeout 20 "$root/target/debug/iwannaread" overlay; echo "exit=$?"
  echo
  echo "## iwannaread overlay with IWR_FORCE_LAYER_SHELL=1 (iced_layershell meets the missing global)"
  RUST_BACKTRACE=1 IWR_FORCE_LAYER_SHELL=1 timeout 20 "$root/target/debug/iwannaread" overlay; echo "exit=$?"
} >"$out/weston-no-layer-shell.txt" 2>&1
cat "$out/weston-no-layer-shell.txt"
grep -q "panicked" "$out/weston-no-layer-shell.txt" && { echo "FAIL: a panic happened"; fail=1; }
grep -q "the application window could not be created" "$out/weston-no-layer-shell.txt" || { echo "FAIL: no WindowCreationFailed error"; fail=1; }
[ $fail = 0 ] && echo "PASS: error returned, no panic"
exit $fail
