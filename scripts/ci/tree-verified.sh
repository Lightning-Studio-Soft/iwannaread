#!/usr/bin/env bash
# Whether a push to a protected branch holds a tree the merge queue already checked in full:
# the queue builds the merge result and runs everything on it, and a squash or merge of that
# entry lands the very same tree, so running everything again would spend the same minutes
# for the same answer. Prints verified=true|false and, when true, the run that did it.
# Any doubt (no checkout, no history, an API error) is false: the push runs everything.
#
#   GH_TOKEN=… GITHUB_REPOSITORY=… scripts/ci/tree-verified.sh [<commit>]    (default HEAD)
#
# CI_RUNS_JSON (a file holding the merge-queue runs, as the API returns them) and CI_TREES (a file
# of `<commit> <tree>` lines) replace the requests, for scripts/ci/tree_verified_test.sh.
set -euo pipefail

say() { echo "$1" >&2; echo "verified=$2"; [ -n "${3:-}" ] && echo "verified_run=$3"; exit 0; }

commit=${1:-HEAD}
tree=$(git rev-parse "$commit^{tree}" 2> /dev/null) || say "no checkout to read the tree from, so everything runs" false

if [ -n "${CI_RUNS_JSON:-}" ]; then
    runs=$(cat "$CI_RUNS_JSON")
else
    runs=$(gh api "repos/${GITHUB_REPOSITORY:?}/actions/workflows/ci.yml/runs?event=merge_group&status=success&per_page=30" 2> /dev/null) \
        || say "the merge-queue runs could not be read, so everything runs" false
fi

while IFS=$'\t' read -r id sha; do
    [ -n "$id" ] || continue
    if [ -n "${CI_TREES:-}" ]; then
        t=$(awk -v s="$sha" '$1 == s { print $2 }' "$CI_TREES")
    else
        t=$(gh api "repos/${GITHUB_REPOSITORY:?}/git/commits/$sha" --jq .tree.sha 2> /dev/null) || t=""
    fi
    [ "$t" = "$tree" ] && say "tree ${tree:0:8} passed everything in merge-queue run $id" true "$id"
done < <(jq -r '.workflow_runs[]? | select(.conclusion == "success") | [.id, .head_sha] | @tsv' <<< "$runs" 2> /dev/null)

say "no successful merge-queue run holds tree ${tree:0:8}, so everything runs" false
