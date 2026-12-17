#!/usr/bin/env bash
# The compositor's own list of windows, as one JSON value on stdout.
#   windows.sh <kde|cosmic|gnome> <state-dir>
# kde:    a KWin script (loaded over the session's private bus) logs
#         workspace.windowList() to the compositor log; this prints that line.
#         Needs QT_FORCE_STDERR_LOGGING=1 in KWin's environment.
# cosmic: lswt over ext_foreign_toplevel_list_v1 (toplevels only: the COSMIC
#         picker is a layer-shell surface, which no protocol lists).
# gnome:  scripts/gnome/windows.sh (every window actor, Wayland and X11).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
desk=${1:?desktop}; state=$(cd "${2:?state dir}" && pwd)
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
case "$desk" in
kde)
  tag="IWR-WINLIST-$$-$RANDOM"
  js=$state/winlist-$$.js
  cat >"$js" <<JS
const out = workspace.windowList().map(w => ({
  caption: w.caption, resourceClass: String(w.resourceClass), desktopFileName: w.desktopFileName,
  pid: w.pid, normalWindow: w.normalWindow, dialog: w.dialog, popup: w.popupWindow,
  specialWindow: w.specialWindow, skipTaskbar: w.skipTaskbar, active: w.active,
  geometry: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height]
}));
console.log("$tag " + JSON.stringify(out));
JS
  name=iwrwinlist$$
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "string:$js" "string:$name" | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null
  for _ in $(seq 50); do grep -q "$tag" "$state/log/compositor.log" && break; sleep 0.1; done
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "string:$name" >/dev/null
  rm -f "$js"
  grep -o "$tag .*" "$state/log/compositor.log" | tail -n1 | cut -d' ' -f2- ;;
cosmic)
  lswt=$(nix build --no-link --print-out-paths nixpkgs#lswt 2>/dev/null | head -n1)/bin/lswt
  "$lswt" -j ;;
gnome)
  "$repo/scripts/gnome/windows.sh" "$state" ;;
*) echo "unknown desktop $desk" >&2; exit 2 ;;
esac
