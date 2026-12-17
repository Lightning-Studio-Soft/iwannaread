#!/usr/bin/env bash
# Every packaging end-to-end run, one after another (docs/phase2/packaging.md),
# into docs/verification/phase2/packaging (or $1). Run inside `nix develop`
# after building the packages:
#   nix develop -c scripts/packaging/test-tools.sh
#   nix develop .#flatpak -c scripts/packaging/flatpak.sh build && … bundle && … install
#   nix build .#iwannaread --out-link .cache/packaging/nix-result
#   scripts/packaging/appimage.sh build
# The Flatpak on KDE starts with no models: its first run downloads them from
# Hugging Face (network). The others are seeded from the main checkout's cache.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here/../../docs/verification/phase2/packaging}
mkdir -p "$out"
summary=$out/packaging-summary.txt
: >"$summary"
run() { # run <kind> <display> [env...]
  local kind=$1 disp=$2 rc; shift 2
  env "$@" "$here/packaging.sh" "$kind" "$disp" "$out" >"$out/packaging-$kind.log" 2>&1; rc=$?
  printf '%-20s display %s  exit %s  %s\n' "$kind" "$disp" "$rc" \
    "$(jq -r '[.checks[] | select(.pass | not) | .check] | if length == 0 then "all checks pass" else "FAILED: " + join(", ") end' \
      "$out/packaging-$kind-results.json" 2>/dev/null)" | tee -a "$summary"
}
echo "loadavg at start: $(cat /proc/loadavg)" >>"$summary"
run flatpak-kde 240 IWR_PKG_MODELS=download
run flatpak-sway 241
run flatpak-cosmic-raw 242
run nix-cosmic 243 IWR_PKG_NIX_RUN=1
# As a menu launch: no --translator, the saved engine (llama.cpp, not running).
run nix-cosmic-default-engine 245
# Expected to fail the game-visible checks: no GPU inside the AppImage.
run appimage-cosmic 244 IWR_PKG_RUST_LOG=warn,iwannaread=info,iced_wgpu=info
echo "loadavg at end: $(cat /proc/loadavg)" >>"$summary"
cat "$summary"
