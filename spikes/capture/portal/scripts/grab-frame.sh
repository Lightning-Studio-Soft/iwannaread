#!/usr/bin/env bash
# Pull frames from a PipeWire node of the private session; keep the last
# non-empty one as a PNG.
#   grab-frame.sh <node object.serial> <out.png> [buffers=8]   (inside `nix develop`, session env sourced)
# pipewiresrc's target-object takes the node's object.serial or node.name, not
# its id. The first buffers of an xdpw stream can be all-zero (nothing copied
# yet), so several are pulled. Set GST_LAUNCH and GST_PLUGIN_SYSTEM_PATH_1_0
# beforehand to skip the slow store-path lookups: the stream disappears when
# the portal session closes.
set -euo pipefail
node=${1:?node serial}; out=${2:?out.png}; n=${3:-8}
if [ -z "${GST_LAUNCH:-}" ]; then
  sp() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | head -n1; }
  export GST_LAUNCH="$(sp gst_all_1.gstreamer.bin)/bin/gst-launch-1.0"
  export GST_PLUGIN_SYSTEM_PATH_1_0="$(sp gst_all_1.gstreamer.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-base.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-good.out)/lib/gstreamer-1.0:$(sp pipewire.out)/lib/gstreamer-1.0"
fi
export GST_REGISTRY="${XDG_CACHE_HOME:-/tmp}/gst-registry.bin"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
timeout 20 "$GST_LAUNCH" -q pipewiresrc target-object="$node" num-buffers="$n" always-copy=true \
  ! videoconvert ! pngenc ! multifilesink location="$tmp/f-%03d.png"
best=""
for f in "$tmp"/f-*.png; do
  [ -e "$f" ] || continue
  mean=$(magick "$f" -alpha off -format '%[fx:mean]' info:)
  echo "$(basename "$f") mean=$mean"
  awk -v m="$mean" 'BEGIN { exit !(m > 0) }' && best=$f
done
[ -n "$best" ] || { echo "no non-empty frame" >&2; exit 1; }
magick "$best" -alpha off "$out"
echo "kept $(basename "$best")"
