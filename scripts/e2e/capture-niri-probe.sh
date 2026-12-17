#!/usr/bin/env bash
# What does nested niri offer for window capture? Run inside `nix develop`:
#   scripts/e2e/capture-niri-probe.sh <display-number> > out.txt
# Lists the capture-related Wayland globals, the names on the session's
# private bus (niri registers its Mutter-compatible ScreenCast API, which
# xdg-desktop-portal-gnome uses, only when run with --session), and what
# iwr-capture sees.
set -u
num=$1
repo=$(cd "$(dirname "$0")/../.." && pwd)
state=$repo/.cache/sessions/niri-probe-$num; rm -rf "$state"
"$repo/scripts/nested/session.sh" start niri "$num" "$state" || exit 1
trap '"$repo/scripts/nested/session.sh" stop "$state"' EXIT
source "$state/env"
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo refusing; exit 2 ;; esac
echo "== capture-related globals"
wayland-info 2>/dev/null | grep -oE "interface: '[a-z0-9_]+'" | grep -E 'capture|screencopy|toplevel|export_dmabuf' | sort -u
echo "== session bus names"
dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ListNames | grep -o 'string "[^"]*"' | grep -v '":'
echo "== probe globals"
"$repo/target/debug/iwr-capture-probe" globals | jq -c '{ext_capture, ext_window_capture_available, compositor}'
echo "== niri log mentions"
grep -iE 'screencast|pipewire|gbm|dbus' "$state/log/compositor.log" | head -10 | cut -c1-200
