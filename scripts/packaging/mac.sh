#!/usr/bin/env bash
# The macOS package: iwannaread-<version>-macos-arm64.dmg, holding iwannaread.app and a link to
# /Applications to drag it onto. Ad-hoc signed (`codesign -s -`), not notarised. Publishes nothing.
# Report: docs/phase4/mac-package.md.
#
#   scripts/packaging/mac.sh build          # on a Mac: the release program, target/aarch64-apple-darwin/release
#   scripts/packaging/mac.sh app OUT        # on a Mac: OUT/iwannaread.app from that program, signed
#   scripts/packaging/mac.sh dmg APP OUT    # on a Mac: OUT/iwannaread-<version>-macos-arm64.dmg
#   scripts/packaging/mac.sh all OUT        # build, app and dmg
#   scripts/packaging/mac.sh icon           # anywhere with Nix: packaging/macos/iwannaread.icns from the SVG
#
# arm64 only: ONNX Runtime's package (scripts/ci/ort.sh, the one the app links) has no Intel build.
# IWR_MAC_BIN is another program to bundle (default: the build's). Downloads are pinned by SHA-256
# and kept in $IWR_MACPKG_CACHE (default .cache/packaging/macos). The checks of the result:
# scripts/packaging/mac-test.sh.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
cache=${IWR_MACPKG_CACHE:-$root/.cache/packaging/macos}
triple=aarch64-apple-darwin
arch=arm64
id=com.lightningstudiosoft.iwannaread
# Info.plist's LSMinimumSystemVersion says the same.
min_macos=14.0
# Noto Sans CJK 2.004 (OFL-1.1): native-build.sh's files and digests.
noto=https://raw.githubusercontent.com/notofonts/noto-cjk/523d033d6cb47f4a80c58a35753646f5c3608a78
noto_files="
NotoSansCJK-Regular.ttc Sans/OTC/NotoSansCJK-Regular.ttc b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a
NotoSansCJK-Bold.ttc Sans/OTC/NotoSansCJK-Bold.ttc faa5f3656a78b2e2d450d27fe8382c778bc2b6bb5ea29c986664a6a435056ceb
LICENSE-noto-cjk.txt LICENSE 6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2
"

die() { echo "mac.sh: $*" >&2; exit 1; }
abs() { mkdir -p "$1" && (cd "$1" && pwd); }
on_mac() { [ "$(uname -s)" = Darwin ] || die "$1 runs on macOS (codesign, hdiutil)"; }
sha256() { if command -v sha256sum > /dev/null; then sha256sum < "$1"; else shasum -a 256 < "$1"; fi | cut -d' ' -f1; }

fetch() { # fetch URL FILE SHA256
    [ -f "$2" ] || { curl -fsSL --retry 5 --retry-delay 3 -o "$2.part" "$1" && mv "$2.part" "$2"; }
    local got
    got=$(sha256 "$2")
    [ "$got" = "$3" ] || die "$2 has sha256 $got, not $3"
}

# ONNX Runtime's folder (the dylib, and its LICENSE three levels up), downloaded and checked once.
ort_dir() { CI_ORT_DIR="$cache/ort" bash "$root/scripts/ci/ort.sh" osx-arm64 | sed -n 's/^ORT_DIR=//p'; }

build() {
    on_mac build
    mkdir -p "$cache"
    ORT_LIB_LOCATION=$(ort_dir)
    export ORT_LIB_LOCATION ORT_PREFER_DYNAMIC_LINK=1 MACOSX_DEPLOYMENT_TARGET=$min_macos
    # Not ort.sh's RUSTFLAGS: its rpath names this machine's download folder. build.rs gives the
    # program @executable_path and @executable_path/../Frameworks. The source paths panics name
    # are made relative, so no home folder is in the program.
    export RUSTFLAGS="--remap-path-prefix=$root=. --remap-path-prefix=$HOME=~"
    cd "$root"
    cargo build --release --locked --target $triple -p iwannaread --bin iwannaread
}

