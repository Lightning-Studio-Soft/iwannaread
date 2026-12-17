#!/usr/bin/env bash
# The .deb and the AppImage, built in an Ubuntu 22.04 VM (glibc 2.35) from
# this checkout, results in .cache/packaging/native (docs/phase2/packaging.md).
#
#   scripts/packaging/native.sh up          # a fresh jammy VM (scripts/vm/distro/run.sh), booted
#   scripts/packaging/native.sh src         # copy the working tree in as ~/src (tracked and new files)
#   scripts/packaging/native.sh STEP        # deps|build|deb|appimage|facts in the VM (scripts/packaging/native-build.sh)
#   scripts/packaging/native.sh fetch       # ~/out → .cache/packaging/native
#   scripts/packaging/native.sh all         # src, every step, fetch
#   scripts/packaging/native.sh down        # stop the VM
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
vm() { "$root/scripts/vm/distro/run.sh" jammy "$@"; }
out=$root/.cache/packaging/native
case ${1:?up|src|deps|build|deb|appimage|facts|fetch|all|down} in
up)
  vm create
  vm start
  vm wait
  vm ssh 'cloud-init status --wait >/dev/null; . /etc/os-release; echo "$PRETTY_NAME"; ldd --version | head -1'
  ;;
src)
  # What the Flatpak's dir source leaves out, left out here too.
  tarball=$root/.cache/tmp/iwannaread-src.tar.gz
  (cd "$root" && git ls-files -z -co --exclude-standard |
    grep -zvE '^(docs|spikes|fuzz|eval|research_notes|reports)/' |
    tar --null -T - -czf "$tarball")
  vm ssh 'rm -rf ~/src && mkdir -p ~/src'
  vm ssh 'tar -xzf - -C ~/src' <"$tarball"
  ls -l "$tarball"
  ;;
deps | build | deb | appimage | facts)
  vm ssh "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} bash ~/src/scripts/packaging/native-build.sh $1"
  ;;
fetch)
  rm -rf "$out"
  vm fetch out "$out"
  ls -l "$out"
  ;;
all)
  for s in src deps build deb appimage facts fetch; do "$0" "$s"; done
  ;;
down)
  vm stop
  ;;
*) echo "usage: $0 up|src|deps|build|deb|appimage|facts|fetch|all|down" >&2; exit 2 ;;
esac
