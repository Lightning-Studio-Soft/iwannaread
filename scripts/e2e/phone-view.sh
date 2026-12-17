#!/usr/bin/env bash
# The phone view (crates/remote) in headless Chromium: a real iwr-remote
# server on 127.0.0.1, scripted updates, DOM checks and screenshots.
# Run from the repo root inside `nix develop` (for IWR_FONT_REGULAR):
#
#   nix develop -c scripts/e2e/phone-view.sh [out-dir]   # default docs/verification/phase2/phone-view
#   IWR_PHONE_VIEW_ONLY=07 nix develop -c scripts/e2e/phone-view.sh   # one scenario
#
# Chromium is the flake's pinned nixpkgs#chromium (or $IWR_CHROMIUM). It runs
# headless with a scratch profile and HOME, an empty environment (no DISPLAY,
# no WAYLAND_DISPLAY), D-Bus pointed at nothing, every host name resolving to
# NOTFOUND, and only Noto Sans CJK as fonts, so screenshots are the same on
# every machine. Nothing is opened on the desktop; nothing leaves 127.0.0.1.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${1:-$root/docs/verification/phase2/phone-view}
mkdir -p "$out"; out=$(cd "$out" && pwd)
cd "$root"

: "${IWR_FONT_REGULAR:?run inside nix develop (needs IWR_FONT_REGULAR)}"
chromium=${IWR_CHROMIUM:-$(nix build --builders "" --inputs-from . nixpkgs#chromium --no-link --print-out-paths)/bin/chromium}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/iwr-phone-view.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/home" "$scratch/rt" "$scratch/fc"
chmod 700 "$scratch/rt"
cat >"$scratch/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <dir>$(dirname "$IWR_FONT_REGULAR")</dir>
  <cachedir>$scratch/fc</cachedir>
</fontconfig>
EOF

cargo build -q -p iwr-remote --example browser_e2e
bin=${CARGO_TARGET_DIR:-$root/target}/debug/examples/browser_e2e
only_args=()
[ -z "${IWR_PHONE_VIEW_ONLY:-}" ] || only_args=(--only "$IWR_PHONE_VIEW_ONLY")

status=0
env -i \
  PATH="$PATH" \
  HOME="$scratch/home" \
  XDG_RUNTIME_DIR="$scratch/rt" \
  XDG_CONFIG_HOME="$scratch/home/.config" \
  XDG_CACHE_HOME="$scratch/home/.cache" \
  FONTCONFIG_FILE="$scratch/fonts.conf" \
  DBUS_SESSION_BUS_ADDRESS=disabled: \
  DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket \
  TZ=UTC LANG=C.UTF-8 \
  ${IWR_CHROMIUM_NO_SANDBOX:+IWR_CHROMIUM_NO_SANDBOX=1} \
  "$bin" --chromium "$chromium" --out "$out" --scratch "$scratch" "${only_args[@]}" \
  | tee "$out/phone-view-run-log.txt" || status=$?

# Lossless shrink, as for every evidence folder.
if command -v oxipng >/dev/null; then
  oxipng -q -o 2 --strip safe "$out"/phone-view-*.png
fi
exit "$status"
