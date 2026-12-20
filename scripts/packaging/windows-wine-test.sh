#!/usr/bin/env bash
# The setup program under Wine: install, change choices, upgrade, uninstall, with the files, the
# registry and PATH checked at each step. Wine has no PowerShell and is not Windows: the real test
# is scripts/packaging/windows-test.ps1 on GitHub's Windows runner. This one takes seconds.
#
#   scripts/packaging/windows-wine-test.sh SETUP OLD_SETUP [EVIDENCE_DIR]
#
# SETUP is this version, OLD_SETUP one packed with another version and one file more, old-only.txt
# (docs/phase3/windows-package.md "Tests"). Needs Wine with 32-bit support, as the setup program is a
# 32-bit one:  nix shell --inputs-from . nixpkgs#wineWow64Packages.stable -c …
# It opens no window: no display is given, and every run is silent.
set -uo pipefail
setup=$(realpath "${1:?SETUP}") old=$(realpath "${2:?OLD_SETUP}") evidence=${3:-}
version=$(basename "$setup" | sed 's/^iwannaread-\(.*\)-x86_64-setup.exe$/\1/')
work=$(mktemp -d)
export WINEPREFIX=$work/prefix WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml=;winemenubuilder.exe=d"
export HOME=$work/home
unset DISPLAY WAYLAND_DISPLAY
mkdir -p "$HOME"
trap 'wineserver -k 2> /dev/null; rm -rf "$work"' EXIT
checks=0 fail=0
check() { # check TEXT COMMAND...
    local text=$1
    shift
    checks=$((checks + 1))
    if "$@" > /dev/null 2>&1; then echo "ok   $text"; else echo "FAIL $text"; fail=$((fail + 1)); fi
}
# Output to a file: wineserver keeps a pipe open (agent-notes/wine.md).
w() { timeout 180 wine "$@" > "$work/out" 2>&1 < /dev/null; }
exits() { local want=$1; shift; w "$@"; local got=$?; [ "$got" = "$want" ] || { echo "     exit $got, not $want" >&2; return 1; }; }
reg() { w reg query "$1" /v "$2" && sed -n "s/^ *$2 *REG_[A-Z_]* *//p" "$work/out" | tr -d '\r' | head -1; }
key='HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.lightningstudiosoft.iwannaread'
value_is() { local got; got=$(reg "$key" "$1"); [ "$got" = "$2" ] || { echo "     $1 is '$got', not '$2'" >&2; return 1; }; }
no_key() { ! w reg query "$key"; }
path_is() { local got; got=$(reg 'HKCU\Environment' Path); [ "$got" = "$1" ] || { echo "     PATH is '$got'" >&2; return 1; }; }

