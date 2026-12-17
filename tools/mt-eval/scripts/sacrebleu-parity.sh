#!/usr/bin/env bash
# Regenerate tests/fixtures/sacrebleu-parity.json with the real sacreBLEU,
# using the nixpkgs revision pinned in the repo's flake.lock.
# Run from anywhere; requires nix.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' "$here/../../flake.lock" | head -1)
nix shell --impure --expr "(builtins.getFlake \"github:NixOS/nixpkgs/$rev\").legacyPackages.x86_64-linux.python3.withPackages (p: [ p.sacrebleu ])" \
  -c python3 -I "$here/scripts/sacrebleu_parity.py" \
  "$here/tests/fixtures/parity-pairs.json" "$here/tests/fixtures/sacrebleu-parity.json"
echo "wrote $here/tests/fixtures/sacrebleu-parity.json (nixpkgs $rev)"
