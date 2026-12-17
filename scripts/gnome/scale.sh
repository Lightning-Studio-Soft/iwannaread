#!/usr/bin/env bash
# Set the scale of the virtual monitor of an isolated GNOME session through
# org.gnome.Mutter.DisplayConfig.ApplyMonitorsConfig (temporary method), the same
# call GNOME Settings makes, then print what X11 clients see.
#   scripts/gnome/scale.sh <state-dir> <scale>     e.g. 1, 1.25, 1.5, 2
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
state=${1:?state dir}; scale=${2:?scale}
# shellcheck disable=SC1091
source "$state/env"
dc() { gdbus call --session --dest org.gnome.Mutter.DisplayConfig \
  --object-path /org/gnome/Mutter/DisplayConfig --method "org.gnome.Mutter.DisplayConfig.$1" "${@:2}"; }
st=$(dc GetCurrentState)
serial=$(sed -E 's/^\(uint32 ([0-9]+),.*/\1/' <<<"$st")
connector=$(grep -oE "^\(uint32 [0-9]+, \[\(\('[^']+'" <<<"$st" | sed -E "s/.*'([^']+)'$/\1/")
mode=$(grep -oE "'[0-9]+x[0-9]+@[0-9.]+'" <<<"$st" | head -n1 | tr -d "'")
supported=$(grep -oE "'$mode', [0-9]+, [0-9]+, [0-9.]+, [0-9.]+, \[[^]]*\]" <<<"$st" | sed -E 's/.*\[(.*)\]/\1/')
dc ApplyMonitorsConfig "$serial" 1 \
  "[(0, 0, $scale, uint32 0, true, [('$connector', '$mode', @a{sv} {})])]" '@a{sv} {}' >/dev/null || {
  echo "ApplyMonitorsConfig failed for scale $scale (supported for $mode: $supported)" >&2
  exit 1
}
for _ in $(seq 1 50); do
  cur=$("$here/eval.sh" "$state" 'global.display.get_monitor_scale(0)')
  awk -v a="$cur" -v b="$scale" 'BEGIN { exit !((a - b) ^ 2 < 1e-6) }' && break
  sleep 0.1
done
sleep 0.5 # let XWayland pick up the new output geometry
logical=$("$here/eval.sh" "$state" '(r => r.width + "x" + r.height)(global.display.get_monitor_geometry(0))')
root=$(xwininfo -root | awk '/Width:/ {w=$2} /Height:/ {h=$2} END {print w "x" h}')
ui=$(gdbus call --session --dest org.gnome.Mutter.X11 --object-path /org/gnome/Mutter/X11 \
  --method org.freedesktop.DBus.Properties.Get org.gnome.Mutter.X11 UiScalingFactor 2>/dev/null |
  grep -oE '[0-9]+' | head -n1 || true)
xft=$(xprop -root RESOURCE_MANAGER 2>/dev/null | grep -oE 'Xft.dpi:\\t[0-9.]+' | grep -oE '[0-9.]+$' || true)
printf '{"scale": %s, "mode": "%s", "supported": [%s], "logical_monitor": "%s", "x_root": "%s", "mutter_ui_scaling_factor": %s, "xft_dpi": %s}\n' \
  "$cur" "$mode" "$supported" "$logical" "$root" "${ui:-null}" "${xft:-null}"
