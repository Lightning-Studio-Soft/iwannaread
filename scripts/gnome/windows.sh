#!/usr/bin/env bash
# Print GNOME Shell's view of the windows as JSON: the focus window and every
# window actor in stacking order (bottom first), for both Wayland and X11 clients.
#   scripts/gnome/windows.sh <state-dir>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
"$here/eval.sh" "${1:?state dir}" '(() => {
  const d = global.display;
  const info = w => w ? {
    title: w.title, wm_class: w.wm_class,
    client: w.get_client_type() === 0 ? "wayland" : "x11",
    type: w.window_type, above: w.is_above(), fullscreen: w.is_fullscreen(),
    has_focus: w.has_focus(), skip_taskbar: w.skip_taskbar,
    rect: (r => [r.x, r.y, r.width, r.height])(w.get_frame_rect()),
  } : null;
  return {
    focus_window: info(d.focus_window),
    overview_visible: Main.overview.visible,
    monitor_scale: d.get_monitor_scale(0),
    stack_bottom_to_top: global.get_window_actors().map(a => info(a.meta_window)),
  };
})()'