w wineboot -i
for u in "$WINEPREFIX"/drive_c/users/*; do [ "${u##*/}" = Public ] || break; done
user=${u##*/}
app=$u/AppData/Local/Programs/iwannaread
appw="C:\\users\\$user\\AppData\\Local\\Programs\\iwannaread"
menu="$u/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/iwannaread.lnk"
desk=$u/Desktop/iwannaread.lnk
# A PATH with a variable in it, longer than an NSIS string can hold.
before="C:\\tools;%USERPROFILE%\\bin;$(printf 'C:\\folder\\%s;' $(seq 1000 1150))C:\\end"
w reg add 'HKCU\Environment' /v Path /t REG_EXPAND_SZ /d "$before" /f
check "the PATH before is ${#before} characters" path_is "$before"

check "the old version installs silently" exits 0 "$old" /S /NORUNTIMECHECK
check "its extra file is there" test -f "$app/old-only.txt"
check "no desktop shortcut unless asked" test ! -e "$desk"
check "PATH is untouched unless asked" path_is "$before"
check "it installs again with both choices" exits 0 "$old" /S /NORUNTIMECHECK /DESKTOP=1 /ADDPATH=1
check "the desktop shortcut is there" test -f "$desk"
check "the folder is at the end of the PATH, and nothing is cut" path_is "$before;$appw"

mkdir -p "$u/AppData/Roaming/iwannaread" "$u/AppData/Local/iwannaread/models"
echo x > "$u/AppData/Roaming/iwannaread/config.toml"
echo x > "$u/AppData/Local/iwannaread/models/m.onnx"
echo mine > "$app/mine.txt"

# The app is busy and does not answer (its first-run download, through a proxy address that never
# connects): setup has to end it, or Windows keeps the files locked. The overlay does not run under
# Wine, so "asked to quit, it quits" is windows-test.ps1's to check.
HTTPS_PROXY=http://10.255.255.1:9 wine "$app/iwannaread.exe" download-models > "$work/busy" 2>&1 < /dev/null &
busy=$!
sleep 5
check "the app is busy while the new version installs" kill -0 "$busy"
check "the new version installs over it" exits 0 "$setup" /S /NORUNTIMECHECK
check "the busy app was closed" eval '! kill -0 "$busy"'
check "the old version's extra file is gone" test ! -e "$app/old-only.txt"
check "the user's own file in the folder is kept" test -f "$app/mine.txt"
for f in iwannaread.exe iwannaread.com iwannaread-start.exe onnxruntime.dll uninstall.exe LICENSE.txt \
    THIRD-PARTY-NOTICES.txt README.txt fonts/NotoSansCJK-Regular.ttc fonts/NotoSansCJK-Bold.ttc \
    licenses/LICENSE-noto-cjk.txt licenses/onnxruntime/LICENSE.txt licenses/onnxruntime/ThirdPartyNotices.txt; do
    check "installed: $f" test -s "$app/$f"
done
check "the setup helper is not installed" test ! -e "$app/helper.exe"
check "the Start menu entry is there" test -f "$menu"
check "the desktop shortcut was kept" test -f "$desk"
check "PATH has the folder once" path_is "$before;$appw"
check "Apps & features: name" value_is DisplayName iwannaread
check "Apps & features: version $version" value_is DisplayVersion "$version"
check "Apps & features: publisher" value_is Publisher "Lightning Studio LLC"
check "Apps & features: folder" value_is InstallLocation "$appw"
check "the settings survived the upgrade" test -f "$u/AppData/Roaming/iwannaread/config.toml"
check "the choices can be taken back" exits 0 "$setup" /S /NORUNTIMECHECK /DESKTOP=0 /ADDPATH=0
check "no desktop shortcut any more" test ! -e "$desk"
check "PATH is as it was before" path_is "$before"
check "PATH again" exits 0 "$setup" /S /NORUNTIMECHECK /ADDPATH=1
[ -n "$evidence" ] && { mkdir -p "$evidence"; (cd "$app" && find . -type f -printf '%s %P\n' | sort -k2) > "$evidence/wine-installed-files.txt"; }

# _?= runs the uninstaller in place, so this waits for it (and it cannot delete itself).
check "the uninstaller runs silently" exits 0 "$app/uninstall.exe" /S "_?=$appw"
rm -f "$app/uninstall.exe"
check "only the user's own file is left in the folder" test "$(find "$app" -type f -printf '%P ')" = "mine.txt "
check "its folders are gone" test -z "$(find "$app" -mindepth 1 -type d)"
check "the Start menu entry is gone" test ! -e "$menu"
check "the registry key is gone" no_key
check "PATH is as it was before setup ever ran" path_is "$before"
check "silent uninstall keeps settings and models" test -f "$u/AppData/Local/iwannaread/models/m.onnx"

# NSIS reads /D= and _?= to the end of the line, without quotes; Wine would quote one argument with a space.
check "it installs once more, into a folder with a space" exits 0 "$setup" /S /NORUNTIMECHECK '/D=C:\my' 'apps\iwannaread'
check "the files are there" test -f "$WINEPREFIX/drive_c/my apps/iwannaread/iwannaread.exe"
check "uninstall with /REMOVEDATA" exits 0 "$WINEPREFIX/drive_c/my apps/iwannaread/uninstall.exe" /S /REMOVEDATA '_?=C:\my' 'apps\iwannaread'
check "settings are gone" test ! -e "$u/AppData/Roaming/iwannaread"
check "models are gone" test ! -e "$u/AppData/Local/iwannaread"

echo "$((checks - fail)) of $checks checks passed"
[ "$fail" = 0 ]
