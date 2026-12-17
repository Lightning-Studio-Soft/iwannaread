#!/usr/bin/env bash
# List processes still running inside an isolated session, found by the
# XDG_RUNTIME_DIR in their environment (pgrep -x truncates names to 15
# characters, and pgrep -f matches the caller's own shell).
#
#   scripts/e2e/leftovers.sh <runtime-dir-prefix>     e.g. /tmp/claude-1000/iwr-rt19
#
# Prints "pid comm" per process and exits 1 if there is any.
set -uo pipefail
prefix=${1:?runtime dir prefix, e.g. /tmp/claude-1000/iwr-rt19}
case "$prefix" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing prefix $prefix" >&2; exit 2 ;; esac
found=0
for env in /proc/[0-9]*/environ; do
  pid=${env#/proc/}; pid=${pid%/environ}
  [ "$pid" = "$$" ] && continue
  if { tr '\0' '\n' <"$env"; } 2>/dev/null | grep -q "^XDG_RUNTIME_DIR=$prefix"; then
    echo "$pid $(cat "/proc/$pid/comm" 2>/dev/null)"
    found=1
  fi
done
exit "$found"
