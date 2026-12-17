#!/usr/bin/env bash
# Open a phone-view link in headless Chromium, as a phone would, and save the
# page as rendered: OUT.html (the DOM after the page's script ran and the
# WebSocket delivered its snapshot) and OUT.png (a phone-sized screenshot).
#
#   scripts/e2e/phone-shot.sh URL OUT [WIDTH HEIGHT]    # inside nix develop
#
# Isolated as scripts/e2e/phone-view.sh: empty environment, scratch profile,
# no display, D-Bus pointed at nothing, only 127.0.0.1 resolvable, and Noto
# Sans CJK as the only font. Use it only with a server bound to 127.0.0.1.
set -euo pipefail
url=$1 out=$2 w=${3:-390} h=${4:-844}
case "$url" in
  http://127.0.0.1:*) ;;
  *) echo "phone-shot: only http://127.0.0.1 links (got $url)" >&2; exit 2 ;;
esac
root=$(cd "$(dirname "$0")/../.." && pwd)
: "${IWR_FONT_REGULAR:?run inside nix develop (needs IWR_FONT_REGULAR)}"
chromium=${IWR_CHROMIUM:-$(nix build --builders "" --inputs-from "$root" nixpkgs#chromium --no-link --print-out-paths)/bin/chromium}
scratch=$(mktemp -d "${TMPDIR:-/tmp}/iwr-phone-shot.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir -p "$scratch/home" "$scratch/rt" "$scratch/fc" "$scratch/profile"
chmod 700 "$scratch/rt"
cat >"$scratch/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <dir>$(dirname "$IWR_FONT_REGULAR")</dir>
  <cachedir>$scratch/fc</cachedir>
</fontconfig>
EOF
flags=(
  --headless --no-first-run --no-default-browser-check
  --disable-background-networking --disable-component-update --disable-sync
  --disable-default-apps --disable-extensions --metrics-recording-only --no-pings
  --password-store=basic --use-mock-keychain --hide-scrollbars --mute-audio
  --font-render-hinting=none
  "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1"
  "--user-data-dir=$scratch/profile"
  "--window-size=$w,$h" --force-device-scale-factor=2
  # Real time for the WebSocket snapshot to arrive and render.
  --virtual-time-budget=4000
)
[ -z "${IWR_CHROMIUM_NO_SANDBOX:-}" ] || flags+=(--no-sandbox)
run() {
  env -i PATH="$PATH" HOME="$scratch/home" XDG_RUNTIME_DIR="$scratch/rt" \
    XDG_CONFIG_HOME="$scratch/home/.config" XDG_CACHE_HOME="$scratch/home/.cache" \
    FONTCONFIG_FILE="$scratch/fonts.conf" \
    DBUS_SESSION_BUS_ADDRESS=disabled: \
    DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket \
    TZ=UTC LANG=C.UTF-8 "$chromium" "${flags[@]}" "$@"
}
run --dump-dom "$url" >"$out.html" 2>"$out.chromium.log"
run "--screenshot=$out.png" "$url" >>"$out.chromium.log" 2>&1
test -s "$out.png"
