#!/usr/bin/env bash
# Run iwr-store's Secret Service tests against a scratch gnome-keyring on a
# private session bus. Nothing here may touch the user's real session bus or
# keyring:
#   - a private dbus-daemon (scripts/nested/dbus-session.conf), no system bus;
#   - HOME, XDG_{CONFIG,DATA,CACHE}_HOME and XDG_RUNTIME_DIR in scratch dirs;
#   - DISPLAY and WAYLAND_DISPLAY unset, so no prompt can open anywhere;
#   - gnome-keyring-daemon under bwrap with /run/systemd/journal hidden, so its
#     syslog() calls never reach the host journal;
#   - the test binary refuses to run unless the bus is the private one.
#
# Usage (repo root):  nix develop -c scripts/secrets/isolated-keyring.sh [N] [log]
#   N    number for the scratch dirs (iwr-rt<N>); default 170
#   log  where to write the transcript; default stdout
set -euo pipefail

N=${1:-170}
LOG=${2:-/dev/stdout}
ROOT=$(git rev-parse --show-toplevel)
# shellcheck source=/dev/null
source "$ROOT/scripts/rt.sh"
BASE=$(iwr_rt_base) || exit 1
RT=$(iwr_rt_dir "$N") || exit 1
STATE=$BASE/iwr-keyring$N
REAL_HOME=$HOME
# The untouched environment, for the read-only host checks at the end.
mapfile -d "" REAL_ENV < <(env -0)
real_env() { env -i "${REAL_ENV[@]}" "$@"; }

# gnome-keyring and secret-tool: from PATH if the flake provides them, else
# from the flake's pinned nixpkgs.
need() { # binary attr
  if command -v "$1" >/dev/null; then command -v "$1"; return; fi
  local out
  out=$(nix build --builders "" --inputs-from "$ROOT" --no-link --print-out-paths "nixpkgs#$2")
  echo "$out/bin/$1"
}
GKD=$(need gnome-keyring-daemon gnome-keyring)
SECRET_TOOL=$(need secret-tool libsecret)

# Build the test binary with the normal environment, then run it directly
# inside the isolated one (cargo needs nothing from the scratch HOME).
BIN=$(cd "$ROOT" && cargo test -p iwr-store --test keyring_isolated --no-run 2>&1 |
  sed -n 's/.*Executable tests\/keyring_isolated.rs (\(.*\))/\1/p')
BIN=$ROOT/$BIN
[[ -x $BIN ]] || { echo "test binary not found" >&2; exit 1; }

if [[ -e $RT || -e $STATE ]]; then
  echo "$RT or $STATE exists; is another run using N=$N?" >&2
  exit 1
fi
mkdir -p "$RT" "$STATE"/{home,config,data,cache}
chmod 700 "$RT"

GKD_PID="" DBUS_PID=""
cleanup() {
  [[ -n $GKD_PID ]] && kill "$GKD_PID" 2>/dev/null || true
  [[ -n $DBUS_PID ]] && kill "$DBUS_PID" 2>/dev/null || true
  rm -rf "$RT" "$STATE"
}
trap cleanup EXIT

if [[ $LOG != /dev/stdout ]]; then exec > >(tee "$LOG") 2>&1; fi

real_keyrings=$REAL_HOME/.local/share/keyrings
snapshot_real() { # mtimes and sizes only; never opens the files
  if [[ -d $real_keyrings ]]; then
    find "$real_keyrings" -maxdepth 1 -printf '%p %s %TY-%Tm-%Td %TT\n' | sort
  else
    echo "(no $real_keyrings)"
  fi
}
real_before=$(snapshot_real)
started=$(date +%s)

echo "== isolated Secret Service test, $(date -Is)"
echo "host: $(uname -srm); loadavg: $(cat /proc/loadavg)"
echo "gnome-keyring-daemon: $GKD ($("$GKD" --version | head -1))"
echo "secret-tool: $SECRET_TOOL"
echo "dbus-daemon: $(dbus-daemon --version | head -1)"
echo "test binary: ${BIN#"$ROOT"/}"

# --- the isolated environment -------------------------------------------
unset DISPLAY WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR \
  GNOME_KEYRING_CONTROL SSH_AUTH_SOCK DBUS_SESSION_BUS_ADDRESS
export HOME=$STATE/home XDG_CONFIG_HOME=$STATE/config XDG_DATA_HOME=$STATE/data \
  XDG_CACHE_HOME=$STATE/cache XDG_RUNTIME_DIR=$RT
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
export GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1

dbus_out=$(dbus-daemon --config-file="$ROOT/scripts/nested/dbus-session.conf" --fork --print-address=1 --print-pid=1)
DBUS_SESSION_BUS_ADDRESS=$(sed -n 1p <<<"$dbus_out")
DBUS_PID=$(sed -n 2p <<<"$dbus_out")
export DBUS_SESSION_BUS_ADDRESS
export IWR_KEYRING_ISOLATED=1 IWR_KEYRING_PRIVATE_BUS=$DBUS_SESSION_BUS_ADDRESS
echo "private session bus: $DBUS_SESSION_BUS_ADDRESS (dbus-daemon pid $DBUS_PID)"
echo "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR XDG_DATA_HOME=$XDG_DATA_HOME"