app() {
    on_mac app
    local out bin app c ort core
    out=$(abs "${1:?OUT}")
    bin=${IWR_MAC_BIN:-$root/target/$triple/release/iwannaread}
    [ -f "$bin" ] || die "no program at $bin (run build)"
    app=$out/iwannaread.app c=$out/iwannaread.app/Contents
    rm -rf "$app"
    mkdir -p "$c/MacOS" "$c/Frameworks" "$c/Resources/licenses/onnxruntime" "$cache"
    ort=$(ort_dir)
    cp "$bin" "$c/MacOS/iwannaread"
    # The program asks for @rpath/libonnxruntime.1.dylib (the library's install name): a real
    # file under that name, where the rpath points (mac.rs).
    cp -L "$ort/libonnxruntime.dylib" "$c/Frameworks/libonnxruntime.1.dylib"
    cp "$ort/../../../LICENSE" "$c/Resources/licenses/onnxruntime/LICENSE"
    cp "$ort/../../../ThirdPartyNotices.txt" "$c/Resources/licenses/onnxruntime/"
    cp "$root/LICENSE" "$root/THIRD-PARTY-NOTICES" "$c/Resources/"
    cp "$root/packaging/macos/iwannaread.icns" "$c/Resources/"
    while read -r name path sha; do
        [ -n "$name" ] || continue
        fetch "$noto/$path" "$cache/$name" "$sha"
        case $name in *.ttc) cp "$cache/$name" "$c/Resources/" ;; *) cp "$cache/$name" "$c/Resources/licenses/" ;; esac
    done <<< "$noto_files"
    core=${version%%[-+]*}
    sed "s/@VERSION@/$core/g" "$root/packaging/macos/Info.plist" > "$c/Info.plist"
    plutil -lint "$c/Info.plist" > /dev/null
    printf 'APPL????' > "$c/PkgInfo"
    # Ad-hoc: the nested library first, then the bundle (which seals Resources and Info.plist).
    # No hardened runtime: it is for notarisation, and with an ad-hoc signature its library
    # validation would refuse the Frameworks dylib.
    codesign --force --sign - --timestamp=none "$c/Frameworks/libonnxruntime.1.dylib"
    codesign --force --sign - --timestamp=none --identifier "$id" "$app"
    codesign --verify --strict --deep "$app"
    (cd "$app" && find . -type f -exec stat -f '%z %N' {} + | sort -k2)
    du -sk "$app" | awk '{printf "%.1f MB installed\n", $1 / 1024}'
}

dmg() {
    on_mac dmg
    local app out work file
    app=$(cd "${1:?APP}" && pwd) out=$(abs "${2:?OUT}")
    [ -f "$app/Contents/Info.plist" ] || die "$app is no app bundle (run app)"
    file=$out/iwannaread-$version-macos-$arch.dmg
    work=$(mktemp -d)
    trap 'rm -rf "$work"' RETURN
    mkdir "$work/src"
    # ditto keeps the signature's extended attributes and the bundle as it is.
    ditto "$app" "$work/src/iwannaread.app"
    ln -s /Applications "$work/src/Applications"
    rm -f "$file"
    # HFS+ and LZMA (ULMO, macOS 10.15+): the smallest download every supported macOS opens.
    hdiutil create -quiet -volname "iwannaread $version" -srcfolder "$work/src" \
        -fs HFS+ -format ULMO -ov "$file"
    stat -f '%z %N' "$file"
}

case ${1:-} in
build) build ;;
app) app "${2:-}" ;;
dmg) dmg "${2:-}" "${3:-}" ;;
all)
    out=$(abs "${2:?OUT}")
    build
    app "$out"
    dmg "$out/iwannaread.app" "$out"
    ;;
icon)
    # Run from Linux or a Mac with Nix; commit the result. 16 to 1024 px, each a PNG entry.
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    svg=$root/packaging/icons/$id.svg
    exec nix shell --builders '' --inputs-from "$root" nixpkgs#librsvg nixpkgs#python3 -c bash -c '
        set -e
        args=()
        for s in 16 32 64 128 256 512 1024; do
            rsvg-convert -w "$s" -h "$s" -o "$2/$s.png" "$1"
            args+=("$s=$2/$s.png")
        done
        python3 -I "$3/packaging/macos/icns.py" "$3/packaging/macos/iwannaread.icns" "${args[@]}"
        ls -l "$3/packaging/macos/iwannaread.icns"' _ "$svg" "$work" "$root"
    ;;
*)
    sed -n '2,16s/^# \{0,1\}//p' "${BASH_SOURCE[0]}" >&2
    exit 2
    ;;
esac
