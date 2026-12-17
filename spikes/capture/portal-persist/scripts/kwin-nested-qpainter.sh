#!/usr/bin/env bash
# Why the KDE run uses kwin-virtual.sh: the harness's KWin (scripts/nested/session.sh,
# x11-windowed backend on Xvfb) composites with QPainter, and KWin refuses every
# screencast unless it composites with OpenGL. This records both facts.
#
#   nix develop -c spikes/capture/portal-persist/scripts/kwin-nested-qpainter.sh <number> [out-file]
set -uo pipefail
num=${1:?number}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
cd "$repo"
out=${2:-$repo/docs/verification/phase0/capture/portal-persist/kde/kde-nested-xvfb-qpainter.txt}
work=$repo/.cache/portal-persist/run-kde-nested
state=$work/state
rm -rf "$work"; mkdir -p "$state/data/applications"
export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR
# xdg-desktop-portal-kde needs its restricted Wayland interfaces, as on the virtual backend.
xdpk=$(nix build --no-link --print-out-paths nixpkgs#kdePackages.xdg-desktop-portal-kde 2>/dev/null | head -n1)
install -m 644 "$xdpk/share/applications/org.freedesktop.impl.portal.desktop.kde.desktop" "$state/data/applications/"
"$repo/scripts/nested/session.sh" start kwin "$num" "$state" >"$work/harness.log" 2>&1 || { echo "kwin did not start" >&2; exit 1; }
cleanup() {
  "$here/portals.sh" stop "$state" >/dev/null 2>&1
  [ -n "${game:-}" ] && kill "$game" 2>/dev/null
  "$repo/scripts/nested/session.sh" stop "$state" >/dev/null 2>&1
}
trap cleanup EXIT
(
  source "$state/env"
  case "$XDG_RUNTIME_DIR" in "/tmp/claude-1000/iwr-rt$num") ;; *) exit 2 ;; esac
  exec "$repo/target/debug/iwr-stimulus" --title "Stimulus VN" --size 800x500 >"$work/game.log" 2>&1 </dev/null
) &
game=$!
sleep 3
"$here/portals.sh" start kde "$state" "$work/persist" >>"$work/harness.log" 2>&1 || { echo "portal stack did not start" >&2; exit 1; }
(
  source "$state/env"; source "$state/portal-env"
  case "$XDG_RUNTIME_DIR" in "/tmp/claude-1000/iwr-rt$num") ;; *) exit 2 ;; esac
  {
    echo "# $(date -Is): KWin from scripts/nested/session.sh (x11-windowed backend on Xvfb :$num)"
    echo "# org.kde.KWin.supportInformation, compositing lines:"
    dbus-send --session --print-reply --dest=org.kde.KWin /KWin org.kde.KWin.supportInformation |
      grep -E 'Compositing Type|Compositing is|OpenGL renderer|Platform' | sed 's/^/  /'
    echo "# client: types=WINDOW, persist_mode=2; the picker appears, then one click on the window card"
  } >"$out"
  "$here/../target/release/iwr-portal-window" --token-file "$work/token.txt" --app-id io.github.iwannaread.PortalWindow \
    --types window >"$work/client.json" 2>"$work/client.log" </dev/null &
  c=$!
  sleep 4
  "$here/input.sh" kde "$state" start >/dev/null 2>&1
  # The KDE picker centres on the 1280x800 output; the only card sits ~215 px below its top.
  "$here/input.sh" kde "$state" click 640 228
  sleep 3
  kill "$c" 2>/dev/null; wait "$c" 2>/dev/null
  "$here/input.sh" kde "$state" stop
  {
    echo "# client log:"; sed 's/^/  /' "$work/client.log"
    echo "# client stdout: $(cat "$work/client.json")"
    echo "# xdg-desktop-portal-kde, screencast lines:"
    grep -E 'screencast|Screencast|compositing|Invalid window|Pipewire stream' "$state/portal-log/backend.log" | sed 's/^/  /'
  } >>"$out"
)
echo "wrote $out"
