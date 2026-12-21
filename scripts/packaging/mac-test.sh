#!/usr/bin/env bash
# Checks a macOS package the way a person gets it: mount the DMG, drag the app to an
# Applications folder (here a temporary one), run it from there, and remove it again.
# Report: docs/phase4/mac-package.md "The checks".
#
#   scripts/packaging/mac-test.sh DMG OUT
#
# On a Mac with no Rust toolchain and no ONNX Runtime of its own (a fresh runner), so a
# library found only outside the bundle fails. OUT gets checks.txt (one `PASS|FAIL name: detail`
# a line, then the count) and every command's output, the home folder written as <home>.
# It opens one test window: `iwannaread overlay` for a few seconds, for the fonts check.
# It installs nothing in /Applications and clicks nothing. Exit 0 only when every check passes.
set -uo pipefail
dmg=$(cd "$(dirname "${1:?DMG}")" && pwd)/$(basename "$1")
out=$(mkdir -p "${2:?OUT}" && cd "$2" && pwd)
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
# Resolved with `cd -P`: macOS's temp folder sits under /var, a link to /private/var, and dyld
# reports the resolved path, so the bundle paths compared below must be resolved too.
work=$(cd -P "$(mktemp -d "${TMPDIR:-/tmp}/iwr-mac-test.XXXXXX")" && pwd)
mnt=$work/volume apps=$work/Applications
app=$apps/iwannaread.app c=$apps/iwannaread.app/Contents exe=$apps/iwannaread.app/Contents/MacOS/iwannaread
pass=0 fail=0 opid=

: > "$out/checks.txt"
private() { sed "s|$HOME|<home>|g"; }
check() { # name ok(true|false) [detail]
    local word=FAIL
    if [ "$2" = true ]; then word=PASS pass=$((pass + 1)); else fail=$((fail + 1)); fi
    printf '%s %s: %s\n' "$word" "$1" "${3:-}" | private | tee -a "$out/checks.txt"
}
ok() { "$@" > /dev/null 2>&1 && echo true || echo false; }
tf() { [ "$1" = 0 ] && echo true || echo false; }
keep() { # name command... : its output (stdout and stderr) to OUT/name.txt
    local name=$1
    shift
    "$@" > "$work/$name.raw" 2>&1
    local rc=$?
    private < "$work/$name.raw" > "$out/$name.txt"
    return $rc
}
finish() {
    [ -n "$opid" ] && kill "$opid" 2> /dev/null
    [ -d "$mnt" ] && hdiutil detach -quiet "$mnt" 2> /dev/null
    rm -rf "$work"
}
trap finish EXIT

# --- the download --------------------------------------------------------------------------
check dmg_name "$([[ "$(basename "$dmg")" == "iwannaread-$version-macos-arm64.dmg" ]] && echo true || echo false)" "$(basename "$dmg")"
keep dmg-verify hdiutil verify "$dmg"
check dmg_checksum_verifies "$(tf $?)"
stat -f '%z bytes' "$dmg" > "$out/dmg-size.txt"
mkdir -p "$mnt" "$apps"
# -nobrowse: no Finder window. What Finder shows is the same volume.
keep dmg-attach hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$mnt" "$dmg"
check dmg_mounts "$([ -d "$mnt/iwannaread.app" ] && echo true || echo false)" "$(ls -A "$mnt" | tr '\n' ' ')"
check dmg_has_applications_link "$([ "$(readlink "$mnt/Applications")" = /Applications ] && echo true || echo false)"
check dmg_holds_only_the_app_and_the_link \
    "$([ "$(ls "$mnt" | LC_ALL=C sort | tr '\n' ' ')" = "Applications iwannaread.app " ] && echo true || echo false)"

# --- the drag to Applications ----------------------------------------------------------------
# Finder copies a bundle with its extended attributes, as ditto does.
ditto "$mnt/iwannaread.app" "$app"
hdiutil detach -quiet "$mnt" && check dmg_detaches true || check dmg_detaches false
(cd "$app" && find . -type f -exec stat -f '%z %N' {} + | sort -k2) > "$out/files.txt"
du -sk "$app" | awk '{printf "%.1f MB\n", $1 / 1024}' > "$out/installed-size.txt"

