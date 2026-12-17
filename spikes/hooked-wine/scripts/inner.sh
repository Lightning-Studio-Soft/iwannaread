#!/usr/bin/env bash
# The hooked-wine test, inside the sandbox (scripts/sandbox.sh). Started by
# scripts/run.sh, which passes everything through HW_* variables:
#
#   HW_SCRATCH HW_DISPLAY  scratch root and private X display (env.sh)
#   HW_SPIKE               spikes/hooked-wine
#   HW_WINE                Wine store path
#   HW_RUN                 where logs and raw screenshots go
#   HW_GAME_EXE            the test game for this arch
#   HW_TXSTAGE             Textractor + extension + config, ready to copy
#   HW_HOOKMODE            builtin: select Textractor's own TextOutW thread in the GUI
#                          hcode:   a hook code saved in SavedHooks.txt (auto-selected)
#   HW_AUTO_MS             game auto-advance period after the first click
#   HW_EXPECT              lines the client must receive (title + script lines)
#   HW_SELECT_UNTIL        title (default): step through threads until the title
#                          arrives; any: until anything arrives (diagnostic run)
set -uo pipefail
source "$HW_SPIKE/scripts/env.sh"
export PATH=$HW_WINE/bin:$PATH
run=$HW_RUN
mkdir -p "$run/shots"

log() { echo "$(date +%T.%3N) $*" | tee -a "$run/driver.log"; }
shot() { import -window root "$run/shots/$1.png" 2>>"$run/import.log" && log "screenshot $1"; }
fail() { log "FATAL $*"; shot zz-failure; collect; exit 1; }
# wait_for SECONDS DESCRIPTION COMMAND...
wait_for() {
  local t=$1 d=$2 end
  shift 2
  end=$((SECONDS + t))
  until "$@" >/dev/null 2>&1; do
    if ((SECONDS >= end)); then log "timeout ($t s) waiting for: $d"; return 1; fi
    sleep 0.2
  done
  log "ok: $d"
}
park() { xdotool mousemove 1279 799; }

# Inside the prefix: C:\Textractor and C:\games\iwr-vn-gdi.
GAMEW='C:\games\iwr-vn-gdi'
tx_dir=$WINEPREFIX/drive_c/Textractor
game_dir=$WINEPREFIX/drive_c/games/iwr-vn-gdi

game_pid() { proc_pid iwr-vn-gdi.exe; }
# The first process whose argv[0] ends with $1. A Wine process's argv[0] is its
# Windows path (C:\games\...\iwr-vn-gdi.exe); its comm is not (Rust names the
# main thread "main"), so pgrep -x cannot find it.
proc_pid() {
  local p
  for p in /proc/[0-9]*; do
    tr '\0' '\n' <"$p/cmdline" 2>/dev/null | head -n1 | grep -q -- "$1\$" && { echo "${p#/proc/}"; return 0; }
  done
  return 1
}
# Raw WebSocket frames carrying exactly the title line, so far.
title_frames() {
  jq -r --arg t "$title" 'select(.event == "raw_frame" and .text == $t) | 1' "$run/client.jsonl" 2>/dev/null | wc -l
}
collect() {
  ss -ltnp >"$run/ss.txt" 2>&1
  ps -eo pid,comm,args >"$run/ps.txt" 2>&1
  : >"$run/maps.txt"
  local g t
  g=$(game_pid) && { echo "# game pid $g: $(tr '\0' ' ' </proc/$g/cmdline)"; grep -i -E 'texthook|textractor' "/proc/$g/maps" | awk '{print $6}' | sort -u; } >>"$run/maps.txt"
  t=$(proc_pid Textractor.exe) && { echo "# Textractor pid $t: $(tr '\0' ' ' </proc/$t/cmdline)"; grep -i -E 'websocket|texthook' "/proc/$t/maps" | awk '{print $6}' | sort -u; } >>"$run/maps.txt"
  for f in SavedExtensions.txt SavedHooks.txt SavedGames.txt Textractor.ini; do
    [ -f "$tx_dir/$f" ] && cp "$tx_dir/$f" "$run/textractor-$f"
  done
}

log "sandbox: pid $$, net $(ip -br addr | tr -s ' ' | paste -sd ';'), DISPLAY=$DISPLAY"

# 1. A private X server.
Xvfb ":$HW_DISPLAY" -screen 0 1280x800x24 -nolisten tcp >"$run/xvfb.log" 2>&1 &
wait_for 20 "Xvfb $DISPLAY" xwininfo -root || fail "no X server"
park

