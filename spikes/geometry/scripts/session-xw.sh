#!/usr/bin/env bash
# Start a nested compositor through scripts/nested/session.sh, but with a
# working XWayland. Run inside `nix develop` from anywhere.
#
#   spikes/geometry/scripts/session-xw.sh <compositor> <display-number> <state-dir>
#   source <state-dir>/env          # adds IWR_XWAYLAND_DISPLAY to the harness env
#   scripts/nested/session.sh stop <state-dir>
#
# Why a wrapper (see docs/spikes/S5-wayland-window-geometry.md):
# - In the agent sandbox /tmp/.X11-unix is a read-only mount, so XWayland cannot
#   create its socket and every compositor silently disables X11 support. bwrap
#   gives the session a private tmpfs over /tmp/.X11-unix. Clients outside that
#   mount namespace still connect through the abstract socket @/tmp/.X11-unix/XN
#   (libxcb does; x11rb's pure-Rust transport does not).
# - cosmic-comp and xwayland-satellite look up Xwayland in PATH, and niri looks
#   up xwayland-satellite in PATH; the dev shell has neither.
# - The harness starts kwin_wayland without --xwayland. We run a copy of the
#   current harness with only that flag added, so every isolation step of the
#   harness (private bus, no system bus, scratch XDG dirs) still applies.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
comp=${1:?compositor}; disp=${2:?display number}; state=${3:?state dir}

store_path() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | grep -v -- '-man$' | head -n1; }
PATH="$(store_path xwayland)/bin:$(store_path xwayland-satellite)/bin:$PATH"
export PATH

# Reserve :0. Inside the sandbox the live desktop's /tmp/.X0-lock and abstract
# socket are invisible, so XWayland would otherwise take :0, and any sandboxed
# process using the inherited DISPLAY=:0 would silently reach the test server.
# PID 1 (the sandbox init) is always alive, so the lock is never stale.
if ! { [ -e /tmp/.X0-lock ] && kill -0 "$(tr -cd '0-9' </tmp/.X0-lock)" 2>/dev/null; }; then
  rm -f /tmp/.X0-lock; printf '%10d\n' 1 >/tmp/.X0-lock
fi

mkdir -p "$state"; state=$(cd "$state" && pwd)
if [ "$comp" = kwin ]; then
  # Nested KWin auto-locks after 5 idle minutes, and with no logind the locker
  # shows "The screen locker is broken" over everything. Turn autolock off in
  # the session's scratch config (session.sh keeps an existing cfg dir).
  mkdir -p "$state/cfg"
  printf '[Daemon]\nAutolock=false\nLockOnResume=false\nTimeout=0\n' >"$state/cfg/kscreenlockerrc"
fi
copy=$state.session-xw.sh
sed -e "s|^here=.*|here=$repo/scripts/nested|" \
    -e 's|--socket wayland-kwin |--socket wayland-kwin --xwayland |' \
    "$repo/scripts/nested/session.sh" >"$copy"
if [ "$comp" = kwin ] && ! grep -q -- '--socket wayland-kwin --xwayland' "$copy"; then
  echo "could not add --xwayland to the harness's kwin command; update session-xw.sh" >&2; exit 1
fi
bwrap --dev-bind / / --tmpfs /tmp/.X11-unix -- bash "$copy" start "$comp" "$disp" "$state" >/dev/null

# Find the nested XWayland display number. Never guess: the live desktop owns
# :0, and a wrong DISPLAY would open test windows on it. Each X server (or a
# compositor that starts XWayland lazily) writes /tmp/.X<N>-lock with its PID;
# accept only lock files whose process carries this session's runtime dir.
# shellcheck disable=SC1091
rt=$(source "$state/env" && printf '%s' "$XDG_RUNTIME_DIR")
case "$rt" in */iwr-rt"$disp") ;; *) echo "refusing: session runtime dir '$rt'" >&2; exit 2 ;; esac
xdisp=""
for _ in $(seq 600); do
  for lock in /tmp/.X[0-9]*-lock; do
    [ -e "$lock" ] || continue
    n=${lock#/tmp/.X}; n=${n%-lock}
    [ "$n" = "$disp" ] && continue            # our own Xvfb, not XWayland
    pid=$(tr -cd '0-9' <"$lock" 2>/dev/null || true)
    [ -n "$pid" ] || continue
    # grep -z reads the NUL-separated environ itself. Never `tr | grep -q`
    # under pipefail: grep -q exits at the match, tr dies of SIGPIPE on a
    # dev-shell-sized environment, and the match counts as a failure (this is
    # why sway "started no XWayland" on 2026-12-02: it had, lazily, on :1).
    if grep -qxz "XDG_RUNTIME_DIR=$rt" "/proc/$pid/environ" 2>/dev/null; then
      xdisp=$n; break 2
    fi
  done
  sleep 0.1
done
if [ -z "$xdisp" ] || [ "$xdisp" = 0 ]; then
  echo "could not find this session's XWayland display; see $state/log/compositor.log" >&2
  echo "export IWR_XWAYLAND_DISPLAY=" >>"$state/env"
else
  echo "export IWR_XWAYLAND_DISPLAY=:$xdisp" >>"$state/env"
fi
echo "$comp ready (XWayland ${xdisp:+:$xdisp}); env in $state/env"
