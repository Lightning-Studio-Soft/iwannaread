#!/usr/bin/env bash
# Builds test.yml (ONNX Runtime from source plus the C smoke test) with
# flatpak-builder, isolated from the desktop session, and collects the results.
#
#   nix develop .#flatpak -c bash packaging/flatpak/ort-source/build-test.sh
#
# Environment (defaults in brackets):
#   FLATPAK_USER_DIR  installation holding org.freedesktop.Sdk//26.08
#                     [<repo>/.cache/packaging/flatpak-build-user]
#   ORT_OUT           state, build dir and logs [<repo>/.cache/ort-source]
#   ORT_JOBS          parallel jobs [16]
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out=${ORT_OUT:-$repo/.cache/ort-source}
jobs=${ORT_JOBS:-16}

# Keep flatpak away from the live session, its buses and the shared /tmp.
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
# shellcheck source=../../../scripts/rt.sh
source "$repo/scripts/rt.sh"
rt=$(iwr_rt_dir 248) || exit 1
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR_OVERRIDE:-$rt}
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
export TMPDIR="$repo/.cache/tmp"
mkdir -p "$TMPDIR"
export FLATPAK_USER_DIR=${FLATPAK_USER_DIR:-$repo/.cache/packaging/flatpak-build-user}

mkdir -p "$out/logs"
stamp=$(date +%Y%m%d-%H%M%S)
log="$out/logs/build-$stamp.log"
meta="$out/logs/build-$stamp.meta"

avail_gb=$(df --output=avail -BG "$repo" | tail -1 | tr -dc 0-9)
if [ "$avail_gb" -lt 20 ]; then
  echo "only ${avail_gb} GB free under $repo; need 20" >&2
  exit 1
fi

{
  echo "start $(date -Is)"
  echo "loadavg-start $(cat /proc/loadavg)"
  echo "df-start ${avail_gb}G"
  echo "nproc $(nproc) jobs $jobs"
  flatpak-builder --version
  flatpak --version
} > "$meta"

# Sample the load once a minute while the build runs.
( while sleep 60; do echo "$(date -Is) $(cat /proc/loadavg)"; done ) > "$out/logs/build-$stamp.load" &
sampler=$!
trap 'kill $sampler 2>/dev/null || true' EXIT

t0=$(date +%s)
set +e
flatpak-builder --user --disable-rofiles-fuse --force-clean --keep-build-dirs --ccache \
  --jobs="$jobs" --state-dir="$out/state" \
  "$out/build-dir" "$here/test.yml" > "$log" 2>&1
status=$?
set -e
t1=$(date +%s)

{
  echo "end $(date -Is)"
  echo "status $status"
  echo "wall-seconds $((t1 - t0))"
  echo "loadavg-end $(cat /proc/loadavg)"
  echo "df-end $(df --output=avail -BG "$repo" | tail -1 | tr -d ' ')"
} >> "$meta"
cat "$meta"
tail -40 "$log"
exit $status
