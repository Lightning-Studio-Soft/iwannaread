#!/usr/bin/env bash
# Signs Windows programs in place as "Lightning Studio LLC", from Linux, with Microsoft's Artifact
# Signing on a Windows PC (docs/phase3/windows-package.md "Signing"):
#
#   IWR_WIN_HOST=user@host IWR_WIN_SIGNING=FILE scripts/windows/sign.sh --check
#   IWR_WIN_HOST=user@host IWR_WIN_SIGNING=FILE scripts/windows/sign.sh PROGRAM...
#
# FILE is SignTool's metadata file: Endpoint, CodeSigningAccountName, CertificateProfileName, and
# ExcludeCredentials with every sign-in but the Azure CLI's. It holds no secret, and is not in the
# repository: it names one maintainer's account.
#
# The programs go to a folder of their own under ~/iwannaread-test/.cache on the PC, sign.ps1 signs
# and checks them there, and they come back only when nothing but the signature changed.
# makensis runs this too, for the uninstaller and the setup program (scripts/packaging/windows.sh).
set -euo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
metadata=${IWR_WIN_SIGNING:?set IWR_WIN_SIGNING to the signing metadata file}
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
die() { echo "sign.sh: $*" >&2; exit 1; }
quiet() { grep -v 'post-quantum\|store now\|upgraded' >&2 || true; }
ssh_() { ssh -o BatchMode=yes "$host" "$@" 2> >(quiet) | tr -d '\r'; }
[ $# -gt 0 ] || die "which files? PROGRAM..., or --check"
[ -f "$metadata" ] || die "no $metadata"

work=$(mktemp -d)
dir=iwannaread-test/.cache/sign/$(date +%s)-$$
win=${dir//\//\\}
cleanup() {
    rm -rf "$work"
    ssh_ "if exist \"$win\" rmdir /s /q \"$win\"" || true
}
trap cleanup EXIT
mkdir -p "$work/files"
if [ "$1" != --check ]; then
    for f in "$@"; do
        [ -f "$f" ] || die "no $f"
        [ ! -e "$work/files/$(basename "$f")" ] || die "two files are called $(basename "$f")"
        cp "$f" "$work/files/"
    done
fi
cp "$metadata" "$work/metadata.json"
cp "$root/scripts/windows/sign.ps1" "$root/spikes/win32-overlay/scripts/windows-session.ps1" "$work/"
ssh_ "mkdir \"$win\""
scp -q -r -o BatchMode=yes "$work/files" "$work/metadata.json" "$work/sign.ps1" "$work/windows-session.ps1" "$host:$dir/" 2> >(quiet)

ps="powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File"
what="-Folder \"$win\\files\""
[ "$1" != --check ] || what=-Check
sign() { ssh_ "$ps \"$win\\sign.ps1\" -Metadata \"$win\\metadata.json\" $what"; }
code=0
sign || code=$?
if [ $code = 3 ]; then
    echo "sign.sh: renewing Azure's token in the PC's desktop session"
    home=$(ssh_ 'echo %USERPROFILE%')
    ssh_ "$ps \"$win\\windows-session.ps1\" -Task iwr-sign-token -Timeout 120 -Script \"$home\\$win\\sign.ps1\" -Done \"$home\\$win\\token.txt\" -ScriptArgs \"-Renew $home\\$win\\token.txt\"" ||
        die "the desktop session did not answer: is someone signed in on the PC?"
    code=0
    sign || code=$?
fi
[ $code != 3 ] || die "not signed in to Azure: on the PC, az login --tenant <the signing account's tenant>"
[ $code = 0 ] || die "nothing was changed here"
[ "$1" != --check ] || exit 0

scp -q -r -o BatchMode=yes "$host:$dir/files" "$work/back" 2> >(quiet)
for f in "$@"; do
    name=$(basename "$f")
    size=$(stat -c %s "$f")
    # A signature is added after the program. Inside it, only the header's checksum (4 bytes) and
    # where the signature is (8 bytes) change.
    changed=$( (cmp -l -n "$size" "$f" "$work/back/$name" || true) | wc -l)
    [ "$(stat -c %s "$work/back/$name")" -ge "$size" ] && [ "$changed" -le 12 ] ||
        die "$name came back with $changed bytes of the program changed"
done
for f in "$@"; do
    name=$(basename "$f")
    cat "$work/back/$name" > "$f" # keeps the file's mode
done