# --- what the bundle holds -------------------------------------------------------------------
plist() { /usr/libexec/PlistBuddy -c "Print :$1" "$c/Info.plist" 2> /dev/null; }
keep plist-lint plutil -lint "$c/Info.plist"
check info_plist_is_valid "$(tf $?)"
want() { check "plist_$1" "$([ "$(plist "$1")" = "$2" ] && echo true || echo false)" "$(plist "$1")"; }
want CFBundleIdentifier com.lightningstudiosoft.iwannaread
want CFBundleExecutable iwannaread
want CFBundlePackageType APPL
want CFBundleShortVersionString "${version%%[-+]*}"
want CFBundleVersion "${version%%[-+]*}"
want LSUIElement true
want LSMinimumSystemVersion 14.0
want CFBundleIconFile iwannaread
check plist_NSScreenCaptureUsageDescription "$([ -n "$(plist NSScreenCaptureUsageDescription)" ] && echo true || echo false)" \
    "$(plist NSScreenCaptureUsageDescription)"
for f in MacOS/iwannaread Frameworks/libonnxruntime.1.dylib Resources/NotoSansCJK-Regular.ttc \
    Resources/NotoSansCJK-Bold.ttc Resources/iwannaread.icns Resources/LICENSE Resources/THIRD-PARTY-NOTICES \
    Resources/licenses/LICENSE-noto-cjk.txt Resources/licenses/onnxruntime/LICENSE \
    Resources/licenses/onnxruntime/ThirdPartyNotices.txt; do
    check "has_$f" "$([ -f "$c/$f" ] && [ ! -L "$c/$f" ] && echo true || echo false)"
done
keep icon iconutil -c iconset -o "$work/icon.iconset" "$c/Resources/iwannaread.icns"
rc=$?
check icon_is_a_valid_icns "$([ $rc = 0 ] && [ -f "$work/icon.iconset/icon_512x512@2x.png" ] && echo true || echo false)" \
    "$(ls "$work/icon.iconset" 2> /dev/null | tr '\n' ' ')"

# --- linking: nothing outside the bundle or the system -----------------------------------------
for m in "$exe" "$c/Frameworks/libonnxruntime.1.dylib"; do
    n=$(basename "$m")
    check "arm64_$n" "$([ "$(lipo -archs "$m")" = arm64 ] && echo true || echo false)" "$(lipo -archs "$m")"
    keep "otool-L-$n" otool -L "$m"
    # Line 1 is the file's own name; a dylib's line 2 is its install name.
    bad=$(tail -n +2 "$work/otool-L-$n.raw" | awk '{print $1}' |
        grep -Ev '^(@rpath/|@executable_path/|@loader_path/|/usr/lib/|/System/Library/)' | tr '\n' ' ')
    check "links_only_bundle_and_system_$n" "$([ -z "$bad" ] && echo true || echo false)" "${bad:-none outside}"
    for r in $(tail -n +2 "$work/otool-L-$n.raw" | awk '{print $1}' | sed -n 's|^@rpath/||p'); do
        [ "$r" = "${n}" ] && continue # a dylib's own install name
        check "rpath_target_in_frameworks_$r" "$([ -f "$c/Frameworks/$r" ] && echo true || echo false)"
    done
    keep "otool-l-$n" otool -l "$m"
    rp=$(grep -A2 LC_RPATH "$work/otool-l-$n.raw" | awk '$1 == "path" {print $2}' | tr '\n' ' ')
    check "rpaths_relative_$n" \
        "$(grep -A2 LC_RPATH "$work/otool-l-$n.raw" | awk '$1 == "path" {print $2}' | grep -qv '^@' && echo false || echo true)" \
        "${rp:-none}"
    check "no_build_paths_in_load_commands_$n" \
        "$(grep -Eq '/nix/store|/opt/homebrew|/usr/local/|/Users/' "$work/otool-l-$n.raw" && echo false || echo true)"
done

# --- the signature ------------------------------------------------------------------------------
keep codesign-verify codesign --verify --strict --deep --verbose=4 "$app"
check codesign_verify_strict_deep "$(tf $?)" "$(tail -1 "$out/codesign-verify.txt")"
keep codesign-display codesign --display --verbose=4 "$app"
check signature_is_adhoc "$(ok grep -q '^Signature=adhoc' "$out/codesign-display.txt")"
check signature_identifier "$(ok grep -q '^Identifier=com.lightningstudiosoft.iwannaread$' "$out/codesign-display.txt")"
check signature_binds_info_plist "$(ok grep -Eq '^Info.plist entries=[1-9]' "$out/codesign-display.txt")"
check signature_seals_resources "$(ok grep -Eq '^Sealed Resources version=2' "$out/codesign-display.txt")"
keep codesign-dylib codesign --verify --strict --verbose=2 "$c/Frameworks/libonnxruntime.1.dylib"
check dylib_signature_verifies "$(tf $?)"
# What Gatekeeper says about a download of it (recorded; the report explains it).
keep spctl-assess spctl --assess --type execute --verbose=4 "$app"

