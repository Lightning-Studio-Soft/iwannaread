#!/usr/bin/env bash
# Spike S5 on Hyprland 0.56: start an isolated Hyprland with its XWayland
# (scripts/nested/session.sh hyprland: nested in a headless labwc on the render
# node, /dev/input and the DRM card hidden by bwrap, private buses), float the
# test games, run every geometry source, stop it, and collect
# docs/verification/phase0/geometry/hyprland-results.json. Run from the repo
# root inside `nix develop`, after
#   cargo build --workspace   (iwr-wl-input, used by session.sh)
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml
#   cargo build --release --manifest-path spikes/capture/Cargo.toml
#
#   spikes/geometry/scripts/hyprland-nested.sh [display]   (default 154)
#
# Every evidence file is named hyprland-<NN>-<source>*, so run-all.sh's cleanup
# glob (0*) never deletes it. Before 2026-10-08 this script nested Hyprland in
# sway, which aborts (sway offers xdg_wm_base v5; see hyprland-nested.txt).
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root" || exit 1
disp=${1:-154}
ev=docs/verification/phase0/geometry
state=.cache/s5-hyprland
rm -rf "$state"
rm -f "$ev"/hyprland-0* "$ev/hyprland-results.json"
IWR_HYPR_XWAYLAND=1 scripts/nested/session.sh start hyprland "$disp" "$state" || exit 1
trap 'scripts/nested/session.sh stop "$state"' EXIT
# Float the games (Wayland app_id and X11 WM_CLASS are both iwr-game) so they
# keep their requested 800x500 and can be moved, like sway's "floating enable".
cat >>"$state/hyprland.lua" <<'EOF'
hl.window_rule({ name = "iwr-float-game", match = { class = "^iwr-game$" }, float = true })
EOF
# shellcheck disable=SC1091
(source "$state/env" && hyprctl reload >/dev/null && hyprctl version | head -n1) | tee "$state/hyprland-version.txt"
# The capture globals decide whether "locate" can use a real toplevel capture.
# shellcheck disable=SC1091
(source "$state/env"; wayland-info 2>/dev/null) | grep -oE "interface: '[a-z0-9_]+', +version: +[0-9]+" \
  | sed -E "s/interface: '([^']+)', +version: +([0-9]+)/\1 v\2/" \
  | grep -E 'image_copy_capture|image_capture_source|foreign_toplevel|screencopy|export_dmabuf|linux_dmabuf' \
  >docs/verification/phase0/capture/globals-hyprland.txt
for s in negative fullscreen-wl fullscreen-x11 xwayland ipc-wl ipc-x11 follow-wl follow-x11 locate; do
  spikes/geometry/scripts/run.sh "$state" "$s" >"$state/run-$s.log" 2>&1
  echo "hyprland $s: exit $? $(jq -c '{pass}' "$ev"/hyprland-0*-"$s".json 2>/dev/null | tail -n1)"
done
jq -s 'map({tag, compositor, source, pass, probe_rect, ring_magenta: .check.ring_magenta, ring_pixels: .check.ring_pixels,
           yellow_pixels: .check.yellow_pixels, game_is_fullscreen: .geometry.game_is_fullscreen,
           window_moved: .geometry.window_moved, geometry: .geometry})' "$ev"/hyprland-0*.json >"$ev/hyprland-results.json"
jq -r '.[] | "\(.tag)\t\(.pass)"' "$ev/hyprland-results.json"
