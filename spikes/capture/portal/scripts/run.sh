#!/usr/bin/env bash
# End-to-end proof for "portal ScreenCast persistence" in headless sway.
# Run from the repo root:
#
#   nix develop -c spikes/capture/portal/scripts/run.sh [out-dir]
#
# Phases (each with a full private stack: sway, D-Bus, PipeWire, WirePlumber,
# xdg-permission-store, xdg-desktop-portal-wlr, xdg-desktop-portal):
#   A  chooser_type=simple (recording chooser), XDPW_PERSIST_MODE=permanent:
#      A1 no token -> chooser runs once, restore token T1
#      -- stop EVERYTHING (sway + all daemons), keep $XDG_DATA_HOME --
#      A2 with T1 -> no chooser run, stream starts, token T2; one frame grabbed
#      A3 with T2, same stack -> again no chooser run
#   B  chooser_type=none, XDPW_PERSIST_MODE=permanent: B1 no token, restart, B2 with token.
#   C  chooser_type=simple, XDPW_PERSIST_MODE unset: C1 -> no restore token at all.
#   D  chooser_type=simple, window source (foot): D1 -> stream of the window, no token.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../../.." && pwd)
cd "$repo"
out=${1:-docs/verification/phase0/capture/portal}
mkdir -p "$out"; out=$(cd "$out" && pwd)
scripts=spikes/capture/portal/scripts
bin=spikes/capture/portal/target/release/portal-persist
(cd spikes/capture/portal && cargo build --release -q) || exit 1
disp=128
work=$repo/.cache/portal/run
# Resolve GStreamer once: the stream only lives while the portal session is open.
sp() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | head -n1; }
export GST_LAUNCH="$(sp gst_all_1.gstreamer.bin)/bin/gst-launch-1.0"
export GST_PLUGIN_SYSTEM_PATH_1_0="$(sp gst_all_1.gstreamer.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-base.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-good.out)/lib/gstreamer-1.0:$(sp pipewire.out)/lib/gstreamer-1.0"
LSWT="$(sp lswt)/bin/lswt"
rm -rf "$work"; mkdir -p "$work"
summary=$out/summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

stack_start() { # stack_start <state> <chooser> <persist>
  "$scripts/stack.sh" start "$1" "$disp" "$2" "$3" >/dev/null || { note "stack start failed"; exit 1; }
}
stack_stop() { "$scripts/stack.sh" stop "$1" >/dev/null 2>&1; }
chooser_count() { [ -f "$1/log/chooser.log" ] && grep -c 'chooser invoked' "$1/log/chooser.log" || echo 0; }
store_dump() { # store_dump <state> <file>
  (
    source "$1/env"
    echo "# PermissionStore.List(\"screencast\")"
    dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore \
      /org/freedesktop/impl/portal/PermissionStore org.freedesktop.impl.portal.PermissionStore.List string:screencast
    for t in $(dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore \
      /org/freedesktop/impl/portal/PermissionStore org.freedesktop.impl.portal.PermissionStore.List string:screencast |
      grep -oE 'string "[^"]+"' | cut -d'"' -f2); do
      echo "# PermissionStore.Lookup(\"screencast\", \"$t\")"
      dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore \
        /org/freedesktop/impl/portal/PermissionStore org.freedesktop.impl.portal.PermissionStore.Lookup string:screencast "string:$t"
    done
  ) >"$2" 2>&1
}
client() { # client <state> <token-file> <json-out> [extra args]
  local st=$1 tf=$2 js=$3; shift 3
  ( source "$st/env"; timeout 60 "$bin" --token-file "$tf" --app-id io.github.iwannaread.Spike "$@" ) >"$js" 2>"${js%.json}.stderr"
}
keep_logs() { # keep_logs <state> <prefix>
  for f in xdpw frontend chooser; do
    [ -f "$1/log/$f.log" ] && cp "$1/log/$f.log" "$out/$2-$f.log"
  done
}

