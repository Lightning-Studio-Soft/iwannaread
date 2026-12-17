#!/usr/bin/env bash
# Tests scripts/ci/gate.sh with fake `needs` objects.
set -euo pipefail
gate=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/gate.sh
fail=0
check() { # <label> <want: 0|1> <needs json>
    local rc=0
    NEEDS=$3 "$gate" > /dev/null 2>&1 || rc=$?
    if [ "$rc" != "$2" ]; then echo "FAIL $1: exit $rc, wanted $2"; fail=1; fi
}
check "all passed" 0 '{"changes":{"result":"success"},"linux":{"result":"success"},"native":{"result":"success"}}'
check "some skipped on purpose" 0 '{"changes":{"result":"success"},"linux":{"result":"success"},"native":{"result":"skipped"},"quality":{"result":"skipped"}}'
check "only skipped besides changes" 0 '{"changes":{"result":"success"},"linux":{"result":"skipped"}}'
check "one failed" 1 '{"changes":{"result":"success"},"linux":{"result":"failure"},"native":{"result":"skipped"}}'
check "one cancelled" 1 '{"changes":{"result":"success"},"linux":{"result":"cancelled"}}'
check "the classifier failed" 1 '{"changes":{"result":"failure"},"linux":{"result":"skipped"}}'
check "the classifier was skipped" 1 '{"changes":{"result":"skipped"},"linux":{"result":"skipped"}}'
check "the classifier is missing" 1 '{"linux":{"result":"success"}}'
check "no results" 1 '{}'
check "empty" 1 ''
check "not json" 1 'oops'
if [ "$fail" = 0 ]; then echo "gate_test.sh: passed"; else echo "gate_test.sh: FAILED"; exit 1; fi
