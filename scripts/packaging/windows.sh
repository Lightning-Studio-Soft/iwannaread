#!/usr/bin/env bash
# The Windows packages: iwannaread-<version>-x86_64-setup.exe (NSIS, per user)
# and the portable .zip, from one staged folder. Publishes nothing.
# Report: docs/phase3/windows-package.md.
#
#   scripts/packaging/windows.sh build                  # on Windows (Git Bash, MSVC): the programs, in target/<triple>/release
#   scripts/packaging/windows.sh sign  BIN              # signs the programs in BIN, in place (scripts/windows/sign.sh)
#   scripts/packaging/windows.sh stage BIN STAGE        # STAGE: what is installed, from the programs in BIN
#   scripts/packaging/windows.sh setup STAGE OUT [VER]  # OUT/iwannaread-VER-x86_64-setup.exe
#   scripts/packaging/windows.sh zip   STAGE OUT        # OUT/iwannaread-<version>-x86_64-portable.zip
#   scripts/packaging/windows.sh tools CMD...           # CMD with NSIS, zip and unzip from the flake's nixpkgs
#
# `stage`, `setup` and `zip` run on Linux inside `tools`:
#   scripts/packaging/windows.sh tools scripts/packaging/windows.sh stage BIN STAGE
#
# With IWR_SIGN=1, `setup` signs the uninstaller and the setup program too, so a signed release is
# sign, stage, `IWR_SIGN=1 … setup`, zip. Signing needs sign.sh's IWR_WIN_HOST and IWR_WIN_SIGNING.
#
# VER is for the upgrade test (an "older" setup of the same files); a release
# never gives it. Downloads are pinned by SHA-256 and kept in
# $IWR_WINPKG_CACHE (default .cache/packaging/windows).
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
cache=${IWR_WINPKG_CACHE:-$root/.cache/packaging/windows}
triple=x86_64-pc-windows-msvc
# Noto Sans CJK 2.004 (OFL-1.1): native-build.sh's files and digests.
noto=https://raw.githubusercontent.com/notofonts/noto-cjk/523d033d6cb47f4a80c58a35753646f5c3608a78
noto_files="
NotoSansCJK-Regular.ttc Sans/OTC/NotoSansCJK-Regular.ttc b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a
NotoSansCJK-Bold.ttc Sans/OTC/NotoSansCJK-Bold.ttc faa5f3656a78b2e2d450d27fe8382c778bc2b6bb5ea29c986664a6a435056ceb
LICENSE-noto-cjk.txt LICENSE 6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2
"

die() { echo "windows.sh: $*" >&2; exit 1; }
abs() { mkdir -p "$1" && (cd "$1" && pwd); }

fetch() { # fetch URL FILE SHA256
    [ -f "$2" ] || { curl -fsSL --retry 5 --retry-delay 3 -o "$2.part" "$1" && mv "$2.part" "$2"; }
    local got
    got=$(sha256sum < "$2" | cut -d' ' -f1)
    [ "$got" = "$3" ] || die "$2 has sha256 $got, not $3"
}

case ${1:-} in
build)
    # Our programs carry the C runtime (the compiler's own library) inside, so
    # only ONNX Runtime's DLL needs Microsoft's runtime on the PC.
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"
    cd "$root"
    cargo build --release --locked --target $triple -p iwannaread -p iwannaread-cli
    ;;
sign)
    bin=$(cd "${2:?BIN}" && pwd)
    # Before `stage`, which copies them: the console launcher becomes iwannaread.com there.
    "$root/scripts/windows/sign.sh" "$bin"/iwannaread{,-cli,-start,-setup-helper}.exe
    ;;
