#!/usr/bin/env bash
# S4: run the probe natively and as a Flatpak against one nested compositor.
# Run inside `nix develop`, from the repo root, after building both binaries
# (commands in docs/spikes/S4-flatpak-sandbox.md):
#
#   spikes/flatpak-probe/run-probe.sh <cosmic|kwin|niri|sway|hyprland> <display-number>
#
# Writes logs and cropped screenshots to docs/verification/phase0/flatpak/ and
# full-size screenshots and in-sandbox capture PNGs to .cache/flatpak-probe/.
set -euo pipefail

comp=${1:?compositor}; disp=${2:?display number}
repo=$(pwd)
ev=$repo/docs/verification/phase0/flatpak
scratch=$repo/.cache/flatpak-probe/$comp
state=$repo/.cache/flatpak-probe/sessions/$comp
native=$repo/spikes/flatpak-probe/target/release/flatpak-probe
app=dev.iwannaread.FlatpakProbe
hold=8
mkdir -p "$ev" "$scratch"
rm -f "$scratch"/*.png

# Hyprland is not in the harness. Aquamarine has no X11 backend, so this nests it
# as a Wayland client of a harness session (IWR_HYPR_HOST, default niri).
# Result 2026-10-08: Hyprland 0.56.2 aborts in CBackend::create() under every
# host: sway 1.12 offers xdg_wm_base v5 (it binds v6), niri on Xvfb offers
# zwp_linux_dmabuf_v1 v3 (it binds v4), and KWin and cosmic-comp on Xvfb fail
# too. A crashed Hyprland leaves a child that ignores SIGTERM; kill it with -9.
host=$comp
[ "$comp" = hyprland ] && host=${IWR_HYPR_HOST:-niri}
scripts/nested/session.sh stop "$state" 2>/dev/null || true
scripts/nested/session.sh start "$host" "$disp" "$state"
# The env file carries the session's private session bus, a dead system bus
# address and no XDG_SESSION_ID, so neither the compositor nor `flatpak run`
# (its D-Bus proxy, portals) can reach the real login session.
# shellcheck disable=SC1091
source "$state/env"
# The harness points XDG_DATA_HOME at scratch, which would hide the user
# Flatpak installation, so name it explicitly.
export FLATPAK_USER_DIR=$HOME/.local/share/flatpak

hypr_pid=""
if [ "$comp" = hyprland ]; then
  HYPR=$(nix build --no-link --print-out-paths nixpkgs#hyprland 2>/dev/null | grep -v -E -- "-(man|doc|dev)\$" | head -n1)
  mkdir -p "$XDG_CONFIG_HOME/hypr"
  cat >"$XDG_CONFIG_HOME/hypr/hyprland.conf" <<"EOF"
monitor = , preferred, 0x0, 1
xwayland {
  enabled = false
}
animations {
  enabled = false
}
misc {
  disable_hyprland_logo = true
  disable_splash_rendering = true
}
ecosystem {
  no_update_news = true
  no_donation_nag = true
}
EOF
  before=$(ls "$XDG_RUNTIME_DIR" | grep -E "^wayland-[0-9]+\$" || true)
  # Aquamarine also creates a DRM/libseat backend and opens real /dev/dri/card*
  # and /dev/input devices if it can. Hide them; keep only the render node.
  bwrap --dev-bind / / --tmpfs /dev/input --tmpfs /dev/dri --dev-bind /dev/dri/renderD128 /dev/dri/renderD128 -- \
    "$HYPR/bin/Hyprland" --config "$XDG_CONFIG_HOME/hypr/hyprland.conf" >"$state/log/hyprland.log" 2>&1 &
  hypr_pid=$!
  for _ in $(seq 100); do
    sock=$(ls "$XDG_RUNTIME_DIR" | grep -E "^wayland-[0-9]+\$" | grep -v -x -F "$before" || true)
    [ -n "$sock" ] && break
    sleep 0.2
  done
  [ -n "$sock" ] || { echo "Hyprland socket did not appear; see $state/log/hyprland.log" >&2; exit 1; }
  export WAYLAND_DISPLAY=$sock
  sleep 2
fi

# Park the pointer: nested KWin draws a very large software cursor at 0,0.
[ -n "$IWR_XVFB_DISPLAY" ] && DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 1279 799 || true

# A foreign toplevel for the toplevel list and toplevel capture.
foot -a foot -T "iwr-s4-foot" sh -c 'echo S4 toplevel target; sleep 600' >/dev/null 2>&1 &
foot_pid=$!
sleep 2

shot() { # shot <name>: full-size screenshot plus a crop around the probe surface
  local full=$scratch/$1-full.png
  scripts/nested/shot.sh "$state" "$full"
  local colour=$2 bbox
  # Bounding box of the probe's exact colour; fall back to the top-left corner.
  bbox=$(magick "$full" -alpha off -fill black +opaque "$colour" -fill white -opaque "$colour" -trim -format '%wx%h%O' info: 2>/dev/null || true)
  local count
  count=$(magick "$full" -alpha off -fill black +opaque "$colour" -fill white -opaque "$colour" -format '%[fx:round(mean*w*h)]' info:)
  echo "pixel-probe $1: $count px of $colour; bbox=$bbox; size=$(magick identify -format '%wx%h' "$full")" | tee -a "$ev/$comp-pixel-probe.txt"
  if [ "$count" -gt 0 ] && [[ $bbox =~ ^([0-9]+)x([0-9]+)\+([0-9]+)\+([0-9]+)$ ]]; then
    local w=${BASH_REMATCH[1]} h=${BASH_REMATCH[2]} x=${BASH_REMATCH[3]} y=${BASH_REMATCH[4]}
    local cx=$((x > 24 ? x - 24 : 0)) cy=$((y > 24 ? y - 24 : 0))
    magick "$full" -crop "$((w + 48))x$((h + 48))+$cx+$cy" +repage "$ev/$comp-$1.png"
  else
    magick "$full" -crop 1040x340+0+0 +repage "$ev/$comp-$1.png"
  fi
}

: >"$ev/$comp-pixel-probe.txt"
{
  echo "# $comp, $(date -Is)"
  case $comp in
  cosmic) echo "cosmic-comp: $(nix build --no-link --print-out-paths nixpkgs#cosmic-comp 2>/dev/null | head -n1)" ;;
  niri) echo "niri: $(nix build --no-link --print-out-paths nixpkgs#niri 2>/dev/null | head -n1)" ;;
  kwin) echo "kwin: $(nix build --no-link --print-out-paths nixpkgs#kdePackages.kwin 2>/dev/null | head -n1)" ;;
  sway) echo "sway: $(sway --version)" ;;
  hyprland) echo "hyprland: $("$HYPR/bin/Hyprland" --version 2>/dev/null | head -n1), nested in $(sway --version)" ;;
  weston) echo "weston: $(weston --version)" ;;
  esac
  echo "flatpak: $(flatpak --version)"
} >"$ev/$comp-versions.txt"

# 1. Native: the same probe, built in nix develop.
"$native" --tag "$comp" --hold $hold --capture-dir "$scratch" >"$ev/$comp-native.log" 2>&1 &
p=$!
sleep 4
shot native '#FF00FF'
wait $p || true

# 2. Flatpak, the way a user runs it: --socket=wayland from the manifest.
#    -v prints Flatpak's own security-context decision; WAYLAND_DEBUG=1 traces
#    the launcher's wp_security_context_v1 requests (unset inside the sandbox).
WAYLAND_DEBUG=1 flatpak run -v --unset-env=WAYLAND_DEBUG --filesystem="$scratch" "$app" \
  --tag "$comp" --hold $hold --capture-dir "$scratch" \
  >"$ev/$comp-flatpak.log" 2>"$scratch/flatpak-launcher.log" &
p=$!
sleep 5
shot flatpak '#00FFFF'
wait $p || true
# Which socket the sandbox really gets: the security-context listener or the raw one.
flatpak run -vv --command=sh "$app" -c "echo WAYLAND_DISPLAY=\$WAYLAND_DISPLAY; ls -la /run/flatpak/ /run/user/\$(id -u)/; grep -E \"wayland\" /proc/self/mountinfo" \
  >"$ev/$comp-flatpak-sandbox-socket.txt" 2>"$scratch/flatpak-vv.log" || true
grep -i -E "security context|Wayland socket" "$scratch/flatpak-vv.log" | cut -c1-300 >>"$ev/$comp-flatpak-sandbox-socket.txt" || true
# Keep only the lines that matter from the launcher log.
grep -E "security|Wayland|wayland|wp_security_context" "$scratch/flatpak-launcher.log" \
  | grep -v -E "^\s*$" | sed -E 's/fd [0-9]+/fd N/g' >"$ev/$comp-flatpak-launcher.log" || true

# 3. Flatpak with the raw compositor socket instead of the security-context
#    one (--nosocket=wayland plus the socket path as a file). A possible
#    fallback; it bypasses wp_security_context_v1 entirely. Flatpak unsets
#    WAYLAND_DISPLAY (even --env) when the wayland socket is not granted, so
#    the app has to set it itself; a shell wrapper stands in for that here.
#    xdg-run/NAME is exposed at its host path, so WAYLAND_DISPLAY is absolute.
flatpak run --nosocket=wayland --filesystem="xdg-run/$WAYLAND_DISPLAY" --filesystem="$scratch" \
  --command=sh "$app" -c "WAYLAND_DISPLAY=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY exec flatpak-probe --tag $comp/raw-socket --hold $hold --capture-dir $scratch" \
  >"$ev/$comp-flatpak-rawsocket.log" 2>&1 &
p=$!
sleep 5
shot flatpak-rawsocket '#00FFFF'
wait $p || true

kill $foot_pid 2>/dev/null || true
[ -n "$hypr_pid" ] && { kill "$hypr_pid" 2>/dev/null || true; cp "$state/log/hyprland.log" "$scratch/hyprland.log" 2>/dev/null || true; }
scripts/nested/session.sh stop "$state"
cp "$state/log/compositor.log" "$scratch/compositor.log" 2>/dev/null || true
echo "done: $comp"
