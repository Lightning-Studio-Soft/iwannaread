#!/usr/bin/env bash
# enter.sh PID 'commands': run shell commands inside a running sandbox (for
# debugging a test by hand). PID is any process inside it, as seen from the host.
# The commands get the same environment as the test (scripts/env.sh) plus Wine
# on PATH and these variables: R (repo), S (spike), C (.cache/hooked-wine),
# X (scratch).
set -euo pipefail
[ $# -eq 2 ] || { echo "usage: $0 PID 'commands'" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
wine=${HW_WINE:-$(nix build --no-link --print-out-paths --inputs-from "$repo" nixpkgs#wine64)}
exec nsenter -t "$1" -U -n -m -p --preserve-credentials -- env \
  HW_SCRATCH="${HW_SCRATCH:-/tmp/claude-1000/iwr-hw}" HW_DISPLAY="${HW_DISPLAY:-220}" \
  HW_ENV="$here/env.sh" HW_WINE="$wine" R="$repo" S="$repo/spikes/hooked-wine" \
  C="$repo/.cache/hooked-wine" bash -c '
source "$HW_ENV"; export PATH=$HW_WINE/bin:$PATH; X=$HW_SCRATCH
'"$2"
