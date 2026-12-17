#!/usr/bin/env bash
# Spike S1 evidence matrix: verify-gnome.sh and toggle-reliability.sh against
#   GNOME 51.0  built from upstream tarballs by spikes/x11-overlay/nix/gnome-51.nix
#               (nixpkgs does not package it yet);
#   GNOME 50.4  the flake's nixpkgs (`nix develop .#gnome`);
#   GNOME 49.4  github:NixOS/nixpkgs/nixos-25.11;
#   GNOME 48.2  github:NixOS/nixpkgs/nixos-25.05;
# with and without xwayland-native-scaling where that is still a switch (48/49).
# Run inside `nix develop .#gnome` after building the spike:
#
#   (cd spikes/x11-overlay && cargo build)
#   spikes/x11-overlay/scripts/run-matrix.sh docs/verification/phase0/gnome
#   IWR_S1_ONLY="gnome-51.0 toggle-51.0" spikes/x11-overlay/scripts/run-matrix.sh <out>   # a subset
#
# Without IWR_S1_ONLY the summary file is rewritten; with it, results are appended.
# Display numbers 110 and 114 (each session also takes N+1).
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
out=${1:?out dir}
mkdir -p "$out"
S=$repo/spikes/x11-overlay/scripts
ONLY=${IWR_S1_ONLY:-}
want() { [ -z "$ONLY" ] || [[ " $ONLY " == *" $1 "* ]]; }

pkg() { # pkg <nixpkgs-branch> <attr>: store path of a package from a release branch
  nix build --no-link --print-out-paths "github:NixOS/nixpkgs/$1#$2" 2>/dev/null | grep -v -- '-man$' | head -n1
}
declare -A SHELL XSET MESA
for v in 49:nixos-25.11 48:nixos-25.05; do
  rel=${v#*:}; v=${v%%:*}
  SHELL[$v]=$(pkg "$rel" gnome-shell)/bin/gnome-shell
  XSET[$v]=$(pkg "$rel" gnome-settings-daemon)/libexec/gsd-xsettings
  MESA[$v]=$(pkg "$rel" mesa)
done
# GNOME 51 uses the flake's Mesa and gsd-xsettings 50.1 (same nixpkgs), so only the shell differs.
SHELL[51]=$(nix build --impure --no-link --print-out-paths -f "$repo/spikes/x11-overlay/nix/gnome-51.nix" gnome-shell 2>/dev/null | head -n1)/bin/gnome-shell
{
  echo "GNOME 51: ${SHELL[51]} (spikes/x11-overlay/nix/gnome-51.nix) | gsd-xsettings and mesa from the flake's nixpkgs"
  echo "GNOME 50: gnome-shell from the flake's nixpkgs ($(command -v gnome-shell))"
  for v in 49 48; do echo "GNOME $v: ${SHELL[$v]} | ${XSET[$v]} | mesa ${MESA[$v]}"; done
} >"$out/matrix-inputs.txt"

summary=$out/matrix-summary.txt
[ -z "$ONLY" ] && : >"$summary"
run() { # run <label> <display> <game> <features> [version]
  local label=$1 disp=$2 game=$3 feat=$4 v=${5:-}
  want "$label" || return 0
  mkdir -p "$out/$label"
  echo "=== $label" | tee -a "$summary"
  local -a extra=()
  case "$v" in
  51) extra=(IWR_GNOME_SHELL="${SHELL[51]}") ;;
  4?) extra=(IWR_GNOME_SHELL="${SHELL[$v]}" IWR_GNOME_XSETTINGS="${XSET[$v]}" IWR_GNOME_MESA="${MESA[$v]}") ;;
  esac
  env IWR_S1_GAME="$game" IWR_GNOME_FEATURES="$feat" "${extra[@]}" \
    "$S/verify-gnome.sh" "$disp" "$out/$label" >"$out/$label/run.log" 2>&1
  grep -E '^(FAIL|INFO)' "$out/$label/results.txt" 2>/dev/null >>"$summary"
  printf 'passed %s failed %s\n' "$(grep -c '^PASS' "$out/$label/results.txt" 2>/dev/null)" \
    "$(grep -c '^FAIL' "$out/$label/results.txt" 2>/dev/null)" | tee -a "$summary"
}
toggle() { # toggle <version> <display>
  want "toggle-$1" || return 0
  local -a extra=()
  case "$1" in
  51.0) extra=(IWR_GNOME_SHELL="${SHELL[51]}") ;;
  49 | 48) extra=(IWR_GNOME_SHELL="${SHELL[$1]}" IWR_GNOME_XSETTINGS="${XSET[$1]}" IWR_GNOME_MESA="${MESA[$1]}"
    IWR_GNOME_FEATURES=scale-monitor-framebuffer,xwayland-native-scaling) ;;
  esac
  env "${extra[@]}" "$S/toggle-reliability.sh" "$2" "$out/toggle-reliability-gnome-$1.csv" 10 |
    sed "s/^/GNOME $1 /" | tee -a "$summary"
}

run gnome-51.0 110 foot "" 51
run gnome-51.0-x11game 110 x11 "" 51
run gnome-50.4 110 foot ""
run gnome-50.4-x11game 110 x11 ""
run gnome-49.4-native 114 foot scale-monitor-framebuffer,xwayland-native-scaling 49
run gnome-49.4-nonnative 114 foot scale-monitor-framebuffer 49
run gnome-48.2-native 114 foot scale-monitor-framebuffer,xwayland-native-scaling 48
run gnome-48.2-nonnative 114 foot scale-monitor-framebuffer 48
run gnome-48.2-native-x11game 114 x11 scale-monitor-framebuffer,xwayland-native-scaling 48

want toggle-51.0 || want toggle-50.4 || want toggle-49 || want toggle-48 && echo "=== toggle reliability" | tee -a "$summary"
toggle 51.0 110
toggle 50.4 110
toggle 49 114
toggle 48 114
echo "MATRIX-DONE ${ONLY:-all}" | tee -a "$summary"
