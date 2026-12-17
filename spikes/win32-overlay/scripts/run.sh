#!/usr/bin/env bash
# S6 (Win32 half): the throwaway Win32 overlay prototype under Wine. From the repo root:
#
#   nix develop -c spikes/win32-overlay/scripts/run.sh xvfb|multi [out-dir]
#
# xvfb:  Xvfb 1280x800 (display 230), no window manager, xcompmgr as the DWM
#        stand-in: topmost, click-through, focus, Arrange, per-pixel alpha,
#        display affinity, five hit-testing strategies.
# multi: a rootless Xorg with the dummy driver (display 231), two RandR
#        outputs side by side: monitor choice, moving between monitors, and
#        the same at 144 DPI.
#
# Env: S6_SKIP_BUILD=1, S6_DISPLAY (default 230/231), CARGO_TARGET_DIR
# (default /tmp/claude-1000/iwr-s6w-target, kept off the nearly full home disk).
#
# Everything Windows runs inside spikes/hooked-wine/scripts/sandbox.sh: private
# network, PID, /dev and /tmp, a private X server, a scratch prefix in
# /tmp/claude-1000. Prints one PASS/FAIL line per check.
set -uo pipefail
variant=${1:?usage: run.sh xvfb|multi [out-dir]}
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${2:-$repo/docs/verification/phase1/s6-win32}
mkdir -p "$out"
out=$(cd "$out" && pwd)
case $variant in
xvfb) display=${S6_DISPLAY:-230} ;;
multi) display=${S6_DISPLAY:-231} ;;
*)
  echo "the variant must be xvfb or multi" >&2
  exit 2
  ;;
esac
P=s6-win32-$variant
scratch=/tmp/claude-1000/iwr-s6w-$variant
run=$scratch/run
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/tmp/claude-1000/iwr-s6w-target}
bin=$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/debug
rm -f "$out/$P"-*
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

if [ "${S6_SKIP_BUILD:-}" != 1 ]; then
  nix develop "$repo#windows" -c cargo build --manifest-path "$here/Cargo.toml" --target x86_64-pc-windows-gnu \
    >"/tmp/claude-1000/iwr-s6w-build.log" 2>&1 || {
    note "FATAL build (see /tmp/claude-1000/iwr-s6w-build.log)"
    exit 1
  }
fi
store() { nix build --no-link --print-out-paths --inputs-from "$repo" "$1" | grep -v -- '-man$' | head -n1; }
wine=$(nix build --no-link --print-out-paths -f "$repo/spikes/hooked-wine/toolchain.nix" wine64)
xcompmgr=$(store nixpkgs#xcompmgr)
xrandr=$(store nixpkgs#xrandr)
xdpyinfo=$(store nixpkgs#xdpyinfo)
xorg=$(store nixpkgs#xorg-server)
dummy=$(store nixpkgs#xorg.xf86videodummy)

rm -rf "$scratch"
mkdir -p "$run"
note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- spikes/win32-overlay || echo '+dirty')"
note "host $(uname -sr), loadavg $(cut -d' ' -f1-3 /proc/loadavg)"
note "wine $wine"
note "compositing manager (DWM stand-in) $xcompmgr"
[ "$variant" = multi ] && note "X server: Xorg $xorg with $dummy" || note "X server: Xvfb (display :$display)"
(cd "$bin" && sha256sum iwr-w32-overlay.exe iwr-w32-game.exe iwr-w32-probe.exe) | sed 's/^/  /' | tee -a "$summary"

"$repo/spikes/hooked-wine/scripts/sandbox.sh" env HW_SCRATCH="$scratch" HW_DISPLAY="$display" \
  S6_VARIANT="$variant" S6_SPIKE="$here" S6_RUN="$run" S6_BIN="$bin" S6_WINE="$wine" \
  S6_XCOMPMGR="$xcompmgr" S6_XRANDR="$xrandr" S6_XDPYINFO="$xdpyinfo" S6_XORG="$xorg" S6_DUMMY="$dummy" \
  bash "$here/scripts/inner.sh" >"$run/inner.out" 2>&1
note "sandbox exit $?"
note "wine --version: $(cat "$run/wine-version.txt" 2>/dev/null)"
note "X server: $(grep -E "^(vendor string|X.Org version)" "$run/xdpyinfo.txt" 2>/dev/null | tr -s " " | paste -sd" ")"

# Evidence.
for f in "$run"/*.jsonl "$run"/*.json "$run"/*.tsv "$run"/hit-matrix.txt "$run"/driver.log \
  "$run"/xdpyinfo.txt "$run"/xrandr-monitors.txt "$run"/ctl.log "$run"/x11-windows.txt; do
  [ -f "$f" ] && cp "$f" "$out/$P-$(basename "$f")"
done
for s in "$run"/shots/*.png; do
  [ -f "$s" ] && cp "$s" "$out/$P-$(basename "$s")"
done
oxipng -q -o 2 --strip safe "$out/$P"-*.png 2>/dev/null

fails=0
while IFS= read -r line; do
  note "$line"
  case $line in FAIL*) fails=$((fails + 1)) ;; esac
done <"$run/checks.txt"
for s in "$out/$P"-*.png; do
  [ -f "$s" ] || continue
  if [ "$(magick "$s" -format '%[fx:standard_deviation>0.02]' info:)" = 1 ]; then
    note "PASS screenshot not blank: $(basename "$s")"
  else
    note "FAIL screenshot not blank: $(basename "$s")"
    fails=$((fails + 1))
  fi
done
grep -q '^FAIL fatal' "$run/checks.txt" && fails=$((fails + 1))
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
