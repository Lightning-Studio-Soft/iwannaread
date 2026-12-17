#!/usr/bin/env bash
# Tests scripts/ci/tree-verified.sh in a scratch repository with fake merge-queue runs.
set -euo pipefail
script=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/tree-verified.sh
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q . && git config user.email t@example.invalid && git config user.name t
echo a > f && git add f && git commit -qm one
tree=$(git rev-parse 'HEAD^{tree}')
fail=0
check() { # <label> <want> <runs json> <trees file content>
    printf '%s' "$3" > runs.json; printf '%s' "$4" > trees.txt
    local got
    got=$(CI_RUNS_JSON=$tmp/runs.json CI_TREES=$tmp/trees.txt "$script" 2> /dev/null | sed -n 's/^verified=//p')
    [ "$got" = "$2" ] || { echo "FAIL $1: verified=$got, wanted $2"; fail=1; }
}
run() { printf '{"workflow_runs":[{"id":7,"head_sha":"%s","conclusion":"%s"}]}' "$1" "$2"; }
check "the queue ran this tree" true "$(run q1 success)" "q1 $tree"
check "the queue ran another tree" false "$(run q1 success)" "q1 0000000000000000000000000000000000000000"
check "the queue run failed" false "$(run q1 failure)" "q1 $tree"
check "the commit is unknown" false "$(run q1 success)" ""
check "no runs" false '{"workflow_runs":[]}' ""
check "unreadable runs" false 'oops' ""
got=$(cd / && CI_RUNS_JSON=$tmp/runs.json "$script" 2> /dev/null | sed -n 's/^verified=//p')
[ "$got" = false ] || { echo "FAIL no checkout: verified=$got"; fail=1; }
if [ "$fail" = 0 ]; then echo "tree_verified_test.sh: passed"; else echo "tree_verified_test.sh: FAILED"; exit 1; fi
