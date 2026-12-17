#!/usr/bin/env bash
# For a `*-requests.jsonl` written by the live test, check that every
# translation request is the previous one plus its answer plus one new line
# (same system message, previous messages a strict prefix), and list the
# requests where that does not hold (expected only at scene starts and batch
# drops). Also checks that every authorization header is redacted.
# Usage: crates/translate/scripts/check-append-only.sh docs/verification/phase1/translate/live-openrouter-requests.jsonl
set -euo pipefail
jq=$(nix build --no-link --print-out-paths --inputs-from . nixpkgs#jq.bin)/bin/jq
"$jq" -s -r '
  [ .[] | select(.kind != "prewarm") ] as $r
  | "requests: \($r | length)",
    "authorization redacted on all requests: \([.[] | .headers.authorization == "<redacted>"] | all)",
    ( range(1; $r | length) as $i
      | ($r[$i - 1].body) as $p | ($r[$i].body) as $c
      | ($p.messages | length) as $n
      | if ($c.messages[0] == $p.messages[0]) and ($c.messages[:$n] == $p.messages) and (($c.messages | length) == $n + 2)
        then "gen \($r[$i].generation): append-only"
        else "gen \($r[$i].generation): prefix changed (system same: \($c.messages[0] == $p.messages[0]), messages \($n) -> \($c.messages | length))"
        end )
' "$1"