has_owner() {
  dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus \
    org.freedesktop.DBus.NameHasOwner "string:$1" 2>/dev/null | grep -q 'boolean true'
}

# A scratch keyring password; --unlock creates and unlocks the "login"
# collection with it.
password=$(head -c 18 /dev/urandom | base64)
printf '%s' "$password" |
  bwrap --dev-bind / / --tmpfs /run/systemd/journal --die-with-parent -- \
    "$GKD" --foreground --components=secrets --unlock \
    --control-directory="$RT/keyring" >"$STATE/gkd.log" 2>&1 &
GKD_PID=$!
for _ in $(seq 100); do has_owner org.freedesktop.secrets && break; sleep 0.1; done
has_owner org.freedesktop.secrets || { echo "gnome-keyring never took org.freedesktop.secrets"; cat "$STATE/gkd.log"; exit 1; }
echo "gnome-keyring-daemon running under bwrap (pid $GKD_PID), owns org.freedesktop.secrets on the private bus"

alias_path=$(dbus-send --session --print-reply --dest=org.freedesktop.secrets /org/freedesktop/secrets \
  org.freedesktop.Secret.Service.ReadAlias string:default | sed -n 's/.*object path "\(.*\)"/\1/p')
echo "default collection alias: $alias_path"
if [[ $alias_path == "/" ]]; then
  dbus-send --session --print-reply --dest=org.freedesktop.secrets /org/freedesktop/secrets \
    org.freedesktop.Secret.Service.SetAlias string:default objpath:/org/freedesktop/secrets/collection/login >/dev/null
  echo "set default alias -> /org/freedesktop/secrets/collection/login"
fi

export IWR_KEYRING_PROBE_VALUE="iwr-probe-$N-$(head -c 6 /dev/urandom | od -An -tx1 | tr -d ' \n')"
run() { "$BIN" --ignored --exact "$1" --nocapture --test-threads=1 2>&1 | grep -v '^$'; }

echo
echo "== 1. round trip through iwr_store::SecretStore"
run isolated_round_trip

echo
echo "== 2. an independent client (secret-tool) sees the item iwr-store wrote"
got=$("$SECRET_TOOL" lookup service iwannaread username anthropic)
if [[ $got == "$IWR_KEYRING_PROBE_VALUE" ]]; then echo "secret-tool lookup anthropic: matches the probe value"; else echo "MISMATCH: $got"; exit 1; fi
"$SECRET_TOOL" search --all service iwannaread 2>&1 | grep -E '^\[|^label|^attribute'

echo
echo "== 3. iwr-store reads an item secret-tool wrote"
printf '%s' "$IWR_KEYRING_PROBE_VALUE" |
  "$SECRET_TOOL" store --label='iwannaread API key (deepl)' service iwannaread username deepl
run isolated_reads_secret_tool_item

echo
echo "== 4. the scratch keyring file holds both items, encrypted"
ls -l "$XDG_DATA_HOME/keyrings/"
if grep -rqa "$IWR_KEYRING_PROBE_VALUE" "$XDG_DATA_HOME/keyrings/"; then echo "probe value found in plaintext!"; exit 1; fi
echo "the probe value is stored twice (anthropic, deepl) and appears nowhere in plaintext under $XDG_DATA_HOME/keyrings"

echo
echo "== 5. cleanup through iwr-store"
run isolated_cleanup
left=$("$SECRET_TOOL" search --all service iwannaread 2>&1 | grep -c '^\[' || true)
echo "secret-tool search after cleanup: $left items"
[[ $left == 0 ]] || exit 1

echo
echo "== 6. no Secret Service: a clean error"
kill "$GKD_PID"; wait "$GKD_PID" 2>/dev/null || true; GKD_PID=""
for _ in $(seq 50); do has_owner org.freedesktop.secrets || break; sleep 0.1; done
run isolated_no_secret_service

echo
echo "== 7. host untouched"
real_after=$(snapshot_real)
if [[ $real_before == "$real_after" ]]; then
  echo "real keyring directory unchanged (names, sizes, mtimes):"
  echo "$real_before" | sed "s|$REAL_HOME|~|"
else
  echo "REAL KEYRING DIRECTORY CHANGED during the run (by this run or another process):"
  diff <(echo "$real_before") <(echo "$real_after") || true
fi
# A read-only look at the host journal, from the original environment.
for scope in --user --system; do
  if entries=$(real_env journalctl "$scope" --since "@$((started - 300))" -o verbose 2>/dev/null); then
    total=$(grep -c '^[A-Z][a-z][a-z] ' <<<"$entries" || true)
    hits=$(grep -c -E 'gnome-keyring|iwr-keyring|iwr-rt' <<<"$entries" || true)
    echo "journal $scope from 5 min before the start: readable, $total entries from all processes, $hits mention gnome-keyring or this run"
  else
    echo "journal $scope: not readable by this user (not checked)"
  fi
done
echo "gnome-keyring's own output (stderr; syslog was hidden by bwrap):"
sed 's/^/  | /' "$STATE/gkd.log"
echo
echo "== PASS: all isolated keyring checks"
