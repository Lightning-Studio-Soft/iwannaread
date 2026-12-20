#!/usr/bin/env bash
# The macOS platform runs, driven from Linux (docs/phase4/platform.md): stage
# the binaries a sync built, run desktop.sh on the Mac's desktop through the S6
# runner app, and fetch the results. The session must be unlocked.
#
#   IWR_MAC_HOST=user@host scripts/mac/sync.sh run build -p iwr-capture-probe -p iwr-bus --bins --examples
#   IWR_MAC_HOST=user@host tools/capture-probe/mac/run.sh <out-dir>
#
# Holds the display awake only while the run lasts.
set -uo pipefail
host=${IWR_MAC_HOST:?set IWR_MAC_HOST=user@host (agent-notes/machines.md "Mac test machine")}
out=${1:?usage: run.sh <out-dir>}
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
mac() { ssh -o BatchMode=yes -o ConnectTimeout=20 "$host" "$@"; }
# Absent (an error from plutil) or false is unlocked; only "true" is locked.
state=$(mac 'ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers.0.CGSSessionScreenIsLocked raw -o - - 2>/dev/null')
if [ "$state" = true ]; then
  echo "the Mac is locked"
  exit 4
fi
# Outside current/, which the next sync replaces.
mac 'set -e; cd ~/iwannaread-phase0; mkdir -p platform-run/bin; rm -rf platform-run/out
  cp current/target/debug/iwr-capture-probe current/target/debug/examples/mac_platform_probe platform-run/bin/
  cat >platform-run/desktop.sh' <"$here/desktop.sh" || exit 1
mac 'cd ~/iwannaread-phase0 && D=$PWD/platform-run && mkdir -p "$D/out" &&
  { open -W -n -g -a "$PWD/spikes/appkit-overlay/build/IWR S6 Runner.app" --stdout "$D/out/runner.out" --stderr "$D/out/runner.err" \
    --args run "$D/desktop.sh" "$D/bin" "$D/out" & } && P=$! && { caffeinate -d -i -w $P & } && wait $P; cat "$D/out/status"'
mac 'cd ~/iwannaread-phase0/platform-run/out && COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -cf - .' | tar -xf - -C "$out"
cat "$out/results.jsonl" 2>/dev/null
