#!/usr/bin/env bash
# `iwannaread run` end to end on the Mac test machine (docs/phase4/app-macos.md),
# run from the repo root on Linux. It opens test windows, captures them and
# injects clicks and keys into them, so it needs a Mac where that is allowed
# (agent-notes/machines.md "Mac test machine"), an unlocked session, and the S6
# runner app with its grants. Commit first; then
#
#   IWR_MAC_HOST=user@host scripts/mac/sync.sh run build --release -p iwannaread -p iwr-minigames -p iwr-bus --bins --examples
#   IWR_MAC_HOST=user@host scripts/mac/run-e2e.sh <name> [main,finder,fresh]
#
# The scenario (scripts/mac/run-e2e-scenario.sh) runs inside the runner app. The
# files come back to .cache/mac/run-e2e/<name>/: results.jsonl, summary.json,
# run.log, the app's and the game's logs, latency.txt, the screenshots. This
# script greys out what is not a test window. Read every PNG before copying any
# into docs/verification/.
set -uo pipefail
host=${IWR_MAC_HOST:?set IWR_MAC_HOST=user@host (agent-notes/machines.md "Mac test machine")}
name=${1:?usage: run-e2e.sh <name> [parts]}
parts=${2:-main,finder,fresh}
repo=$(cd "$(dirname "$0")/../.." && pwd)
dir=iwannaread-phase0/current
runner="iwannaread-phase0/spikes/appkit-overlay/build/IWR S6 Runner.app"
mac() { ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=30 "$host" "$@"; }
# No key means unlocked, but only when ioreg did list a console user; anything
# else (a tool failing, nobody logged in, SSH down) is never "unlocked".
# shellcheck disable=SC2016 # expands on the Mac
locked=$(mac 'p=$(ioreg -n Root -d1 -a) && printf %s "$p" | plutil -extract IOConsoleUsers.0 xml1 -o - - >/dev/null 2>&1 || { echo unknown; exit; }
  printf %s "$p" | plutil -extract IOConsoleUsers.0.CGSSessionScreenIsLocked raw -o - - 2>/dev/null | grep -x true || echo false' 2>/dev/null)
if [ "$locked" != false ]; then
  echo "the Mac's session is locked (or unknown: '$locked'): not starting"
  exit 4
fi
mac "test -x $dir/target/release/iwannaread && test -x $dir/target/release/iwr-novel" || { echo "build first (the head of this script)"; exit 1; }
out=$dir/.cache/run-e2e/$name
mac "rm -rf $out && mkdir -p $out && cd ~ || exit 1; open -W -n -g -a \"\$HOME/$runner\" \
  --stdout \"\$HOME/$out/runner.out\" --stderr \"\$HOME/$out/runner.err\" \
  --args run \"\$HOME/$dir/scripts/mac/run-e2e-scenario.sh\" \"\$HOME/$out\" \"\$HOME/$dir\" $parts & run=\$!; \
  caffeinate -d -i -w \$run & wait \$run; echo status: \$(cat $out/status)" || exit 1
dst=$repo/.cache/mac/run-e2e/$name
rm -rf "$dst"
mkdir -p "$dst"
mac "cd $out && COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -cf - --exclude '*.sock' --exclude 'tm.sqlite*' ." | tar -xf - -C "$dst" || exit 1
for f in "$dst/runner.out" "$dst/runner.err" "$dst/run.log"; do
  [ -f "$f" ] && sed -i -E 's#/Users/[^/[:space:]"]+#~#g; s/[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/uuid/g' "$f"
done
magick() { if type -P magick >/dev/null; then command magick "$@"; else nix shell --builders '' nixpkgs#imagemagick -c magick "$@"; fi; }
jq() { if type -P jq >/dev/null; then command jq "$@"; else nix shell --builders '' nixpkgs#jq -c jq "$@"; fi; }
# Grey out the corners, where the desktop shows, and what an Open panel can
# show of a person's folders (shots.tsv: name, kind, rect in points).
while IFS=$'\t' read -r shot kind rect; do
  f=$dst/$shot.png
  [ -f "$f" ] || continue
  read -r iw ih < <(magick identify -format '%w %h' "$f")
  rw=${rect#*,*,}; rw=${rw%,*}
  k=$((iw / rw)); [ "$k" -ge 1 ] || k=1
  case $kind in window) c=$((28 * k)) ;; panel) c=$((30 * k)) ;; sheet) c=$((16 * k)) ;; *) continue ;; esac
  draw=()
  for r in "0,0 $((c - 1)),$((c - 1))" "$((iw - c)),0 $((iw - 1)),$((c - 1))" "0,$((ih - c)) $((c - 1)),$((ih - 1))" "$((iw - c)),$((ih - c)) $((iw - 1)),$((ih - 1))"; do draw+=(-draw "rectangle $r"); done
  [ "$kind" = panel ] && draw+=(-draw "rectangle 0,0 $((iw * 48 / 100)),$((ih - 1))")
  magick "$f" -fill 'rgb(128,128,128)' "${draw[@]}" "$f"
  echo "greyed $shot ($kind)"
done < <(cat "$dst/shots.tsv" 2>/dev/null)
# Latency: from the game having typed out a line (text_complete) to the overlay
# presenting after it (overlay_presented): both on the Mac's uptime clock.
# Only lines the app was free to read: one whose next line or pause came first
# is left out.
if [ -f "$dst/events.jsonl" ] && [ -f "$dst/pipeline.jsonl" ]; then
  # shellcheck disable=SC2016
  jq -n -r --slurpfile g "$dst/game.jsonl" --slurpfile ev "$dst/events.jsonl" '
    [$ev[] | select(.stage == "overlay_presented") | .t_ns] as $p
    | [$g[] | select(.event == "text_complete" and .kind == "dialogue") | .mono_ns] as $l
    | [range($l | length) | . as $i | $l[$i] as $t | ([$p[] | select(. > $t)] | min) as $q
       | select($q != null and ($l[$i + 1] == null or $q < $l[$i + 1])) | ($q - $t) / 1e6 | floor] as $ms
    | "line typed out to overlay_presented, ms: \($ms)\nlines \($ms | length), median \($ms | sort | .[length / 2 | floor])"' | tee "$dst/latency.txt"
  grep -h 'load at' "$dst/run.log" | sed 's/^.*INFO //' | tee -a "$dst/latency.txt"
fi
echo "evidence: .cache/mac/run-e2e/$name"
jq -c . "$dst/summary.json" 2>/dev/null || echo "no summary.json: read $dst/run.log"
jq -e '.checks > 0 and (.failed | length == 0)' "$dst/summary.json" >/dev/null 2>&1
