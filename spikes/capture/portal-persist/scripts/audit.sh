#!/usr/bin/env bash
# Prove that a running test session and its portal stack stay off the live
# session: for every process whose environment has this session's
# XDG_RUNTIME_DIR, list the Unix sockets it is connected to (resolved to the
# listening path) and its D-Bus variables. Exits 1 if any process is connected
# to the live session bus, the system bus, or any other socket
# outside the session (its runtime dir, its private bus under /tmp, X11).
# Connections to the host journal socket are listed as JOURNAL, not FAIL:
# they leak log lines, not control.
# A process that merely inherited the live bus address is a WARN.
#   audit.sh <state-dir>
set -uo pipefail
state=$(cd "${1:?state dir}" && pwd)
rt=$(sed -n 's/^export XDG_RUNTIME_DIR=//p' "$state/env" | head -n1)
bus=$(sed -n "s/^export DBUS_SESSION_BUS_ADDRESS='\{0,1\}unix:path=\([^,']*\).*/\1/p" "$state/env" | head -n1)
[ -n "$rt" ] || { echo "no XDG_RUNTIME_DIR in $state/env" >&2; exit 2; }
fail=0
journal=""
warn=""
ssout=$(ss -xpa 2>/dev/null)
for e in /proc/[0-9]*/environ; do
  p=${e#/proc/}; p=${p%/environ}
  env_of=$(tr "\0" "\n" 2>/dev/null <"$e") || continue
  grep -qx "XDG_RUNTIME_DIR=$rt" <<<"$env_of" || continue
  comm=$(cat "/proc/$p/comm" 2>/dev/null || echo '?')
  envs=$({ grep -E '^(DBUS_SESSION_BUS_ADDRESS|DBUS_SYSTEM_BUS_ADDRESS|XDG_SESSION_ID|XDG_SEAT)=' <<<"$env_of" || true; } | tr "\n" " ")
  echo "pid $p ($comm): $envs"
  conns=$(for inode in $(ls -l "/proc/$p/fd" 2>/dev/null | grep -o 'socket:\[[0-9]*\]' | grep -o '[0-9]*'); do
    peer=$(awk -v i="$inode" '$6 == i {print $8}' <<<"$ssout" | head -n1)
    [ -n "$peer" ] && [ "$peer" != 0 ] || continue
    path=$(awk -v i="$peer" '$6 == i {print $5}' <<<"$ssout" | head -n1)
    [ -n "$path" ] && [ "$path" != "*" ] || continue
    case "$path" in
    "$rt"/* | "$bus" | @/tmp/.X11-unix/X* | /tmp/.X11-unix/X*) echo "  ok   -> $path" ;;
    /run/systemd/journal/*) echo "  JOURNAL -> $path (writes its log to the host user journal)" ;;
    *) echo "  FAIL -> $path" ;;
    esac
  done | sort | uniq -c)
  [ -n "$conns" ] && echo "$conns"
  grep -q FAIL <<<"$conns" && fail=1
  grep -q JOURNAL <<<"$conns" && journal="$journal $comm"
  if grep -qE '^(XDG_SESSION_ID|XDG_SEAT)=' <<<"$env_of"; then echo "  FAIL: names a login session (XDG_SESSION_ID/XDG_SEAT)"; fail=1; fi
  # Inherited but unused (no connection above): e.g. a private dbus-daemon
  # started before the harness exported the private addresses.
  if grep -q '/run/user/' <<<"$envs"; then echo "  WARN: the live bus address is in its environment (no connection to it above)"; warn="$warn $comm"; fi
done
if ((fail)); then verdict="FAIL (see the FAIL lines)"; else verdict="PASS (no connection to the live session bus, system bus or any other outside socket; no login session named)"; fi
echo "audit: $verdict${warn:+; WARN live bus address inherited by:$warn}${journal:+; host journal written by:$journal}"
exit $fail