# 2. A fresh prefix with a 1280x800 Wine virtual desktop and a CJK font.
wine --version >"$run/wine-version.txt" 2>&1
wineboot -i >"$run/wine-setup.log" 2>&1
wineserver -w
wine reg add 'HKCU\Software\Wine\Explorer' /v Desktop /d Default /f >>"$run/wine-setup.log" 2>&1
wine reg add 'HKCU\Software\Wine\Explorer\Desktops' /v Default /d 1280x800 /f >>"$run/wine-setup.log" 2>&1
wineserver -w
ln -sf "$IWR_FONT_REGULAR" "$WINEPREFIX/drive_c/windows/Fonts/NotoSansCJK-Regular.ttc"
mkdir -p "$game_dir"
cp "$HW_GAME_EXE" "$game_dir/iwr-vn-gdi.exe"
cp "$HW_SPIKE/fixtures/script-ja.txt" "$game_dir/script.txt"
cp -r "$HW_TXSTAGE" "$tx_dir"
log "prefix ready: $(cat "$run/wine-version.txt"), $(ls "$WINEPREFIX/drive_c/windows" | grep -c -i syswow64) syswow64 dir"

# 3. The Linux client: iwr-bus TextractorSource with its defaults (ws://127.0.0.1:6677).
"$HW_BIN/hooked-wine-receiver" --count "$HW_EXPECT" --linger-ms 4000 --timeout 600 \
  >"$run/client.jsonl" 2>"$run/client.stderr" &
rpid=$!

# 4. The game.
(cd "$game_dir" && exec wine iwr-vn-gdi.exe --script "$GAMEW\\script.txt" --log "Z:$run/game.jsonl" \
  --auto-ms "$HW_AUTO_MS" --pos 16,16 --size 900,200) >"$run/game.stdout" 2>&1 &
wait_for 90 "game window" grep -q window_created "$run/game.jsonl" || fail "the game did not start"
title=$(jq -r 'select(.event == "line_shown" and .n == 0) | .text' "$run/game.jsonl")
log "game: $(jq -c 'select(.event == "window_created")' "$run/game.jsonl")"
sleep 1
shot 01-game-title

# 5. Textractor, attached from the command line (-p<process name>).
if [ "$HW_HOOKMODE" = hcode ]; then
  rva=$(jq -r 'select(.event == "window_created") | .draw_row_rva' "$run/game.jsonl")
  # Q: UTF-16 string up to its NUL; N: no context; -1C: first argument (rcx) on x64.
  code="HQN-1C@$rva:iwr-vn-gdi.exe"
  # Saved the way Textractor's "Save hook(s)" button saves it: the process path,
  # the hook code, and "|ctx:ctx2:code" of the thread to select on attach.
  printf '%s , %s , |0:0:%s\n' "$GAMEW\\iwr-vn-gdi.exe" "$code" "$code" >"$tx_dir/SavedHooks.txt"
  log "hook code $code written to SavedHooks.txt"
fi
(cd "$tx_dir" && exec wine Textractor.exe -piwr-vn-gdi.exe) >"$run/textractor.stdout" 2>&1 &
wait_for 90 "the extension listens on :6677" bash -c "ss -ltn | grep -q ':6677 '" || fail "no WebSocket server"
wait_for 30 "TextractorSource connected" grep -q '"event":"connected"' "$run/client.jsonl" || fail "client did not connect"
gpid=$(game_pid) || fail "no game process"
wait_for 60 "texthook.dll mapped in the game (pid $gpid)" grep -qi texthook.dll "/proc/$gpid/maps" || fail "Textractor did not attach"
sleep 3
shot 02-textractor-attached

# 6. Pick the text thread, as a user does.
any_frames() { jq -r 'select(.event == "raw_frame") | 1' "$run/client.jsonl" 2>/dev/null | wc -l; }
selected() {
  if [ "${HW_SELECT_UNTIL:-title}" = any ]; then
    [ "$(any_frames)" -gt 0 ]
  else
    [ "$(title_frames)" -gt 0 ]
  fi
}
steps=0
if [ "$HW_HOOKMODE" = builtin ]; then
  # Open the thread list once for the record, then step through the threads
  # with the Down key until the dialogue (the title) shows up on the socket:
  # the extension only forwards the thread selected in Textractor.
  # (HW_SELECT_UNTIL=any: stop at the first thread that sends anything.)
  xdotool mousemove 588 319 click 1
  sleep 1.5
  shot 03-thread-list
  xdotool key Escape
  sleep 0.5
  for steps in $(seq 1 12); do
    xdotool key Down
    sleep 2.5
    selected && break
  done
  log "thread selected after $steps Down presses"