# --- running it from Applications ----------------------------------------------------------------
# DYLD_PRINT_LIBRARIES names every library dyld loads, so the ONNX Runtime it found is on record.
# Set by bash itself: /usr/bin/env is a system program, and SIP strips DYLD_* when one starts.
DYLD_PRINT_LIBRARIES=1 "$exe" --version > "$work/version.raw" 2>&1
rc=$?
private < "$work/version.raw" > "$out/version.txt"
check version_runs "$([ $rc = 0 ] && grep -q "^iwannaread $version" "$out/version.txt" && echo true || echo false)" \
    "$(grep -m1 '^iwannaread' "$out/version.txt")"
# dyld prints `dyld[PID]: PATH` (older versions `dyld: loaded: PATH`).
loaded=$(grep -m1 '^dyld.*libonnxruntime' "$work/version.raw" | awk '{print $NF}')
check onnxruntime_loaded_from_the_bundle "$([ "$loaded" = "$c/Frameworks/libonnxruntime.1.dylib" ] && echo true || echo false)" \
    "$(private <<< "$loaded")"
keep credits "$exe" --credits
rc=$?
check credits_print_the_notices "$([ $rc = 0 ] && grep -q 'THIRD-PARTY NOTICES FOR IWANNAREAD' "$out/credits.txt" &&
    cmp -s "$out/credits.txt" "$c/Resources/THIRD-PARTY-NOTICES" && echo true || echo false)" \
    "$(wc -c < "$out/credits.txt" | tr -d ' ') bytes, same as Resources/THIRD-PARTY-NOTICES"
keep probe "$exe" probe
rc=$?
check probe_finds_appkit "$([ $rc = 0 ] && grep -q '"backend": "appkit"' "$out/probe.txt" &&
    grep -q '"implemented": true' "$out/probe.txt" && echo true || echo false)"

# The fonts: the overlay reads them from Contents/Resources when no IWR_FONT_* is set, and warns
# "IWR_FONT_REGULAR is not set or unreadable; falling back to system fonts" when it finds none.
# A copy without the fonts must warn (so a pass is not a quiet log).
overlay() { # tag app : starts the overlay from app, waits for its window, stops it
    local log=$work/overlay-$1.raw
    (exec env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD RUST_LOG=warn,iwannaread=info,iced_layershell=info \
        IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1 "$2/Contents/MacOS/iwannaread" overlay --text 'フォントの確認' 2> "$log" > /dev/null) &
    opid=$!
    for _ in $(seq 1 60); do
        grep -q 'appkit window opened' "$log" 2> /dev/null && break
        kill -0 "$opid" 2> /dev/null || break
        sleep 1
    done
    sleep 2
    kill "$opid" 2> /dev/null
    wait "$opid" 2> /dev/null
    opid=
    sed 's/\x1b\[[0-9;]*m//g' "$log" | private > "$out/overlay-$1.txt"
}
overlay bundle "$app"
check overlay_window_opened "$(ok grep -q 'appkit window opened' "$out/overlay-bundle.txt")"
check fonts_found_in_the_bundle "$(grep -q 'appkit window opened' "$out/overlay-bundle.txt" &&
    ! grep -q 'falling back to system fonts' "$out/overlay-bundle.txt" && echo true || echo false)"
ditto "$app" "$work/nofonts/iwannaread.app"
rm "$work/nofonts/iwannaread.app/Contents/Resources/"NotoSansCJK-*.ttc
overlay nofonts "$work/nofonts/iwannaread.app"
check control_without_fonts_warns "$([ "$(grep -c 'falling back to system fonts' "$out/overlay-nofonts.txt")" = 2 ] && echo true || echo false)"

# --- removal: moving the bundle to the Bin is all there is ----------------------------------------
rm -rf "$app" "$work/nofonts"
check removed "$([ ! -e "$app" ] && echo true || echo false)"
ls -d "$HOME/Library/Application Support/iwannaread" "$HOME/Library/Logs/iwannaread" \
    "$HOME/Library/Caches/iwannaread" 2>&1 | private > "$out/left-in-home.txt"

echo "$pass passed, $fail failed" | tee -a "$out/checks.txt"
[ "$fail" = 0 ]