# ---------------- Phase A: recording chooser, restart between runs ----------------
st=$work/A; tok=$work/A-token.txt
note "== Phase A: chooser_type=simple (recording chooser), XDPW_PERSIST_MODE=permanent"
stack_start "$st" simple permanent
client "$st" "$tok" "$out/A1-start.json" --types monitor
note "A1 (no token): $(cat "$out/A1-start.json")"
note "A1 chooser invocations so far: $(chooser_count "$st")"
store_dump "$st" "$out/A1-permission-store.txt"
keep_logs "$st" A1
stack_stop "$st"
note "A: stopped sway, D-Bus, PipeWire, WirePlumber, permission store, xdpw and frontend; kept $st/data"
pgrep -f "iwr-rt$disp" >/dev/null && note "WARNING: processes from the first stack still alive"
rm -f "$st/log/"*.log   # fresh logs: the chooser log now only shows A2's invocations
stack_start "$st" simple permanent
(
  source "$st/env"
  foot -T iwr-portal-game \
    sh -c 'printf "\n  PORTAL RESTORE TOKEN RUN A2\n\n"; while :; do printf "\r  clock %s " "$(date +%T.%N | cut -c1-11)"; sleep 0.1; done' >/dev/null 2>&1 &
  echo $! >"$work/foot.pid"
)
sleep 1.5
client "$st" "$tok" "$out/A2-start.json" --types monitor --hold 15 &
cpid=$!
sleep 2.5
node=$(jq -r '.streams[0].node_id' "$out/A2-start.json" 2>/dev/null)
( source "$st/env"; pw-dump "$node" ) >"$out/A2-pw-node.json" 2>&1
# pipewiresrc target-object takes the node's object.serial (or node.name), not its id.
serial=$(jq -r '.[0].info.props["object.serial"]' "$out/A2-pw-node.json" 2>/dev/null)
( source "$st/env"; "$scripts/grab-frame.sh" "$serial" "$work/A2-frame.png" 10 ) >"$out/A2-grab.log" 2>&1
wait "$cpid"
note "A2 (token from A1, after full restart): $(cat "$out/A2-start.json")"
note "A2 chooser invocations since restart: $(chooser_count "$st")"
note "A2 xdpw restore lines: $(grep -E 'restore data available|restore_data.output_name' "$st/log/xdpw.log" | tr '\n' '|')"
if [ -s "$work/A2-frame.png" ]; then
  magick "$work/A2-frame.png" -resize 640x "$out/A2-frame.png"
  note "A2 frame: $(identify "$work/A2-frame.png" | cut -d' ' -f2-4) -> $out/A2-frame.png (downscaled)"
else
  note "A2 frame grab failed (see A2-grab.log)"
fi
store_dump "$st" "$out/A2-permission-store.txt"
keep_logs "$st" A2
client "$st" "$tok" "$out/A3-start.json" --types monitor
note "A3 (token from A2, same stack): $(cat "$out/A3-start.json")"
note "A3 chooser invocations since restart: $(chooser_count "$st")"
( source "$st/env"; pw-dump | jq -c '.[] | select(.type == "PipeWire:Interface:Node") | {id, name: .info.props["node.name"], class: .info.props["media.class"]}' ) >"$out/A-pipewire-nodes.jsonl" 2>&1
mkdir -p "$out/config"
cp "$st/cfg/xdg-desktop-portal-wlr/config" "$out/config/xdg-desktop-portal-wlr.config"
cp "$st/cfg/wireplumber/wireplumber.conf.d/90-iwr-no-hardware.conf" "$out/config/"
cp "$st/portals/sway-portals.conf" "$out/config/"
cp "$scripts/session-bus.conf" "$out/config/"
kill "$(cat "$work/foot.pid")" 2>/dev/null
stack_stop "$st"

# ---------------- Phase B: chooser_type=none ----------------
st=$work/B; tok=$work/B-token.txt
note "== Phase B: chooser_type=none, XDPW_PERSIST_MODE=permanent"
stack_start "$st" none permanent
client "$st" "$tok" "$out/B1-start.json" --types monitor
note "B1 (no token): $(cat "$out/B1-start.json")"
keep_logs "$st" B1
stack_stop "$st"; rm -f "$st/log/"*.log
stack_start "$st" none permanent
client "$st" "$tok" "$out/B2-start.json" --types monitor
note "B2 (token from B1, after full restart): $(cat "$out/B2-start.json")"
note "B2 xdpw restore lines: $(grep -E 'restore data available|restore_data.output_name' "$st/log/xdpw.log" | tr '\n' '|')"
keep_logs "$st" B2
stack_stop "$st"

