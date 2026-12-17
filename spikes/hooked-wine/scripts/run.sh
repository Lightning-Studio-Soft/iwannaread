#!/usr/bin/env bash
# Textractor under Wine feeding iwr-bus on the Linux host. From the repo root:
#
#   nix develop -c spikes/hooked-wine/scripts/run.sh x86|x64|x64-builtin [out-dir]
#
# x86: Wine 11 (WoW64 mode), Textractor 5.2.0 x86, textractor_websocket 0.2.0
#      x86, a 32-bit test game; Textractor's own GDI TextOutW hook, the thread
#      picked in Textractor's window with the keyboard.
# x64: Wine 11 (wine64, the `.#windows` shell's), Textractor x64, the x64
#      extension, a 64-bit test game; a hook code saved in SavedHooks.txt,
#      because Textractor's built-in x64 GDI hooks read one character only.
# x64-builtin: the x64 setup with Textractor's built-in TextOutW thread picked
#      in the GUI, to record that defect (its checks assert the defect).
#
# Env: HW_FLUSH_MS (Textractor's flush delay, default: Textractor's 500),
#      HW_AUTO_MS (game advance period, default 1500), HW_SKIP_BUILD=1,
#      HW_TAG (suffix for the evidence prefix).
#
# Everything Windows runs inside scripts/sandbox.sh: private network, PID and
# /dev namespaces, a private Xvfb on :221/:222, a scratch prefix in
# /tmp/claude-1000. Downloads go to .cache/hooked-wine (never committed) and
# are checked against pinned SHA-256 sums. Prints one PASS/FAIL line per check.
set -uo pipefail
variant=${1:?usage: run.sh x86|x64|x64-builtin [out-dir]}
here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
out=${2:-$repo/docs/verification/phase1/hooked-wine}
mkdir -p "$out"
out=$(cd "$out" && pwd)
flush=${HW_FLUSH_MS:-}
P=hooked-wine-$variant${HW_TAG:+-$HW_TAG}
cache=$repo/.cache/hooked-wine
tdir=${CARGO_TARGET_DIR:-$repo/target}

diag=0 until=title
case $variant in
x86) arch=x86 wine_attr=wine-wow64 target=i686-pc-windows-gnu display=221 mode=builtin ;;
x64) arch=x64 wine_attr=wine64 target=x86_64-pc-windows-gnu display=222 mode=hcode ;;
x64-builtin) arch=x64 wine_attr=wine64 target=x86_64-pc-windows-gnu display=223 mode=builtin diag=1 until=any ;;
*) echo "the variant must be x86, x64 or x64-builtin" >&2; exit 2 ;;
esac
txarch=$arch
scratch=/tmp/claude-1000/iwr-hw-$variant
run=$scratch/run
rm -f "$out/$P"-*
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }
fails=0
check() {
  local name=$1
  shift
  if "$@" >/dev/null 2>&1; then note "PASS $name"; else note "FAIL $name"; fails=$((fails + 1)); fi
}

