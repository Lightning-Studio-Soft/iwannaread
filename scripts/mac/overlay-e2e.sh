#!/usr/bin/env bash
# The overlay e2e on the Mac test machine (docs/phase4/appkit-backend.md), run
# from the repo root on Linux. It opens test windows and captures them, so it
# needs a Mac where that is allowed (agent-notes/machines.md "Mac test
# machine"), an unlocked session, and the S6 runner app with its two grants
# (spikes/appkit-overlay: `bash scripts/mac.sh preflight` there).
#
#   IWR_MAC_HOST=user@host scripts/mac/sync.sh run build --release -p iwannaread
#   IWR_MAC_HOST=user@host scripts/mac/overlay-e2e.sh <name>
#
# The scenario (scripts/mac/overlay-e2e-scenario.sh) runs inside the runner
# app, started through LaunchServices so its grants apply. The run's files
# come back to .cache/mac/overlay-e2e/<name>/ (results.jsonl, summary.json,
# run.log, the overlay's logs, the screenshots). The scenario replaces display
# UUIDs and the home folder in the text before it ends; this script greys out
# everything in the screenshots that is not a test window. Read every PNG
# before copying any into docs/verification/.
set -uo pipefail
host=${IWR_MAC_HOST:?set IWR_MAC_HOST=user@host (agent-notes/machines.md "Mac test machine")}
name=${1:?usage: overlay-e2e.sh <name>}
repo=$(cd "$(dirname "$0")/../.." && pwd)
dir=iwannaread-phase0/current
build=iwannaread-phase0/spikes/appkit-overlay/build
mac() { ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30 "$host" "$@"; }
# The key is there only while the session is locked: no key means unlocked, but
# only when ioreg did list a console user. Anything else (ioreg or plutil
# failing, nobody logged in, SSH down) is "unknown" or empty, never unlocked.
# shellcheck disable=SC2016 # expands on the Mac
locked=$(mac 'p=$(ioreg -n Root -d1 -a) && printf %s "$p" | plutil -extract IOConsoleUsers.0 xml1 -o - - >/dev/null 2>&1 || { echo unknown; exit; }
  printf %s "$p" | plutil -extract IOConsoleUsers.0.CGSSessionScreenIsLocked raw -o - - 2>/dev/null | grep -x true || echo false' 2>/dev/null)
if [ "$locked" != false ]; then
  echo "the Mac's session is locked (or unknown: '$locked'): not starting"
  exit 4
fi
mac "test -x $dir/target/release/iwannaread" || { echo "build first: scripts/mac/sync.sh run build --release -p iwannaread"; exit 1; }
mac "test -d \"$build/IWR S6 Runner.app\"" || { echo "no S6 runner app on the Mac (spikes/appkit-overlay/scripts/build.sh)"; exit 1; }
out=$dir/.cache/overlay-e2e/$name
mac "rm -rf $out && mkdir -p $out && cd ~ || exit 1; open -W -n -g -a \"\$HOME/$build/IWR S6 Runner.app\" \
  --stdout \"\$HOME/$out/runner.out\" --stderr \"\$HOME/$out/runner.err\" \
  --args run \"\$HOME/$dir/scripts/mac/overlay-e2e-scenario.sh\" \"\$HOME/$out\" \"\$HOME/$dir\" \"\$HOME/$build\" & run=\$!; \
  caffeinate -d -i -w \$run & wait \$run; \
  echo status: \$(cat $out/status)" || exit 1
dst=$repo/.cache/mac/overlay-e2e/$name
rm -rf "$dst"
mkdir -p "$dst"
# frontmost-initial.json names the person's own app: it stays on the Mac.
mac "cd $out && COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -cf - --exclude 'frontmost-*' --exclude ctl-target --exclude '*.sock' ." |
  tar -xf - -C "$dst" || exit 1
# runner.out and runner.err are written by `open` until the runner exits, after
# the scenario's own redaction: replace the Mac's home folder and any UUID here.
for f in "$dst/runner.out" "$dst/runner.err"; do
  [[ -f $f ]] && sed -i -E 's#/Users/[^/[:space:]"]+#~#g; s/[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/uuid/g' "$f"
done
# Grey out what is not the test's own windows (shots.tsv: name, kind, rect
# in points): the rounded corners of the game's window and of the sheet,
# where the desktop shows, and the strip above a full-screen game (the menu
# bar and the notch). Pixel checks ran on the Mac before this.
magick() { if type -P magick >/dev/null; then command magick "$@"; else nix shell nixpkgs#imagemagick -c magick "$@"; fi; }
jq() { if type -P jq >/dev/null; then command jq "$@"; else nix shell nixpkgs#jq -c jq "$@"; fi; }
grey='rgb(128,128,128)'
while IFS=$'\t' read -r shot kind rect; do
  f=$dst/$shot.png
  [ -f "$f" ] || continue
  read -r iw ih < <(magick identify -format '%w %h' "$f")
  rw=${rect#*,*,}; rw=${rw%,*}
  case $kind in display) k=$((iw / 1512 > 0 ? iw / 1512 : 1)) ;; *) k=$((iw / rw)) ;; esac
  [ "$k" -ge 1 ] || k=1
  case $kind in
    window) c=$((28 * k)) ;;
    sheet) c=$((16 * k)) ;;
    display) c=0 ;;
  esac
  if [ "$c" -gt 0 ]; then
    magick "$f" -fill "$grey" \
      -draw "rectangle 0,0 $((c - 1)),$((c - 1))" -draw "rectangle $((iw - c)),0 $((iw - 1)),$((c - 1))" \
      -draw "rectangle 0,$((ih - c)) $((c - 1)),$((ih - 1))" -draw "rectangle $((iw - c)),$((ih - c)) $((iw - 1)),$((ih - 1))" "$f"
  else
    magick "$f" -fill "$grey" -draw "rectangle 0,0 $((iw - 1)),$((40 * iw / 1512))" "$f"
  fi
  echo "greyed $shot ($kind)"
done <"$dst/shots.tsv"
echo "evidence: .cache/mac/overlay-e2e/$name"
jq -c . "$dst/summary.json" 2>/dev/null || echo "no summary.json: read $dst/run.log"
jq -e '.failed | length == 0' "$dst/summary.json" >/dev/null 2>&1