# ---------------- Phase C: XDPW_PERSIST_MODE unset ----------------
st=$work/C; tok=$work/C-token.txt
note "== Phase C: chooser_type=simple, XDPW_PERSIST_MODE unset (xdpw should then refuse to persist)"
stack_start "$st" simple unset
# Record the raw D-Bus traffic: what persist_mode does xdpw put in its Start reply?
( source "$st/env"; exec dbus-monitor --address "$DBUS_SESSION_BUS_ADDRESS" ) >"$work/C1-monitor.txt" 2>&1 &
mon=$!
sleep 0.5
client "$st" "$tok" "$out/C1-start.json" --types monitor
sleep 0.5; kill "$mon" 2>/dev/null
# Whole D-Bus messages that carry persist_mode (request, forwarded request, xdpw reply, response).
awk '/^[^ \t]/ { if (blk ~ /persist_mode/) printf "%s\n", blk; blk = "" } { blk = blk $0 "\n" } END { if (blk ~ /persist_mode/) printf "%s", blk }' \
  "$work/C1-monitor.txt" >"$out/C1-dbus-persist-messages.txt"
note "C1 (no token): $(cat "$out/C1-start.json")"
note "C1 chooser invocations: $(chooser_count "$st")"
note "C1 persist_mode values on the bus (client request, frontend->xdpw, xdpw reply): $(grep -A1 '"persist_mode"' "$work/C1-monitor.txt" | grep -oE 'uint32 [0-9]+' | tr '\n' ' ')"
cp "$st/xdpw-environ.txt" "$out/C1-xdpw-environ.txt"
cp "$work/A/xdpw-environ.txt" "$out/A-xdpw-environ.txt" 2>/dev/null || true
note "C1 XDPW_* variables in xdpw's environment: [$(tr '\n' ' ' <"$st/xdpw-environ.txt")]"
keep_logs "$st" C1
stack_stop "$st"

# ---------------- Phase D: window source ----------------
st=$work/D; tok=$work/D-token.txt
note "== Phase D: chooser_type=simple picking a window (foot), XDPW_PERSIST_MODE=permanent"
# The chooser runs as a child of xdpw, so its pick comes from the stack environment.
IWR_CHOOSER_PICK=window:foot stack_start "$st" simple permanent
(
  source "$st/env"
  foot -T iwr-portal-game \
    sh -c 'printf "\n  WINDOW SOURCE VIA PORTAL (RUN D1)\n\n"; while :; do printf "\r  clock %s " "$(date +%T.%N | cut -c1-11)"; sleep 0.1; done' >/dev/null 2>&1 &
  echo $! >"$work/foot.pid"
)
sleep 1.5
( source "$st/env"; "$LSWT" -j ) >"$out/D-lswt.json" 2>&1
client "$st" "$tok" "$out/D1-start.json" --types window --hold 15 &
cpid=$!
sleep 2.5
node=$(jq -r '.streams[0].node_id' "$out/D1-start.json" 2>/dev/null)
( source "$st/env"; pw-dump "$node" ) >"$out/D1-pw-node.json" 2>&1
serial=$(jq -r '.[0].info.props["object.serial"]' "$out/D1-pw-node.json" 2>/dev/null)
( source "$st/env"; "$scripts/grab-frame.sh" "$serial" "$work/D1-frame.png" 10 ) >"$out/D1-grab.log" 2>&1
wait "$cpid"
note "D1 (window source, no token): $(cat "$out/D1-start.json")"
note "D1 chooser log: $(cat "$st/log/chooser.log" 2>/dev/null | tr '\n' '|')"
if [ -s "$work/D1-frame.png" ]; then
  magick "$work/D1-frame.png" "$out/D1-frame.png"
  note "D1 frame: $(identify "$work/D1-frame.png" | cut -d' ' -f2-4) -> $out/D1-frame.png"
else
  note "D1 frame grab failed (see D1-grab.log)"
fi
# The window token: a restore attempt with the A-phase style flow is impossible,
# there is no token. Show that D1 consumed nothing and stored nothing.
store_dump "$st" "$out/D1-permission-store.txt"
keep_logs "$st" D1
kill "$(cat "$work/foot.pid")" 2>/dev/null
stack_stop "$st"

pgrep -af "iwr-rt$disp" | grep -v pgrep && note "WARNING: leftover processes" || note "all stacks stopped"
