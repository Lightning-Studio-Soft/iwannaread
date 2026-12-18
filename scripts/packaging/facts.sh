#!/usr/bin/env bash
# Facts about the built packages for docs/phase2/packaging.md: sizes, linkage,
# permissions, lints and the NixOS module check. Run inside `nix develop .#flatpak`
# after the builds (scripts/packaging/flatpak.sh build+bundle+install,
# nix build .#iwannaread --out-link .cache/packaging/nix-result, appimage.sh).
#   scripts/packaging/facts.sh > docs/verification/phase2/packaging/packaging-facts.txt
set -uo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
cache=$root/.cache/packaging
app=com.lightningstudiosoft.iwannaread
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
XDG_RUNTIME_DIR=$(iwr_rt_dir 249) || exit 1
export XDG_RUNTIME_DIR HOME=$cache/inspect-home XDG_CACHE_HOME=$cache/xdg-cache
mkdir -p "$HOME"
fp() { FLATPAK_USER_DIR=$cache/flatpak-test-user flatpak "$@"; }
in_app() { fp run --user --command=sh "$app" -c "$1" 2>&1; }

echo "# Packaging facts, $(date -Iseconds), commit $(git -C "$root" rev-parse --short HEAD)"
echo
echo "## Flatpak"
echo "bundle: $(stat -c %s "$cache/iwannaread.flatpak") bytes ($cache/iwannaread.flatpak)"
fp --user info "$app" | sed -n '1,20p'
echo "### permissions (flatpak info --show-permissions)"
fp --user info --show-permissions "$app"
echo "### /app"
in_app 'ls -l /app/bin /app/libexec /app/lib /app/share/fonts/noto-cjk; find /app/share/licenses -type f'
echo "### linkage of /app/libexec/iwannaread (ldd inside the sandbox)"
in_app 'ldd /app/libexec/iwannaread'
echo "### fontconfig inside the sandbox sees the bundled font (and any host fonts Flatpak exposes)"
in_app 'echo "faces from /app/share/fonts: $(fc-list : file | grep -c /app/share/fonts/)"; echo "faces from the host (/run/host): $(fc-list : file | grep -c /run/host/)"; fc-match "Noto Sans CJK JP" file'
echo "### the runtime has no CJK font of its own"
in_app 'ls /usr/share/fonts'
echo
echo "## Nix package"
p=$(readlink -f "$cache/nix-result")
echo "out: $p"
nix path-info -Sh "$p"
echo "### references"
nix-store -q --references "$p"
echo "### RUNPATH/NEEDED"
nix shell --inputs-from "$root" nixpkgs#binutils -c readelf -d "$p/bin/.iwannaread-wrapped" | grep -E "NEEDED|RUNPATH"
echo "### the toolchain is not referenced (disallowedReferences)"
nix-store -q --requisites "$p" | grep -c -- "-rust-" || true
echo
echo "## NixOS module check"
nix build --builders "" "$root#checks.x86_64-linux.nixos-module" --no-link --print-out-paths 2>&1 | grep -v "dirty"
echo
echo "## AppImage"
[ -f "$cache/iwannaread.AppImage" ] && echo "size: $(stat -c %s "$cache/iwannaread.AppImage") bytes (nix-appimage of the Nix closure)"
echo
echo "## Lints"
desktop-file-validate "$root/packaging/$app.desktop" && echo "desktop-file-validate: ok"
appstreamcli validate --no-net "$root/packaging/$app.metainfo.xml"
