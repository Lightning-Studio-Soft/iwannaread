#!/usr/bin/env bash
# The iwr-bus hooked-text clients against the sources' REAL server code, not a
# re-implementation: kuroahna/textractor_websocket's Rust WebSocket server and
# LunaTranslator's hand-written Python server (tcpservice.py), each downloaded
# at a pinned commit into .cache (never committed), on loopback only. From the
# repo root:
#
#   nix develop -c scripts/e2e/bus-hooked-interop.sh [out=docs/verification/phase1/bus]
#
# Each server replays the same fixture as the mock tests
# (crates/bus/tests/fixtures/*.jsonl), and the `hooked_text` example must print
# exactly the fixture's expected lines.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
out=${1:-$repo/docs/verification/phase1/bus}
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=bus-hooked-interop
rm -f "$out/$P"-*
here=$repo/scripts/e2e/bus-interop
work=$repo/.cache/$P
rm -rf "$work"; mkdir -p "$work/src-textractor" "$work/src-luna" "$work/textractor-ws/src"
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }
fails=0
check() {
  local name=$1; shift
  if "$@"; then note "PASS $name"; else note "FAIL $name"; fails=$((fails + 1)); fi
}

TW_SHA=7bbf74e84861da9bbd8c0afeee2dedd8b751257e
LUNA_SHA=b0c0c2d2a03b330c388b42d7e8f0556b6d230980
note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet || echo '+dirty')"
note "textractor_websocket $TW_SHA, LunaTranslator $LUNA_SHA"
fetch() { curl -sSfL --retry 3 "$1" -o "$2" || { note "FATAL could not fetch $1"; exit 1; }; }
fetch "https://raw.githubusercontent.com/kuroahna/textractor_websocket/$TW_SHA/src/websocket.rs" "$work/src-textractor/websocket.rs"
fetch "https://raw.githubusercontent.com/kuroahna/textractor_websocket/$TW_SHA/src/mio_channel.rs" "$work/src-textractor/mio_channel.rs"
fetch "https://raw.githubusercontent.com/HIllya51/LunaTranslator/$LUNA_SHA/src/LunaTranslator/network/server/tcpservice.py" "$work/src-luna/tcpservice.py"
(cd "$work" && sha256sum src-textractor/* src-luna/*) | tee -a "$summary"

cp "$here/textractor-ws/Cargo.toml.in" "$work/textractor-ws/Cargo.toml"
cp "$here/textractor-ws/main.rs.in" "$work/textractor-ws/src/main.rs"
cp "$work/src-textractor/websocket.rs" "$work/src-textractor/mio_channel.rs" "$work/textractor-ws/src/"
(cd "$work/textractor-ws" && cargo build -q --release 2>"$work/textractor-build.log") || { note "FATAL textractor harness build failed (see $work/textractor-build.log)"; exit 1; }
cargo build -q -p iwr-bus --example hooked_text || exit 1
client=$repo/target/debug/examples/hooked_text
python=$(nix build --builders "" --no-link --print-out-paths --inputs-from . nixpkgs#python3 2>/dev/null | head -n1)/bin/python3

expected() { jq -r 'select(.expect != null) | .expect | @json' "$1"; }
got() { jq -r 'select(.event == "text") | .text | @json' "$1"; }

pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; }
trap cleanup EXIT

# Textractor: the extension's own server, our client.
fx=$repo/crates/bus/tests/fixtures/textractor-frames.jsonl
n=$(expected "$fx" | wc -l)
mkfifo "$work/tw.stdin"
"$work/textractor-ws/target/release/textractor-ws-linux" 127.0.0.1:46677 "$fx" <"$work/tw.stdin" >"$work/textractor-server.log" 2>&1 &
pids+=($!)
exec 7>"$work/tw.stdin"
for _ in $(seq 50); do grep -q listening "$work/textractor-server.log" && break; sleep 0.1; done
"$client" --textractor ws://127.0.0.1:46677 --count "$n" --timeout 20 >"$out/$P-textractor-client.jsonl" 2>"$work/tw-client.stderr" &
cpid=$!
for _ in $(seq 100); do grep -q '"connected"' "$out/$P-textractor-client.jsonl" && break; sleep 0.1; done
echo go >&7
wait "$cpid"; rc=$?
exec 7>&-
check "Textractor: the client connects to textractor_websocket's server" grep -q '"connected"' "$out/$P-textractor-client.jsonl"
check "Textractor: all expected lines arrive, filtered, in order" \
  diff <(expected "$fx") <(got "$out/$P-textractor-client.jsonl")
check "Textractor: client exits 0" test "$rc" -eq 0
cp "$work/textractor-server.log" "$out/$P-textractor-server.log"

# Luna: Luna's own server, our client on /api/ws/text/origin.
fx=$repo/crates/bus/tests/fixtures/luna-origin-frames.jsonl
n=$(expected "$fx" | wc -l)
"$python" -I -B "$here/luna_server.py" "$work/src-luna" "$here/stubs" 42333 "$fx" >"$work/luna-server.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q listening "$work/luna-server.log" && break; sleep 0.1; done
"$client" --luna ws://127.0.0.1:42333/api/ws/text/origin --count "$n" --timeout 20 \
  >"$out/$P-luna-client.jsonl" 2>"$work/luna-client.stderr"
rc=$?
check "Luna: the client completes the handshake with Luna's tcpservice.py" grep -q '"connected"' "$out/$P-luna-client.jsonl"
check "Luna: all expected lines arrive, in order" diff <(expected "$fx") <(got "$out/$P-luna-client.jsonl")
check "Luna: client exits 0" test "$rc" -eq 0
sleep 1.5
cp "$work/luna-server.log" "$out/$P-luna-server.log"

# A wrong path gets Luna's own 404, and the client backs off instead of failing.
"$python" -I -B "$here/luna_server.py" "$work/src-luna" "$here/stubs" 42334 "$fx" >"$work/luna-server-404.log" 2>&1 &
pids+=($!)
for _ in $(seq 100); do grep -q listening "$work/luna-server-404.log" && break; sleep 0.1; done
"$client" --luna ws://127.0.0.1:42334/api/ws/text/trans-typo --count 1 --timeout 2 >"$out/$P-luna-wrong-path.jsonl" 2>/dev/null
check "Luna: a wrong path is a 404 handshake failure followed by retries" \
  bash -c "jq -e 'select(.event == \"disconnected\") | .reason | test(\"404\")' '$out/$P-luna-wrong-path.jsonl' >/dev/null && [ \$(grep -c disconnected '$out/$P-luna-wrong-path.jsonl') -ge 2 ]"

cleanup; trap - EXIT
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
