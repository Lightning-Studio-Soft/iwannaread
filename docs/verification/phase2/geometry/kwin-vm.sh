#!/usr/bin/env bash
# KWin in the KDE Plasma VM (docs/phase2/geometry.md "Live: KWin in the KDE
# VM"). The VM is the main checkout's (scripts/vm/kde/run.sh and its state
# under that checkout's .cache/vm/kde); this copies the binaries, the dev
# shell's library path and kwin-vm-guest.sh into the guest's /tmp/g over SSH
# (the guest's /repo is the main checkout, not this worktree), runs it, and
# fetches /tmp/g/out. Run from the repo root inside `nix develop`, after
#   cargo build -p iwr-capture-probe -p iwr-stimulus
#   cargo build --release --manifest-path spikes/geometry/Cargo.toml --bin x11-game
#
#   bash docs/verification/phase2/geometry/kwin-vm.sh <main-checkout> <out-dir>
set -uo pipefail
main=${1:?main checkout with the VM}; out=${2:?out dir}
root=$(cd "$(dirname "$0")/../../../.." && pwd)
vm=$main/scripts/vm/kde/run.sh
mkdir -p "$out"; out=$(cd "$out" && pwd)
"$vm" ssh true || { echo "the VM is not up: $vm start && $vm wait" >&2; exit 1; }
# Tools the guest script needs, from the host's store (the guest mounts it).
tools=$(for p in jq xorg.xwd xorg.xwininfo imagemagick; do nix build --no-link --print-out-paths "nixpkgs#$p" | grep -v -- '-man$\|-doc$\|-dev$' | head -n1; done | sed 's|$|/bin|' | paste -sd:)
{ echo "export LD_LIBRARY_PATH=$LD_LIBRARY_PATH"; echo "export PATH=$tools:\$PATH"; } >"$root/.cache/tmp/kwin-devenv.sh"
"$vm" ssh "rm -rf /tmp/g && mkdir -p /tmp/g"
for f in "$root/target/debug/iwr-capture-probe" "$root/target/debug/iwr-stimulus" \
         "$root/spikes/geometry/target/release/x11-game" "$root/.cache/tmp/kwin-devenv.sh:devenv.sh" \
         "$root/docs/verification/phase2/geometry/kwin-vm-guest.sh"; do
  src=${f%%:*}; name=${f#*:}; [ "$name" = "$f" ] && name=$(basename "$src")
  "$vm" ssh "cat > /tmp/g/$name && chmod +x /tmp/g/$name" <"$src" || { echo "copy $name failed" >&2; exit 1; }
done
"$vm" ssh "bash /tmp/g/kwin-vm-guest.sh" 2>&1 | tee "$out/guest.log"
"$vm" fetch /tmp/g/out "$out"