stage)
    bin=${2:?BIN}
    rm -rf "${3:?STAGE}"
    stage=$(abs "$3")
    mkdir -p "$cache" "$stage/fonts" "$stage/licenses/onnxruntime"
    ort=$(CI_ORT_DIR="$cache/ort" bash "$root/scripts/ci/ort.sh" win-x64 | sed -n 's/^ORT_DIR=//p')
    cp "$bin/iwannaread.exe" "$bin/iwannaread-start.exe" "$ort/onnxruntime.dll" "$stage/"
    cp "$bin/iwannaread-cli.exe" "$stage/iwannaread.com"
    cp "$root/LICENSE" "$stage/LICENSE.txt"
    cp "$root/THIRD-PARTY-NOTICES" "$stage/THIRD-PARTY-NOTICES.txt"
    cp "$ort/../../../LICENSE" "$stage/licenses/onnxruntime/LICENSE.txt"
    cp "$ort/../../../ThirdPartyNotices.txt" "$stage/licenses/onnxruntime/"
    # CRLF: older Notepads show LF files as one line.
    sed "s/@VERSION@/$version/; s/\$/\r/" "$root/packaging/windows/README.txt" > "$stage/README.txt"
    while read -r name path sha; do
        [ -n "$name" ] || continue
        fetch "$noto/$path" "$cache/$name" "$sha"
        case $name in *.ttc) cp "$cache/$name" "$stage/fonts/" ;; *) cp "$cache/$name" "$stage/licenses/" ;; esac
    done <<< "$noto_files"
    # For the setup program only; `zip` and the install list leave it out.
    cp "$bin/iwannaread-setup-helper.exe" "$stage.helper.exe"
    (cd "$stage" && find . -type f -printf '%s %P\n' | sort -k2)
    ;;
setup)
    stage=$(abs "${2:?STAGE}") out=$(abs "${3:?OUT}") v=${4:-$version}
    [ -f "$stage/iwannaread.exe" ] && [ -f "$stage.helper.exe" ] || die "no staged files in $stage (run stage)"
    core=${v%%[-+]*}
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    # The lists: every staged file, and the folders below the top, deepest first.
    {
        echo '!macro InstallFiles'
        (cd "$stage" && find . -type f -printf '%P\n' | LC_ALL=C sort) | while read -r f; do
            d=$(dirname "$f")
            [ "$d" = . ] && d= || d="\\${d//\//\\}"
            printf '  SetOutPath "$INSTDIR%s"\n  File "%s"\n' "$d" "$stage/$f"
        done
        echo '!macroend'
        echo '!macro UninstallFiles'
        (cd "$stage" && find . -type f -printf '%P\n' | LC_ALL=C sort) | while read -r f; do
            printf '  Delete "$INSTDIR\\%s"\n' "${f//\//\\}"
        done
        (cd "$stage" && find . -mindepth 1 -type d -printf '%P\n' | LC_ALL=C sort -r) | while read -r d; do
            printf '  RMDir "$INSTDIR\\%s"\n' "${d//\//\\}"
        done
        echo '!macroend'
    } > "$work/files.nsh"
    sign=()
    [ "${IWR_SIGN:-}" != 1 ] || sign=(-DSIGN="$root/scripts/windows/sign.sh")
    makensis -V2 -WX -INPUTCHARSET UTF8 \
        -DVERSION="$v" -DNUMERIC_VERSION="$core.0" -DSIZE_KB="$(du -sk --apparent-size "$stage" | cut -f1)" \
        -DHELPER="$stage.helper.exe" -DICON="$root/crates/cli/windows/iwannaread.ico" \
        -DSIDE_BITMAP="$root/packaging/windows/finish.bmp" \
        "${sign[@]}" -DFILES="$work/files.nsh" -DOUTFILE="$out/iwannaread-$v-x86_64-setup.exe" \
        "$root/packaging/windows/iwannaread.nsi"
    stat -c '%s %n' "$out/iwannaread-$v-x86_64-setup.exe"
    ;;
zip)
    stage=$(abs "${2:?STAGE}") out=$(abs "${3:?OUT}") name=iwannaread-$version-x86_64-portable
    [ -f "$stage/iwannaread.exe" ] || die "no staged files in $stage (run stage)"
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    # One folder at the top, so unpacking never scatters files.
    cp -r "$stage" "$work/iwannaread-$version"
    rm -f "$out/$name.zip"
    (cd "$work" && zip -qrX -9 "$out/$name.zip" "iwannaread-$version")
    stat -c '%s %n' "$out/$name.zip"
    ;;
tools)
    shift
    exec nix shell --builders '' --inputs-from "$root" nixpkgs#nsis nixpkgs#zip nixpkgs#unzip -c "$@"
    ;;
*)
    sed -n '2,24s/^# \{0,1\}//p' "${BASH_SOURCE[0]}" >&2
    exit 2
    ;;
esac
