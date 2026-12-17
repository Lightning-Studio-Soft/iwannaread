#!/usr/bin/env bash
# Frees about 25 GB on a GitHub-hosted Ubuntu runner by deleting toolchains the job never uses,
# in the background so the next steps (the Nix install) go on meanwhile. A debug build of the
# workspace, the Nix closure and a compositor's evidence do not fit in the 14 GB a bare runner
# has left: a nightly run died of it with 83 MB free (docs/phase2/ci.md).
#
#   scripts/ci/free-disk.sh            # start the deletion and return
#   scripts/ci/free-disk.sh --dry-run  # list what would go
set -euo pipefail

dirs=(/usr/local/lib/android /usr/share/dotnet /opt/ghc /usr/local/.ghcup /usr/local/share/boost
    /opt/hostedtoolcache/CodeQL /usr/local/lib/node_modules /usr/share/swift)

if [ "${1:-}" = --dry-run ]; then
    printf '%s\n' "${dirs[@]}"
    exit 0
fi

df -h / | tail -1
existing=()
for d in "${dirs[@]}"; do [ -e "$d" ] && existing+=("$d"); done
[ "${#existing[@]}" -gt 0 ] || { echo "nothing to delete"; exit 0; }
nohup sudo rm -rf "${existing[@]}" > /dev/null 2>&1 &
disown
echo "deleting ${existing[*]} in the background"
