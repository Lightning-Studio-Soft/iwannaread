#!/usr/bin/env bash
# Copy the committed tree (git archive HEAD) to ~/iwannaread-phase0/current on
# the Mac, the OCR models the first time, start scripts/mac/cargo.sh there
# detached (a dropped SSH connection doesn't stop it), wait for its "exit N",
# and bring the log back to .cache/mac/mac-<step>.log. From the repo root:
#
#   IWR_MAC_HOST=user@host scripts/mac/sync.sh build
#   IWR_MAC_HOST=user@host scripts/mac/sync.sh test --workspace
#
# Commit first: uncommitted changes are not copied. agent-notes/machines.md
# "Mac test machine" says what may run there (no windows, no screen captures).
set -uo pipefail
host=${IWR_MAC_HOST:?set IWR_MAC_HOST=user@host (agent-notes/machines.md "Mac test machine")}
step=${1:?usage: sync.sh build|test|run [cargo args]}
shift
repo=$(cd "$(dirname "$0")/../.." && pwd)
dir=iwannaread-phase0/current
log=$dir/.cache/mac-$step.log
mac() { ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30 "$host" "$@"; }
if mac "pgrep -f '[s]cripts/mac/cargo.sh' >/dev/null"; then
  echo "an earlier run of scripts/mac/cargo.sh is still going on the Mac; wait for it"
  exit 1
fi
mac "mkdir -p $dir/.cache" || exit 1
# Replace the old tree, keeping only the build output and .cache: extracting over
# it left files another branch had added, and they broke the next build.
mac "find $dir -mindepth 1 -maxdepth 1 ! -name target ! -name .cache -exec rm -rf {} +" || exit 1
git -C "$repo" archive --format=tar HEAD | mac "tar -xf - -C $dir" || exit 1
if ! mac "test -f $dir/.cache/models/MANIFEST.tsv"; then
  tar -C "$repo/.cache" -cf - models | mac "tar -xf - -C $dir/.cache" || exit 1
fi
mac "cd $dir && rm -f .cache/mac-$step.log && nohup bash scripts/mac/cargo.sh $step $* >/dev/null 2>&1 </dev/null &" || exit 1
# Wait up to 3 hours, riding out SSH failures.
for _ in $(seq 360); do
  sleep 30
  last=$(mac "tail -1 $log 2>/dev/null" 2>/dev/null) || continue
  case $last in "exit "*) break ;; esac
done
mkdir -p "$repo/.cache/mac"
scp -q -o BatchMode=yes "$host:$log" "$repo/.cache/mac/" || exit 1
echo "log: .cache/mac/mac-$step.log ($(tail -1 "$repo/.cache/mac/mac-$step.log"))"
case $(tail -1 "$repo/.cache/mac/mac-$step.log") in "exit 0") exit 0 ;; *) exit 1 ;; esac
