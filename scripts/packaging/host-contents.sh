#!/usr/bin/env bash
# What the .deb and the AppImage contain, built on this host without the
# jammy VM: native-build.sh's own `stage`, `deb` and `appimage` steps, run
# with HOME pointed at a scratch dir. For checking file lists (the licences,
# THIRD-PARTY-NOTICES), never for shipping:
#
#   nix shell nixpkgs#dpkg nixpkgs#fakeroot nixpkgs#patchelf nixpkgs#unzip nixpkgs#binutils nixpkgs#file nixpkgs#squashfsTools -c \
#     scripts/packaging/host-contents.sh BINARY [OUT]
#
# - BINARY stands in for the jammy build (`cargo build --release -p
#   iwannaread`, or the Nix package's `.iwannaread-wrapped`): it is not
#   built against glibc 2.35, so the result must not be installed anywhere.
# - ONNX Runtime is the real file: the same pinned wheel as native-build.sh.
# - dpkg-shlibdeps has no Debian package database here: a stand-in prints a
#   fixed Depends line, so deb-shlibs.txt is not the real one.
# OUT (default .cache/packaging/host-contents) gets the .deb, the AppImage,
# deb-contents.txt and appimage-contents.txt.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
bin=$(realpath "${1:?binary}")
out=$(realpath -m "${2:-$root/.cache/packaging/host-contents}")
home=$root/.cache/packaging/host-home
mkdir -p "$home/work/target/release" "$home/shim" "$out"
ln -sfn "$root" "$home/src"
ln -sfn "$out" "$home/out"
install -m755 "$bin" "$home/work/target/release/iwannaread"

# ONNX Runtime from the pinned wheel, as native-build.sh's `build` step does.
eval "$(grep -E '^(ort_ver|ort_url|ort_sha)=' "$root/scripts/packaging/native-build.sh")"
w=$home/work
if [ ! -s "$w/ort.whl" ]; then curl -fsSL -o "$w/ort.whl.part" "$ort_url" && mv "$w/ort.whl.part" "$w/ort.whl"; fi
[ "$(sha256sum "$w/ort.whl" | cut -d' ' -f1)" = "$ort_sha" ] || { echo "ort wheel: wrong sha256" >&2; exit 1; }
rm -rf "$w/ort" "$w/ort-whl" && mkdir -p "$w/ort/lib" "$w/ort-whl"
unzip -q "$w/ort.whl" 'onnxruntime/capi/libonnxruntime.so.*' onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt -d "$w/ort-whl"
install -m755 "$w/ort-whl/onnxruntime/capi/libonnxruntime.so.$ort_ver" "$w/ort/lib/"
cp "$w/ort-whl/onnxruntime/LICENSE" "$w/ort-whl/onnxruntime/ThirdPartyNotices.txt" "$w/ort/"

# The stand-in for dpkg-shlibdeps (see above).
printf '#!/bin/sh\necho "shlibs:Depends=libc6 (>= 2.35)"\n' >"$home/shim/dpkg-shlibdeps"
chmod +x "$home/shim/dpkg-shlibdeps"

run() { env -u WAYLAND_DISPLAY -u DISPLAY DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent XDG_RUNTIME_DIR="$home/rt" HOME=$home PATH=$home/shim:$PATH bash "$root/scripts/packaging/native-build.sh" "$@"; }
mkdir -p "$home/rt" && chmod 700 "$home/rt"   # never the live session: no display, no bus (agent-notes/packaging.md)
run deb
run appimage
img=$(ls "$out"/iwannaread-*-x86_64.AppImage)
# The image itself, unpacked without running it: NixOS may run AppImages
# through appimage-run (binfmt), which would start the app. The squashfs
# starts where the runtime ELF ends (section headers are its last part).
hdr=$(readelf -h "$img")
shoff=$(awk '/Start of section headers/ {print $5}' <<<"$hdr")
shentsize=$(awk '/Size of section headers/ {print $5}' <<<"$hdr")
shnum=$(awk '/Number of section headers/ {print $5}' <<<"$hdr")
rm -rf "$home/extract"
unsquashfs -q -n -o $((shoff + shentsize * shnum)) -d "$home/extract" "$img" >/dev/null
(cd "$home/extract" && find . \( -type f -o -type l \) | sort) >"$out/appimage-contents.txt"
echo "deb: $(ls "$out"/*.deb)"
echo "appimage: $img"
