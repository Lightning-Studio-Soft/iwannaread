#!/usr/bin/env bash
# Whether a scheduled workflow has anything to do: it has when it is not a scheduled run (by hand),
# when the commit differs from the one the last finished scheduled run checked, when that run
# failed (a failure is looked at again), or when the history cannot be read. Prints run=true|false.
#
#   GH_TOKEN=… GITHUB_REPOSITORY=… GITHUB_EVENT_NAME=schedule GITHUB_SHA=… GITHUB_RUN_ID=… \
#     scripts/ci/since-last-run.sh nightly.yml
#
# CI_RUNS_JSON (a file holding the API's answer) replaces the request, for scripts/ci/since_last_run_test.sh.
set -euo pipefail

workflow=${1:?usage: since-last-run.sh <workflow file>}
sha=${GITHUB_SHA:?}
event=${GITHUB_EVENT_NAME:-schedule}
self=${GITHUB_RUN_ID:-0}

say() { echo "$1" >&2; echo "run=$2"; exit 0; }

[ "$event" = schedule ] || say "a $event run always runs" true

if [ -n "${CI_RUNS_JSON:-}" ]; then
    runs=$(cat "$CI_RUNS_JSON")
else
    runs=$(gh api "repos/${GITHUB_REPOSITORY:?}/actions/workflows/$workflow/runs?event=schedule&status=completed&per_page=10" 2> /dev/null) \
        || say "the run history could not be read, so it runs" true
fi

last=$(jq -c --argjson self "$self" \
    '[.workflow_runs[]? | select(.id != $self and (.conclusion == "success" or .conclusion == "failure"))] | sort_by(.created_at) | last // empty' \
    <<< "$runs" 2> /dev/null) || say "the run history could not be parsed, so it runs" true
[ -n "$last" ] || say "no earlier scheduled run, so it runs" true

last_sha=$(jq -r '.head_sha' <<< "$last")
last_result=$(jq -r '.conclusion' <<< "$last")
[ "$last_result" = success ] || say "the last scheduled run ended in $last_result, so it runs again" true
[ "$last_sha" != "$sha" ] || say "${sha:0:8} was already checked by the last scheduled run" false
say "main moved from ${last_sha:0:8} to ${sha:0:8} since the last scheduled run" true
