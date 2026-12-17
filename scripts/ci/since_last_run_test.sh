#!/usr/bin/env bash
# Tests scripts/ci/since-last-run.sh against fake run histories.
set -euo pipefail
script=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/since-last-run.sh
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
fail=0
# check <label> <want> <event> <sha> <history json>
check() {
    printf '%s' "$5" > "$tmp/runs.json"
    local got
    got=$(CI_RUNS_JSON=$tmp/runs.json GITHUB_SHA=$4 GITHUB_EVENT_NAME=$3 GITHUB_RUN_ID=99 GITHUB_REPOSITORY=x/y "$script" nightly.yml 2> /dev/null | sed -n 's/^run=//p')
    [ "$got" = "$2" ] || { echo "FAIL $1: run=$got, wanted $2"; fail=1; }
}
ok='{"workflow_runs":[{"id":5,"head_sha":"aaaa1111","conclusion":"success","created_at":"2026-12-10T00:00:00Z"}]}'
check "same commit, last run green" false schedule aaaa1111 "$ok"
check "main moved" true schedule bbbb2222 "$ok"
check "by hand always runs" true workflow_dispatch aaaa1111 "$ok"
check "last run failed: look again" true schedule aaaa1111 '{"workflow_runs":[{"id":5,"head_sha":"aaaa1111","conclusion":"failure","created_at":"2026-12-10T00:00:00Z"}]}'
check "cancelled runs are ignored" false schedule aaaa1111 '{"workflow_runs":[{"id":6,"head_sha":"cccc3333","conclusion":"cancelled","created_at":"2026-12-11T00:00:00Z"},{"id":5,"head_sha":"aaaa1111","conclusion":"success","created_at":"2026-12-10T00:00:00Z"}]}'
check "the newest finished run counts" true schedule aaaa1111 '{"workflow_runs":[{"id":5,"head_sha":"aaaa1111","conclusion":"success","created_at":"2026-12-10T00:00:00Z"},{"id":6,"head_sha":"dddd4444","conclusion":"success","created_at":"2026-12-11T00:00:00Z"}]}'
check "this run is not its own predecessor" false schedule aaaa1111 '{"workflow_runs":[{"id":99,"head_sha":"zzzz","conclusion":"success","created_at":"2026-12-12T00:00:00Z"},{"id":5,"head_sha":"aaaa1111","conclusion":"success","created_at":"2026-12-10T00:00:00Z"}]}'
check "no history" true schedule aaaa1111 '{"workflow_runs":[]}'
check "unreadable history" true schedule aaaa1111 'not json'
if [ "$fail" = 0 ]; then echo "since_last_run_test.sh: passed"; else echo "since_last_run_test.sh: FAILED"; exit 1; fi
