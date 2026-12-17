#!/usr/bin/env bash
# Kept for the Phase 0 docs: same as `scripts/e2e/all.sh overlay [out-dir]`.
exec "$(dirname "$0")/all.sh" overlay "$@"
