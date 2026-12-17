#!/usr/bin/env bash
# The required check: green when every job it waits for passed or was skipped on purpose, red when
# any failed or was cancelled, or when `changes` (the classifier) did not finish.
#
#   NEEDS='<toJSON(needs)>' scripts/ci/gate.sh
set -euo pipefail

needs=${NEEDS:-}
if ! jq -e 'type == "object" and length > 0' <<< "$needs" > /dev/null 2>&1; then
    echo "::error::the gate got no job results"
    exit 1
fi
jq -r 'to_entries[] | "\(.key): \(.value.result)"' <<< "$needs"
if ! jq -e '.changes.result == "success"' <<< "$needs" > /dev/null; then
    echo "::error::the classifier (changes) did not succeed, so nothing can be trusted"
    exit 1
fi
if ! jq -e '[.[].result] | all(. == "success" or . == "skipped")' <<< "$needs" > /dev/null; then
    echo "::error::a job failed or was cancelled"
    exit 1
fi
echo "every job passed or had nothing to do"
