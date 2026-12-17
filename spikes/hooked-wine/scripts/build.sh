#!/usr/bin/env bash
# Build the hooked-wine spike: the test game for 64- and 32-bit Windows, and
# the Linux receiver, all into the repo's target dir (one target dir for the
# workspace and this spike; CARGO_TARGET_DIR overrides it). From the repo root:
#
#   spikes/hooked-wine/scripts/build.sh
#
# Uses spikes/hooked-wine/toolchain.nix (pinned by the repo's flake.lock): the
# flake's Rust plus the i686-pc-windows-gnu std, and MinGW GCC for both arches.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
tc() { nix build --no-link --print-out-paths -f "$here/toolchain.nix" "$1" | grep -v -- '-man$' | head -n1; }
rust=$(tc rust)
cc32=$(tc mingw32-cc)
bu32=$(tc mingw32-binutils)
pt32=$(tc mingw32-pthreads)
mcf32=$(tc mingw32-mcfgthread)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$repo/target}
# The x86_64 MinGW linker and pthreads come from the flake's `.#windows` shell.
nix develop "$repo#windows" -c bash -c '
  set -euo pipefail
  export PATH="'"$rust"'/bin:'"$cc32"'/bin:'"$bu32"'/bin:$PATH"
  export CARGO_TARGET_I686_PC_WINDOWS_GNU_LINKER=i686-w64-mingw32-gcc
  # Static mcfgthread: the 32-bit exe needs no extra DLL next to it.
  export CARGO_TARGET_I686_PC_WINDOWS_GNU_RUSTFLAGS="-L native='"$pt32"'/lib -C link-arg='"$mcf32"'/lib/libmcfgthread.a -C link-arg=-lntdll -C link-arg=-lkernel32"
  cd "'"$here"'"
  cargo build -p iwr-vn-gdi --target x86_64-pc-windows-gnu
  cargo build -p iwr-vn-gdi --target i686-pc-windows-gnu
  cargo build -p hooked-wine-receiver
'
t=$CARGO_TARGET_DIR
ls -l "$t"/{x86_64,i686}-pc-windows-gnu/debug/iwr-vn-gdi.exe "$t/debug/hooked-wine-receiver" "$t/debug/hooked-wine-analyze"
