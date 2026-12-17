#!/usr/bin/env bash
# Decode the raw input log written by fake-game.sh into one event per line.
#   scripts/decode-game-log.sh <log-file>
set -eu
LC_ALL=C sed -E \
  -e 's/\x1b\[<([0-9]+);([0-9]+);([0-9]+)M/\nbutton-press button=\1 col=\2 row=\3\n/g' \
  -e 's/\x1b\[<([0-9]+);([0-9]+);([0-9]+)m/\nbutton-release button=\1 col=\2 row=\3\n/g' \
  -e 's/\x1b\[I/\nfocus-in\n/g' \
  -e 's/\x1b\[O/\nfocus-out\n/g' "${1:?log}" |
  LC_ALL=C sed -E '/^$/d; /^(button-|focus-)/!s/^/keys: /'
