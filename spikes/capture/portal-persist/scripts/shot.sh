#!/usr/bin/env bash
# Screenshot of an isolated session, per desktop.
#   shot.sh <kde|cosmic|gnome> <state-dir> <out.png>
# kde:    iwr-kwin-shot (org.kde.KWin.ScreenShot2.CaptureWorkspace, no cursor)
# cosmic: scripts/nested/shot.sh (the Xvfb framebuffer, cropped to cosmic-comp's window)
# gnome:  scripts/gnome/shot.sh (org.gnome.Shell.Screenshot)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
desk=${1:?desktop}; state=$(cd "${2:?state dir}" && pwd); out=${3:?out.png}
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "$desk" in
kde)
  tmp=$(mktemp --suffix=.pam -p "$state")
  "$here/../target/release/iwr-kwin-shot" "$tmp" 2>/dev/null
  magick "$tmp" "$out"; rm -f "$tmp" ;;
cosmic) "$repo/scripts/nested/shot.sh" "$state" "$out" ;;
gnome) "$repo/scripts/gnome/shot.sh" "$state" "$out" ;;
*) echo "unknown desktop $desk" >&2; exit 2 ;;
esac
