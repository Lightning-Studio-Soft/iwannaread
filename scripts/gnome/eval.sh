#!/usr/bin/env bash
# Evaluate JavaScript inside an isolated GNOME Shell started by session.sh.
#   scripts/gnome/eval.sh <state-dir> '<js expression>'
# Prints the JSON-encoded result. Exits 1 if the expression threw.
set -euo pipefail
state=${1:?state dir}; code=${2:?js}
# shellcheck disable=SC1091
source "$state/env"
out=$(gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
  --method org.gnome.Shell.Eval "$code")
# gdbus prints (true, '<json>') or (false, '<error>').
body=${out#*, }; body=${body%)}
body=${body#\'}; body=${body%\'}
body=${body#\"}; body=${body%\"}
printf '%s\n' "$body"
[[ $out == "(true,"* ]]
