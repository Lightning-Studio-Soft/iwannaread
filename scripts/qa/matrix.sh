#!/usr/bin/env bash
# The Linux release QA matrix (docs/phase2/release-qa.md): every nested
# Wayland desktop × {the native build (the Nix package), the Flatpak bundle,
# the Flatpak with the documented raw-socket override}, through
# scripts/e2e/packaging.sh, one run at a time.
#
#   nix develop -c scripts/qa/matrix.sh [OUT] [KIND...]
#
# OUT defaults to docs/verification/phase2/release-qa; each desktop gets its
# own folder (OUT/<desktop>/). Displays 300-304; never two runs
# at once (the latency and idle figures need a quiet machine).
# Build first: scripts/packaging/test-tools.sh, nix build .#iwannaread
# --builders '' -o .cache/packaging/nix-result, scripts/packaging/flatpak.sh
# deps build bundle install.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=${1:-$root/docs/verification/phase2/release-qa}; shift || true
mkdir -p "$out"; out=$(cd "$out" && pwd)
kinds=("$@")
if [ "${#kinds[@]}" = 0 ]; then
  kinds=(nix-cosmic nix-kde nix-sway nix-niri nix-hyprland
    flatpak-kde flatpak-cosmic flatpak-sway flatpak-niri flatpak-hyprland
    flatpak-cosmic-raw flatpak-sway-raw flatpak-niri-raw flatpak-hyprland-raw)
fi
displays=(300 301 302 303 304)
summary=$out/matrix-summary.txt
echo "== $(date -Is) $(git -C "$root" rev-parse --short HEAD) loadavg $(cat /proc/loadavg)" >>"$summary"
i=0
for kind in "${kinds[@]}"; do
  rest=${kind#*-}; desk=${rest%%-*}
  d=${displays[$((i % ${#displays[@]}))]}; i=$((i + 1))
  env_extra=()
  # Nested niri renders clients with llvmpipe (agent-notes/testing.md "Test harness").
  [ "$desk" = niri ] && env_extra+=(WGPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1)
  # The Flatpak on KWin starts with no models: the first-run download.
  [ "$kind" = flatpak-kde ] && env_extra+=(IWR_PKG_MODELS=download)
  mkdir -p "$out/$desk"
  t0=$(date +%s)
  env "${env_extra[@]}" TMPDIR="${TMPDIR:-$root/.cache/tmp}" "$root/scripts/e2e/packaging.sh" "$kind" "$d" "$out/$desk" \
    >"$out/$desk/packaging-$kind.log" 2>&1
  rc=$?
  printf '%-22s display %s  exit %s  %4ss  %s\n' "$kind" "$d" "$rc" "$(($(date +%s) - t0))" \
    "$(jq -r '[.checks[] | select(.pass | not) | .check] as $f | "\(.checks | length - ($f | length))/\(.checks | length)" + (if ($f | length) == 0 then " pass" else " FAILED: " + ($f | join(", ")) end)' \
      "$out/$desk/packaging-$kind-results.json" 2>/dev/null || echo "no results")" | tee -a "$summary"
done
echo "== end $(date -Is) loadavg $(cat /proc/loadavg)" >>"$summary"