else
  wait_for 30 "the saved thread is selected and forwards text" bash -c "[ \$(jq -r 'select(.event == \"raw_frame\") | 1' '$run/client.jsonl' | wc -l) -gt 0 ]"
fi
selected || fail "nothing from the selected thread reached the client"
park
sleep 1
shot 04-thread-selected

# 7. Play. Click right after a title sentence arrives, so the title and line 1
# never land in the same Textractor sentence (it flushes after the flush delay).
n0=$(title_frames)
end=$((SECONDS + 10))
while [ "$(title_frames)" -le "$n0" ] && ((SECONDS < end)); do sleep 0.05; done
xdotool mousemove 450 140 click 1
park
log "clicked: line 1"
wait_for 60 "line 6 shown" grep -q '"event":"line_shown","n":6,' "$run/game.jsonl" && { sleep 0.3; shot 05-game-line-6; }
wait_for 120 "script done" grep -q script_done "$run/game.jsonl" || fail "the script did not finish"
if [ "${HW_SELECT_UNTIL:-title}" = any ]; then
  # Diagnostic runs do not know how many lines arrive: stop the client.
  sleep 3
  kill -TERM "$rpid"
fi
end=$((SECONDS + 30))
while kill -0 "$rpid" 2>/dev/null && ((SECONDS < end)); do sleep 0.2; done
wait "$rpid"
rc=$?
echo "$rc" >"$run/client.rc"
log "client exited with $rc"
shot 06-final

# 8. The client closed with a handshake: Textractor and its extension must
# survive it and serve the next client.
sleep 1
tx_running() { proc_pid Textractor.exe >/dev/null; }
{
  echo "textractor_running=$(tx_running && echo yes || echo no)"
  echo "extension_panics=$(grep -c panicked "$run/textractor.stdout")"
} >"$run/after-graceful.txt"
log "after the graceful close: $(paste -sd' ' "$run/after-graceful.txt")"
xdotool mousemove 91 650 click 1 # Textractor's Extensions window
sleep 2
park
shot 07-extensions
"$HW_BIN/hooked-wine-receiver" --count 1 --no-raw --linger-ms 0 --timeout 30 \
  >"$run/client-after-close.jsonl" 2>>"$run/client.stderr" &
r2=$!
wait_for 15 "a second client connected" grep -q '"event":"connected"' "$run/client-after-close.jsonl"
xdotool mousemove 450 140 click 1 # the game repaints its last line
park
wait "$r2"
echo $? >"$run/client-after-close.rc"
log "second client exited with $(cat "$run/client-after-close.rc")"
collect

# 9. The same with a client that vanishes (SIGKILL, as if iwannaread crashed):
# textractor_websocket 0.2.0 panics in its server thread, and the next
# sentence aborts Textractor. Recorded as a known upstream issue.
"$HW_BIN/hooked-wine-receiver" --count 1000 --no-raw --timeout 60 \
  >"$run/client-abrupt.jsonl" 2>>"$run/client.stderr" &
r3=$!
wait_for 15 "a third client connected" grep -q '"event":"connected"' "$run/client-abrupt.jsonl"
kill -9 "$r3"
wait "$r3" 2>/dev/null
log "third client killed"
sleep 2
before_click=$(tx_running && echo yes || echo no)
xdotool mousemove 450 140 click 1 # one more sentence
park
log "clicked the game; Textractor running before the click: $before_click"
end=$((SECONDS + 15))
while tx_running && ((SECONDS < end)); do sleep 0.2; done
log "Textractor running: $(tx_running && echo yes || echo no)"
{
  echo "textractor_running=$(tx_running && echo yes || echo no)"
  echo "extension_panics=$(grep -c panicked "$run/textractor.stdout")"
  echo "textractor_running_2s_after_kill_before_next_sentence=$before_click"
  echo "listening_6677=$(ss -ltn | grep -c ':6677 ')"
  grep -A1 panicked "$run/textractor.stdout"
} >"$run/after-abrupt.txt"
log "after the abrupt disconnect: $(head -n2 "$run/after-abrupt.txt" | paste -sd' ')"
shot 08-after-abrupt-disconnect
log "selected after steps=$steps"
wineserver -k
log "done"
