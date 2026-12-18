# Where the test harness makes runtime dirs (XDG_RUNTIME_DIR of an isolated
# session). Source it: it is the one definition every script uses.
#
#   IWR_RT_BASE            base directory, default /tmp/iwr-<uid>
#   rt=$(iwr_rt_dir <N>)   prints $IWR_RT_BASE/iwr-rt<N> and makes the base
#                          (mode 0700, yours) if it is missing; <N> is a
#                          display number or a name such as "collect"
#   iwr_rt_base            makes the base and prints it (for scratch dirs)
#
# Keep the base short: Unix socket paths are limited to 108 bytes. Keep the
# `iwr-rt` prefix: the guards (the scripts, crates/bus/examples/support/guard.rs,
# crates/store/tests/keyring_isolated.rs, tools/capture-probe) refuse to run
# outside a path containing `/iwr-rt`, which keeps them off the live session
# (/run/user/<uid>). See agent-notes/testing.md "Parallel jobs".
# shellcheck shell=bash

: "${IWR_RT_BASE:=/tmp/iwr-$(id -u)}"
export IWR_RT_BASE

iwr_rt_base() {
  if [ ! -d "$IWR_RT_BASE" ]; then
    mkdir -p "$(dirname "$IWR_RT_BASE")" && mkdir -m 700 "$IWR_RT_BASE" 2>/dev/null
  fi
  # /tmp is shared: a base somebody else made first is not ours to use.
  if [ ! -d "$IWR_RT_BASE" ] || [ ! -O "$IWR_RT_BASE" ]; then
    echo "runtime base $IWR_RT_BASE is missing or not yours (set IWR_RT_BASE)" >&2
    return 1
  fi
  # A base that already existed keeps no wider access than one made here.
  chmod 700 "$IWR_RT_BASE" || return 1
  printf '%s\n' "$IWR_RT_BASE"
}

iwr_rt_dir() {
  iwr_rt_base >/dev/null || return 1
  printf '%s/iwr-rt%s\n' "$IWR_RT_BASE" "${1:?runtime dir number}"
}