# Pinned downloads: official release assets (GPL-3.0 Textractor, MIT/Apache-2.0 extension).
TX_URL=https://github.com/Artikash/Textractor/releases/download/v5.2.0/Textractor-5.2.0-Zip-Version-English-Only.zip
TX_SHA=3efdcf390261fcfb6a44220113c68b06eba22a3ef441ac618208238b52ee7974
WS_URL=https://github.com/kuroahna/textractor_websocket/releases/download/0.2.0/textractor_websocket_$txarch.zip
case $txarch in
x86) WS_SHA=4e28ae0661433caa5d31904430650be1a81c47c80d63f5ddb0ba93470c150875 ;;
x64) WS_SHA=16bbad511d0a43fa0e686144c4a507ec307745dba51f166fa822a094a26c75bf ;;
esac
fetch() { # url sha dir
  local f
  f=$3/$(basename "$1")
  mkdir -p "$3"
  [ -f "$f" ] || curl -sSfL --retry 3 -o "$f" "$1" || { note "FATAL download $1"; exit 1; }
  echo "$2  $f" | sha256sum -c --quiet - || { note "FATAL checksum $f"; exit 1; }
}
fetch "$TX_URL" "$TX_SHA" "$cache/textractor-5.2.0"
fetch "$WS_URL" "$WS_SHA" "$cache/textractor_websocket-0.2.0"
unzip=$(nix build --no-link --print-out-paths --inputs-from "$repo" nixpkgs#unzip)/bin/unzip
"$unzip" -q -o "$cache/textractor-5.2.0/$(basename "$TX_URL")" "Textractor/$txarch/*" -d "$cache/textractor-5.2.0/unpacked"
"$unzip" -q -o "$cache/textractor_websocket-0.2.0/$(basename "$WS_URL")" -d "$cache/textractor_websocket-0.2.0/unpacked"

[ "${HW_SKIP_BUILD:-}" = 1 ] || "$here/scripts/build.sh" >"$scratch.build.log" 2>&1 || { note "FATAL build (see $scratch.build.log)"; exit 1; }
wine=$(nix build --no-link --print-out-paths -f "$here/toolchain.nix" "$wine_attr")

# Scratch: a fresh prefix and Textractor directory for every run.
rm -rf "$scratch"
mkdir -p "$run" "$scratch/tx"
cp -r "$cache/textractor-5.2.0/unpacked/Textractor/$txarch/." "$scratch/tx/"
cp "$cache/textractor_websocket-0.2.0/unpacked/textractor_websocket_$txarch.dll" "$scratch/tx/"
# Only the WebSocket extension: Textractor's defaults include Google Translate,
# which would append translations to the sentence before the extension sees it.
printf 'textractor_websocket_%s>' "$txarch" >"$scratch/tx/SavedExtensions.txt"
{
  echo '[General]'
  echo 'Window=@Rect(16 300 1000 460)'
  echo 'Font="Noto Sans CJK JP,14,-1,5,50,0,0,0,0,0"'
  [ -n "$flush" ] && echo "Flush%20delay=$flush"
} >"$scratch/tx/Textractor.ini"

lines=$(grep -v -e '^#' -e '^[[:space:]]*$' "$here/fixtures/script-ja.txt" | wc -l)
note "# $P $(date -Is)"
note "commit $(git -C "$repo" rev-parse --short HEAD)$(git -C "$repo" diff --quiet HEAD -- spikes/hooked-wine || echo '+dirty')"
note "host $(uname -sr), loadavg $(cut -d' ' -f1-3 /proc/loadavg)"
note "wine $wine, hook mode $mode, flush delay ${flush:-500 (Textractor default)} ms, auto-advance ${HW_AUTO_MS:-1500} ms"
note "Textractor 5.2.0 $TX_SHA $(basename "$TX_URL")"
note "textractor_websocket 0.2.0 (tag commit 7bbf74e) $WS_SHA $(basename "$WS_URL")"
(cd "$scratch/tx" && sha256sum Textractor.exe texthook.dll "textractor_websocket_$txarch.dll") | sed 's/^/  /' | tee -a "$summary"
note "game $(sha256sum "$tdir/$target/debug/iwr-vn-gdi.exe" | cut -c1-16)… ($target, $lines script lines incl. title)"

"$here/scripts/sandbox.sh" env HW_SCRATCH="$scratch" HW_DISPLAY="$display" HW_SPIKE="$here" \
  HW_WINE="$wine" HW_RUN="$run" HW_GAME_EXE="$tdir/$target/debug/iwr-vn-gdi.exe" HW_BIN="$tdir/debug" \
  HW_TXSTAGE="$scratch/tx" HW_HOOKMODE="$mode" HW_AUTO_MS="${HW_AUTO_MS:-1500}" HW_EXPECT="$lines" \
  HW_SELECT_UNTIL="$until" \
  bash "$here/scripts/inner.sh" >"$run/inner.out" 2>&1
inner_rc=$?
note "sandbox exit $inner_rc"

# Evidence.
"$tdir/debug/hooked-wine-analyze" "$run/game.jsonl" "$run/client.jsonl" >"$out/$P-analysis.json" 2>"$run/analyze.err"
for f in game.jsonl client.jsonl driver.log ss.txt maps.txt ps.txt wine-version.txt textractor-SavedExtensions.txt \
  textractor-SavedHooks.txt textractor-SavedGames.txt textractor-Textractor.ini after-graceful.txt after-abrupt.txt \
  client-after-close.jsonl client-abrupt.jsonl; do
  [ -f "$run/$f" ] && cp "$run/$f" "$out/$P-$f"
done
[ -f "$run/textractor.stdout" ] && grep -v -e '^MESA' -e '^$' "$run/textractor.stdout" >"$out/$P-textractor-stdout.txt"
for s in "$run"/shots/*.png; do
  [ -f "$s" ] && cp "$s" "$out/$P-$(basename "$s")"
done
oxipng -q -o 2 --strip safe "$out/$P"-*.png 2>/dev/null

a=$out/$P-analysis.json
j() { jq -e "$1" "$a"; }
check "inner script completed" test "$inner_rc" -eq 0
check "Wine runs the $target game" grep -q "\"arch\":\"$( [ "$arch" = x86 ] && echo x86 || echo x86_64)\"" "$out/$P-game.jsonl"
check "Textractor.exe listens on 0.0.0.0:6677 (the extension's server)" grep -q '0.0.0.0:6677 .*Textractor.exe' "$out/$P-ss.txt"
check "Textractor's texthook.dll is mapped in the game process" bash -c "sed -n '/^# game/,/^# Textractor/p' '$out/$P-maps.txt' | grep -qi texthook.dll"
check "textractor_websocket_$txarch.dll is mapped in Textractor" grep -qi "textractor_websocket_$txarch" "$out/$P-maps.txt"
check "TextractorSource::new() connected to ws://127.0.0.1:6677" grep -q '"event":"connected","url":"ws://127.0.0.1:6677"' "$out/$P-client.jsonl"
check "the game showed every script line" j '.checks.game_showed_every_line'
if [ "$diag" = 0 ]; then
  check "every shown line received exactly, in order (title + $((lines - 1)) lines)" j '.checks.every_line_received_exactly_in_order'
  check "no missing, duplicated or unexpected line after FilterChain" j '.checks.no_missing_duplicate_or_unexpected'
  check "latency measured for every dialogue line (0 < l < 5 s)" j '.checks.latency_measured_for_every_line'
  check "receiver exited 0" bash -c "[ \"\$(cat '$run/client.rc' 2>/dev/null)\" = 0 ]"
else
  # The defect, asserted: one character per TextOutW call, and that character
  # is the low 16 bits of the string's address (the game logs its addresses).
  check "defect: the built-in x64 TextOutW thread sends one character per call, the low 16 bits of the string pointer" \
    jq -e -n --slurpfile g "$out/$P-game.jsonl" --slurpfile c "$out/$P-client.jsonl" \
    '([$g[] | (.ptrs // [])[] | . % 65536]) as $lo
     | [$c[] | select(.event == "raw_frame") | .text] as $frames
     | ($frames | length > 0) and ($frames | all(length <= 2))
       and ([$frames[] | explode[]] | all(. as $x | $lo | index($x) != null))'
  check "defect: no script line arrives" j '. as $a | [$a.expected[] | . as $e | $a.received | index($e)] | all(. == null)'
fi
check "CLOCK_REALTIME - CLOCK_MONOTONIC stable within 1 ms over the run" j '.checks.clock_offset_stable'
check "receiver closed its connections with a handshake" grep -q '"event":"raw_closed","handshake":true' "$out/$P-client.jsonl"
check "after that close, Textractor still runs and the extension did not panic" \
  grep -qz 'textractor_running=yes.extension_panics=0' "$out/$P-after-graceful.txt"
if [ "$diag" = 0 ]; then
  last=$(jq -r '.expected[-1]' "$out/$P-analysis.json")
  check "a new TextractorSource then receives the repainted last line" bash -c \
    "[ \"\$(cat '$run/client-after-close.rc')\" = 0 ] && jq -e --arg t '$last' 'select(.event == \"text\") | .text == \$t' '$out/$P-client-after-close.jsonl'"
fi
# Known upstream issue: after a client vanishes the extension's server thread
# panics (no more listener), and the next sentence panics in OnNewSentence.
check "known textractor_websocket 0.2.0 issue reproduced: a client killed without a close kills the extension's server" \
  bash -c "grep -q 'listening_6677=0' '$out/$P-after-abrupt.txt' && grep -q 'ResetWithoutClosingHandshake' '$out/$P-after-abrupt.txt'"
note "after the abrupt disconnect: $(grep -E '^(textractor_running|listening_6677|extension_panics)' "$out/$P-after-abrupt.txt" | paste -sd' ')"
for s in "$out/$P"-*.png; do
  check "screenshot not blank: $(basename "$s")" bash -c "[ \"\$(magick '$s' -format '%[fx:standard_deviation>0.02]' info:)\" = 1 ]"
done
note "raw frames $(jq '.raw.frames' "$a") (title $(jq '.raw.title_frames' "$a")), filtered lines $(jq '.received | length' "$a"), raw text outside the script: $(jq -c '.raw.not_in_script' "$a")"
note "latency ms (shown -> TextractorSource): $(jq -c '.latency' "$a")"
note "latency ms (shown -> raw tap): $(jq -c '.raw_tap_latency' "$a")"
note "clock: $(jq -c '.clock' "$a")"
note "result: $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
exit $((fails > 0))
