#!/usr/bin/env bash
# Screenshot an isolated GNOME Shell session started by session.sh, through
# org.gnome.Shell.Screenshot (allowed for any caller because the session runs
# in unsafe mode). The image has the stage's physical resolution.
#   scripts/gnome/shot.sh <state-dir> <out.png>
set -euo pipefail
state=${1:?state dir}; out=${2:?out.png}
# shellcheck disable=SC1091
source "$state/env"
mkdir -p "$(dirname "$out")"
out=$(cd "$(dirname "$out")" && pwd)/$(basename "$out")
res=$(gdbus call --session --dest org.gnome.Shell.Screenshot --object-path /org/gnome/Shell/Screenshot \
  --method org.gnome.Shell.Screenshot.Screenshot false false "$out")
case "$res" in
"(true,"*) ;;
*) echo "screenshot failed: $res" >&2; exit 1 ;;
esac
