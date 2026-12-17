#!/usr/bin/env bash
# The AppImage experiment (docs/phase2/packaging.md, "AppImage"): the Nix
# package bundled with its whole closure by nix-appimage (pinned). It runs and
# translates, but finds no GPU (its /nix replaces the host's, so
# /run/opengl-driver dangles; elsewhere the host's drivers need the host's
# loader and libraries), and the overlay paints the game black. Not shipped.
#
#   scripts/packaging/appimage.sh build     # → .cache/packaging/iwannaread.AppImage
#   scripts/e2e/packaging.sh appimage-cosmic 244 <out>
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cache=$root/.cache/packaging
rev=7946addbc0d97e358a6d7aefe5e82310f0fe6b18   # github:ralismark/nix-appimage
nix bundle --bundler "github:ralismark/nix-appimage/$rev" "$root#iwannaread" -o "$cache/appimage-result"
cp -fL "$cache/appimage-result" "$cache/iwannaread.AppImage"
chmod u+w "$cache/iwannaread.AppImage"
ls -l "$cache/iwannaread.AppImage"
