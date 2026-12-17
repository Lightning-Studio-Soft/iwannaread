#!/usr/bin/env bash
# ONNX Runtime for the native Windows and macOS jobs. The Nix shell gives Linux its own; there
# `ort-sys` is told not to download binaries, so a build there that is not told where ONNX
# Runtime is fails to link ("unresolved external symbol OrtGetApiBase", "Undefined symbols":
# the first CI run, 2026-12-06). Microsoft's NuGet package, 1.27.1 as in the dev shell and the
# same sha256 as scripts/mac/cargo.sh and scripts/windows/cargo.ps1.
#
#   scripts/ci/ort.sh <win-x64|osx-arm64|linux-x64>   # downloads, checks, unpacks, and prints
#                                                     # the environment to export
#
# In a workflow:   scripts/ci/ort.sh win-x64 >> "$GITHUB_ENV"   (with the PATH line below, to $GITHUB_PATH)
# Prints `ORT_LIB_LOCATION=…`, `ORT_PREFER_DYNAMIC_LINK=1`, and for macOS `RUSTFLAGS=…`
# (an rpath to the library: SIP strips DYLD_LIBRARY_PATH from every system shell, so the
# test binaries must find it by themselves). The library's directory goes to stdout as
# `ORT_DIR=…` too, for a PATH entry on Windows (its DLL is found by PATH).
#
# CI_ORT_DIR (default $RUNNER_TEMP/ort, else a temp dir) is where it unpacks; CI_ORT_PACKAGE
# is a local .nupkg to use instead of the download (the test).
set -euo pipefail

platform=${1:?usage: ort.sh <win-x64|osx-arm64|linux-x64>}
version=1.27.1
sha256=9359e46eba4482ded00e678c98f22b68f51bb411d7934f5516d64050edfa3383
dir=${CI_ORT_DIR:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/ort}
mkdir -p "$dir"
pkg=$dir/microsoft.ml.onnxruntime.$version.nupkg

if [ -n "${CI_ORT_PACKAGE:-}" ]; then
    pkg=$CI_ORT_PACKAGE
elif [ ! -f "$pkg" ]; then
    curl -fsSL --retry 5 --retry-delay 3 -o "$pkg" \
        "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/microsoft.ml.onnxruntime.$version.nupkg"
fi

if command -v sha256sum > /dev/null; then
    # From stdin: given a path with a backslash (Git Bash on Windows), sha256sum
    # escapes the name and puts a backslash before the hash.
    got=$(sha256sum < "$pkg" | cut -d' ' -f1)
else
    got=$(shasum -a 256 "$pkg" | cut -d' ' -f1)
fi
if [ "$got" != "$sha256" ]; then
    echo "::error::the ONNX Runtime package has sha256 $got, not $sha256" >&2
    exit 1
fi

lib=$dir/pkg/runtimes/$platform/native
if [ ! -d "$lib" ]; then
    mkdir -p "$dir/pkg"
    case "$platform" in
        # Expand-Archive takes only a .zip name, and a .nupkg is a zip.
        win-x64) if command -v unzip > /dev/null; then unzip -q -o "$pkg" -d "$dir/pkg"; else cp "$pkg" "$dir/ort.zip" && powershell -NoProfile -Command "Expand-Archive -Force -Path '$(cygpath -w "$dir/ort.zip" 2> /dev/null || echo "$dir/ort.zip")' -DestinationPath '$(cygpath -w "$dir/pkg" 2> /dev/null || echo "$dir/pkg")'" > /dev/null; fi ;;
        *) unzip -q -o "$pkg" -d "$dir/pkg" ;;
    esac
fi
[ -d "$lib" ] || { echo "::error::no $platform runtime in the ONNX Runtime package" >&2; exit 1; }

# The dylib's install name is @rpath/libonnxruntime.1.dylib: that name is linked to the file.
if [ "$platform" = osx-arm64 ]; then
    ln -sf libonnxruntime.dylib "$lib/libonnxruntime.1.dylib"
    echo "RUSTFLAGS=${RUSTFLAGS:-} -C link-arg=-Wl,-rpath,$lib"
fi
if [ "$platform" = linux-x64 ]; then
    ln -sf libonnxruntime.so "$lib/libonnxruntime.so.1" 2> /dev/null || true
fi
# Windows' linker and PATH want Windows paths; Git Bash has cygpath.
native_path() { if [ "$platform" = win-x64 ] && command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
echo "ORT_LIB_LOCATION=$(native_path "$lib")"
echo "ORT_PREFER_DYNAMIC_LINK=1"
echo "ORT_DIR=$(native_path "$lib")"
