#!/usr/bin/env bash
# Prove that an isolated GNOME session never talks to the real login session:
# for every process started by session.sh (marked IWR_GNOME_SESSION=<rt>), list
# the Unix sockets it is connected to, resolved to the listening path, plus the
# D-Bus and session variables in its environment. Exits 1 if any process is
# connected to a socket outside the session's runtime dir (other than the
# XWayland/Wayland sockets it owns itself), or names a login session.
#   scripts/gnome/audit.sh <state-dir>
set -euo pipefail
state=${1:?state dir}
rt=$(cat "$state/rt")
fail=0
# Map socket inode -> listening path, and inode -> peer inode, from ss.
ssout=$(ss -xpa 2>/dev/null)
for e in /proc/[0-9]*/environ; do
  p=${e#/proc/}; p=${p%/environ}
  # Read the environment into a variable first: `tr | grep -q` under pipefail
  # fails at random (grep exits early, tr gets SIGPIPE) and skips processes.
  env_of=$(tr "\0" "\n" 2>/dev/null <"$e") || continue
  grep -qxE "(IWR_GNOME_SESSION|XDG_RUNTIME_DIR)=$rt" <<<"$env_of" || continue
  comm=$(cat "/proc/$p/comm" 2>/dev/null || echo '?')
  envs=$({ grep -E '^(DBUS_SESSION_BUS_ADDRESS|DBUS_SYSTEM_BUS_ADDRESS|XDG_SESSION_ID|XDG_SEAT)=' <<<"$env_of" || true; } | tr "\n" " ")
  echo "pid $p ($comm): $envs"
  if grep -qE "^(XDG_SESSION_ID|XDG_SEAT)=" <<<"$env_of"; then
    echo "  FAIL: names a login session"; fail=1
  fi
  conns=$(for inode in $(ls -l "/proc/$p/fd" 2>/dev/null | grep -o 'socket:\[[0-9]*\]' | grep -o '[0-9]*'); do
    # Our end of the connection: "u_str ESTAB 0 0 <local> <inode> <peer-addr> <peer-inode>".
    peer=$(awk -v i="$inode" '$6 == i {print $8}' <<<"$ssout" | head -n1)
    [ -n "$peer" ] && [ "$peer" != 0 ] || continue
    path=$(awk -v i="$peer" '$6 == i {print $5}' <<<"$ssout" | head -n1)
    [ -n "$path" ] && [ "$path" != "*" ] || continue
    case "$path" in
    "$rt"/* | @/tmp/.X11-unix/X* | /tmp/.X11-unix/X*) echo "  ok   -> $path" ;;
    *) echo "  FAIL -> $path" ;;
    esac
  done | sort | uniq -c)
  [ -n "$conns" ] && echo "$conns"
  if grep -q FAIL <<<"$conns"; then fail=1; fi
done
echo "audit: $( ((fail)) && echo FAIL || echo PASS)"
exit $fail
