#!/bin/bash
# Spike S6 (AppKit) entry point, run on the Mac over SSH:
#   bash scripts/mac.sh preflight          # the runner's TCC grants and the lock state
#   bash scripts/mac.sh request            # show the two permission prompts (the user must be at the Mac)
#   bash scripts/mac.sh run <name>         # the full scenario, evidence in out/<name>
#   DRY=1 bash scripts/mac.sh run <name>   # plumbing only: no clicks, keys or screenshots
#
# The runner is started through LaunchServices (`open`), never directly from
# SSH: that makes the app bundle its own TCC-responsible process, so its grants
# apply to everything the scenario runs. `-g` keeps it in the background.
set -euo pipefail
cd "$(dirname "$0")/.."
APP="$PWD/build/IWR S6 Runner.app"
mkdir -p out
case ${1:-} in
preflight | request)
    rm -f "out/$1.out" "out/$1.err"
    open -W -n -g -a "$APP" --stdout "$PWD/out/$1.out" --stderr "$PWD/out/$1.err" --args "$1"
    cat "out/$1.out" "out/$1.err"
    ;;
run)
    OUT=$PWD/out/${2:?name}
    rm -rf "$OUT"
    mkdir -p "$OUT"
    open -W -n -g -a "$APP" --env "DRY=${DRY:-0}" --stdout "$OUT/runner.out" --stderr "$OUT/runner.err" \
        --args run "$PWD/scripts/run.sh" "$OUT"
    echo "status: $(cat "$OUT/status" 2>/dev/null)"
    jq -c . "$OUT/summary.json" 2>/dev/null || true
    ;;
games)
    OUT=$PWD/out/${2:?name}
    rm -rf "$OUT"
    mkdir -p "$OUT"
    open -W -n -g -a "$APP" --stdout "$OUT/runner.out" --stderr "$OUT/runner.err" \
        --args run "$PWD/scripts/games.sh" "$OUT"
    echo "status: $(cat "$OUT/status" 2>/dev/null)"
    ;;
pack)
    # The evidence of one run as a tar on stdout, for scripts/collect.sh.
    # frontmost-*.json name the user's own app, so they never leave the Mac.
    cd "out/${2:?name}"
    files=()
    for f in *; do
        case $f in frontmost-* | ctl | runner.out | control.png) ;; *) files+=("$f") ;; esac
    done
    COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -cf - "${files[@]}"
    ;;
*)
    echo "usage: $0 preflight|request|run <name>|games <name>|pack <name>" >&2
    exit 2
    ;;
esac
