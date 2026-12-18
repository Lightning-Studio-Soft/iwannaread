#!/usr/bin/env bash
# The whole app on an X11 session: `iwannaread run` reads a game window
# through X11 window capture (Composite) and draws the translation in the X11
# overlay, on Xvfb + openbox + picom (scripts/x11/session.sh), with
# iwr-stimulus fullscreen playing a three-line script as the game, real OCR
# and a local translator (OPUS-MT; IWR_X11_E2E_TRANSLATOR overrides).
#
#   nix develop -c scripts/e2e/x11-run.sh <display> <out-dir>
#
# Proves, with screenshots in <out-dir> and checks in results.json:
#   - the app picks the X11 overlay, X11 window capture of the game (a source
#     that excludes the overlay) and the XGrabKey hotkey provider by itself;
#   - the game's line is translated and drawn (subtitle bar, then in place
#     over the line);
#   - the toggle-arrange hotkey, typed with xdotool, enters and leaves
#     Arrange; the game keeps the focus and never gets the hotkey's key;
#   - pause stops reading (the game's next line is not read), resume reads it;
#   - OCR never reads the overlay's own drawing: no OCR result holds the
#     English drawn over the line, and the read after resume is the game's
#     Japanese while the screen showed the earlier English over it.
set -uo pipefail
comp=openbox
disp=${1:?display}; out=${2:?out dir}
source "$(dirname "$0")/lib.sh"
bin=${IWR_X11_E2E_BIN:-$bin}
mkdir -p "$state/work" "$state/config" "$state/data" "$state/cache"
rt=$(iwr_rt_dir "$disp") || exit 1
xwininfo -display ":$disp" -root >/dev/null 2>&1 && { echo "display :$disp is in use" >&2; exit 2; }
rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
for b in iwannaread iwr-stimulus iwr-x11-probe; do
  [ -x "$bin/$b" ] || { echo "build $b first" >&2; exit 2; }
done

# A private environment: never the live session.
unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data XDG_CACHE_HOME=$state/cache
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/system_bus_socket
export RUST_LOG=${RUST_LOG:-info}
use_wl_input=0
pids=()
e2e_cleanup() {
  local p
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  for p in "${pids[@]}"; do kill -9 "$p" 2>/dev/null; done
  "$root/scripts/x11/session.sh" stop "$state"
}
trap e2e_cleanup EXIT
cat /proc/loadavg >"$out/loadavg.txt"

"$root/scripts/x11/session.sh" start "$disp" "$state" openbox 1280x800 96 || exit 2
# shellcheck disable=SC1091
source "$state/env"
# Hotkeys on: the app picks XGrabKey on an X11 session with no portal.
export IWR_XVFB_DISPLAY=$DISPLAY IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwannaread.sock
export IWR_NO_SETUP=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
dbus-daemon --config-file="$root/scripts/nested/dbus-session.conf" --nofork --print-address=3 \
  3>"$state/bus" >/dev/null 2>&1 &
pids+=($!)
for _ in $(seq 50); do [ -s "$state/bus" ] && break; sleep 0.1; done
export DBUS_SESSION_BUS_ADDRESS=$(head -n1 "$state/bus")
"${IWR_PICOM:-picom}" --backend xrender --config /dev/null >"$state/picom.log" 2>&1 &
pids+=($!)
sleep 2

shot() { import -window root "$out/$1"; }
work=$state/work
latin='[A-Za-z]{3}'
# What the overlay shows: the in-place blocks, else the subtitle text.
shown() { status | jq -r '([.blocks[]?.text] | join(" ")) as $b | if $b != "" then $b else (.text // "") end'; }
# Waits up to $1 half-seconds for `shown` to hold Latin text other than $2,
# then for it to stop changing (the translation streams in).
wait_shown() {
  local got="" now i
  for i in $(seq "$1"); do
    got=$(shown 2>/dev/null)
    [[ "$got" =~ $latin ]] && { [ -z "$2" ] || [ "$got" != "$2" ]; } && break
    got=""; kill -0 "$app" 2>/dev/null || break
    sleep 0.5
  done
  for i in $(seq 30); do
    [ -n "$got" ] || break
    sleep 1; now=$(shown 2>/dev/null)
    [ "$now" = "$got" ] && break
    got=$now
  done
  echo "$got"
}
events_since() { tail -n +"$(($1 + 1))" "$out/pipeline.jsonl"; }

# The game: fullscreen, focused, a three-line script (Space shows the next).
printf '葵\t今日は雨が降っています\n陽斗\t駅前の本屋に寄りたい\n葵\t明日は晴れるといいね\n' >"$work/script.tsv"
"$bin/iwr-stimulus" --fullscreen --cjk-font --title iwr-game --script "$work/script.tsv" \
  --log "$work/game.jsonl" >"$state/game.log" 2>&1 &
pids+=($!)
game=""
for _ in $(seq 150); do
  game=$(xdotool search --name '^iwr-game$' 2>/dev/null | head -n1)
  if [ -n "$game" ] && xwininfo -id "$game" 2>/dev/null | grep -q 'Width: 1280' \
    && grep -q '"focused":true' "$work/game.jsonl" 2>/dev/null \
    && [ "$(import -window root -crop 64x64+600+300 +repage png:- 2>/dev/null | magick png:- -format '%[fx:int(1000*mean)]' info:)" -gt 50 ]; then
    break
  fi
  sleep 0.2
done
sleep 0.5
game=$(printf '%#x' "$game")
echo "game window: $game" >"$out/game-window.txt"
shot 00-game-alone.png

"$bin/iwannaread" run --window iwr-game --translator "${IWR_X11_E2E_TRANSLATOR:-opus-mt}" --tm off \
  --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl" >"$out/app.log" 2>&1 &
app=$!; pids+=($app)
for _ in $(seq 300); do ctl status >/dev/null 2>&1 && break; kill -0 "$app" 2>/dev/null || break; sleep 0.2; done
check "the app reports the x11 overlay backend" test "$(status | jq -r .backend)" = x11
# Without the app there is nothing to test (missing models: IWR_MODELS_DIR).
if [ "$fail" = 1 ]; then tail -n 3 "$out/app.log" >&2; e2e_finish "\"display\":$disp,\"mode\":\"run-window\""; fi

# 1. The line, translated, in the subtitle bar.
first=$(wait_shown 240 "")
echo "line 1 shown: $first" | tee "$out/translations.txt"
check "capture: X11 window capture of the game, a source that excludes the overlay" \
  jq -se 'any(.[]; .event == "capture_started" and .backend == "x11" and .source == "window"
    and .excludes_overlays == true and .window.title == "iwr-game")' "$out/pipeline.jsonl"
check "line 1 read exactly (今日は雨が降っています)" \
  jq -se 'any(.[]; .event == "line_found" and .text == "今日は雨が降っています")' "$out/pipeline.jsonl"
check "line 1's translation is drawn in the subtitle bar" test -n "$first"
xdotool mousemove 5 5; sleep 0.5
shot 01-subtitle.png

# 2. The hotkey: the app's own trigger for toggle-arrange, from its log.
log=$(sed 's/\x1b\[[0-9;]*m//g' "$out/app.log")
grep -E 'hotkeys provider|hotkey id=' <<<"$log" >"$out/hotkeys.log"
check "hotkeys: the app picked the XGrabKey provider" grep -q 'provider="x11-xgrabkey"' "$out/hotkeys.log"
trigger=$(sed -n 's/.*hotkey id=toggle-arrange how=\([^ ]*\).*/\1/p' "$out/hotkeys.log" | head -n1)
xkey=$(tr 'A-Z' 'a-z' <<<"$trigger")
echo "toggle-arrange: $trigger (xdotool key $xkey)" | tee -a "$out/hotkeys.log"
check "hotkeys: toggle-arrange has a key" test -n "$trigger"
base=${xkey##*+}
keys_of() { jq -r 'select(.event == "key_press") | .key' "$work/game.jsonl" | grep -cxF "Character(\"$base\")"; }
k0=$(keys_of)
xdotool key "$xkey"
for _ in $(seq 50); do [ "$(status | jq -r .mode)" = arrange ] && break; sleep 0.1; done
check "hotkey ($trigger) enters Arrange" test "$(status | jq -r .mode)" = arrange
xdotool mousemove 5 5; sleep 0.5
shot 02-hotkey-arrange.png
xdotool key "$xkey"
for _ in $(seq 50); do [ "$(status | jq -r .mode)" = reading ] && break; sleep 0.1; done
check "hotkey ($trigger) again goes back to Reading" test "$(status | jq -r .mode)" = reading
check "the game never got the hotkey's key ($base)" test "$(keys_of)" = "$k0"
check "the game kept the focus through the hotkeys" test "$(printf '%#x' "$(xdotool getwindowfocus)")" = "$game"

# 3. In place: the area is the dialogue box (logical = root pixels at 96
# dpi); the translation is drawn over the Japanese line.
ctl area 64 560 1152 200 in-place >/dev/null
inplace=""
for _ in $(seq 120); do
  inplace=$(status | jq -r '[.blocks[]?.text] | join(" ")')
  [[ "$inplace" =~ $latin ]] && break; inplace=""; sleep 0.5
done
echo "line 1 in place: $inplace" | tee -a "$out/translations.txt"
check "in place: line 1's translation is drawn over the line" test -n "$inplace"
xdotool mousemove 5 5; sleep 0.8
shot 03-in-place.png
status | jq '{display, area, blocks: [.blocks[]? | {text, rect, original}]}' >"$out/in-place-blocks.json"
# Where the Japanese line was, the screen now shows the overlay's drawing.
rmse() { magick compare -metric RMSE <(magick "$1" -crop "$3" +repage png:-) <(magick "$2" -crop "$3" +repage png:-) null: 2>&1 \
  | sed -n 's/.*(\([0-9.e-]*\)).*/\1/p'; }
r=$(rmse "$out/00-game-alone.png" "$out/03-in-place.png" 400x60+76+600)
echo "line area 400x60+76+600: RMSE game vs in place $r" | tee -a "$out/pixels.txt"
check "in place: the screen over the line changed (RMSE > 0.05)" awk -v r="$r" 'BEGIN { exit !(r > 0.05) }'

# 4. Pause: the game's next line is not read; resume reads it.
n0=$(wc -l <"$out/pipeline.jsonl")
ctl pause >/dev/null
for _ in $(seq 50); do [ "$(status | jq -r .paused)" = true ] && break; sleep 0.1; done
check "pause: the overlay reports paused" test "$(status | jq -r .paused)" = true
xdotool key space
for _ in $(seq 50); do grep -q '"n":1' "$work/game.jsonl" && break; sleep 0.1; done
check "the game shows line 2" grep -q '"text":"駅前の本屋に寄りたい"' "$work/game.jsonl"
sleep 8
events_since "$n0" | jq -c '{event}' | sort | uniq -c >"$out/paused-events.txt"
check "pause: nothing was read or translated in 8 s" \
  test "$(events_since "$n0" | jq -s '[.[] | select(.event == "ocr" or .event == "line_found" or .event == "translation")] | length')" = 0
check "pause: the overlay still shows line 1's translation" bash -c '[ -n "$1" ] && [ "$1" = "$2" ]' _ "$(status | jq -r '[.blocks[]?.text] | join(" ")')" "$inplace"
xdotool mousemove 5 5; sleep 0.5
shot 04-paused.png
n1=$(wc -l <"$out/pipeline.jsonl")
ctl resume >/dev/null
second=""
for _ in $(seq 120); do
  second=$(status | jq -r '[.blocks[]?.text] | join(" ")')
  [[ "$second" =~ $latin ]] && [ "$second" != "$inplace" ] && break; second=""; sleep 0.5
done
sleep 2; second=$(status | jq -r '[.blocks[]?.text] | join(" ")')
echo "line 2 in place: $second" | tee -a "$out/translations.txt"
check "resume: line 2's translation replaces line 1's" bash -c '[[ "$1" =~ [A-Za-z]{3} && "$1" != "$2" ]]' _ "$second" "$inplace"
xdotool mousemove 5 5; sleep 0.5
shot 05-resumed.png

# 5. The overlay's drawing is never read: through window capture OCR sees the
# game's own pixels. 04-paused.png is the screen when reading resumed:
# line 1's English over the place of line 2.
jq -c 'select(.event == "ocr") | [.lines[].text]' "$out/pipeline.jsonl" >"$out/ocr-lines.jsonl"
check "OCR ran at least twice (line 1, line 2)" test "$(wc -l <"$out/ocr-lines.jsonl")" -ge 2
check "no OCR result holds Latin text (the overlay's English is never read)" \
  test "$(jq -r '.[]' "$out/ocr-lines.jsonl" | grep -cE "$latin")" = 0
check "the first read after resume is line 2 exactly, the game's Japanese, not the English on screen there" \
  bash -c "tail -n +$((n1 + 1)) '$out/pipeline.jsonl' | jq -se '[.[] | select(.event == \"ocr\")][0].lines | map(.text) | index(\"駅前の本屋に寄りたい\") != null'"

check "the game kept the focus to the end" test "$(printf '%#x' "$(xdotool getwindowfocus)")" = "$game"
ctl quit >/dev/null 2>&1
for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
check "no panic" test -z "$(grep -l panicked "$out/app.log")"
cp "$work/game.jsonl" "$out/game.jsonl"
kill "${pids[2]}" 2>/dev/null   # the stimulus (after Xvfb's dbus and picom)

# 6. A mini game (iwr-novel, autoplay, fullscreen) read in the default
# subtitle mode. Its box holds English quick-menu labels on purpose, so the
# test is that no OCR result holds any translation the overlay drew.
if [ -x "$bin/iwr-novel" ] && [ -z "${IWR_X11_E2E_NO_NOVEL:-}" ]; then
  "$bin/iwr-novel" --fullscreen --title "Novel X11" --autoplay --hold 6000 --seed 7 \
    --log "$work/novel.jsonl" >"$state/novel.log" 2>&1 &
  pids+=($!)
  for _ in $(seq 100); do xdotool search --name '^Novel X11$' >/dev/null 2>&1 && break; sleep 0.2; done
  sleep 1
  "$bin/iwannaread" run --window "Novel X11" --translator "${IWR_X11_E2E_TRANSLATOR:-opus-mt}" --tm off \
    --log "$out/novel.pipeline.jsonl" --overlay-log "$out/novel.overlay.jsonl" >"$out/novel.app.log" 2>&1 &
  app=$!; pids+=($app)
  # Three translated lines, or two minutes.
  for _ in $(seq 240); do
    [ "$(jq -s '[.[] | select(.event == "translation")] | length' "$out/novel.pipeline.jsonl" 2>/dev/null || echo 0)" -ge 3 ] && break
    kill -0 "$app" 2>/dev/null || break; sleep 0.5
  done
  sleep 1
  xdotool mousemove 5 5; sleep 0.3
  shot 06-novel.png
  jq -r 'select(.event == "translation") | .text' "$out/novel.pipeline.jsonl" >"$out/novel-translations.txt"
  jq -c 'select(.event == "ocr") | [.lines[].text]' "$out/novel.pipeline.jsonl" >"$out/novel-ocr-lines.jsonl"
  check "mini game: X11 window capture of iwr-novel" \
    jq -se 'any(.[]; .event == "capture_started" and .backend == "x11" and .source == "window" and .window.title == "Novel X11")' \
    "$out/novel.pipeline.jsonl"
  check "mini game: at least 3 lines translated" test "$(grep -c . "$out/novel-translations.txt")" -ge 3
  check "mini game: a translation is drawn (status text)" bash -c '[[ "$1" =~ [A-Za-z]{3} ]]' _ "$(shown)"
  # Any OCR line containing a translation's first 12 characters would be the
  # overlay read back.
  check "mini game: no OCR line holds a translation the overlay drew" \
    test "$(jq -rn --rawfile t "$out/novel-translations.txt" --slurpfile o "$out/novel-ocr-lines.jsonl" \
      '[$t | split("\n")[] | select(length >= 12) | .[0:12]] as $tr
       | [$o[][] | . as $l | $tr[] | select(. as $p | $l | contains($p))] | length')" = 0
  ctl quit >/dev/null 2>&1
  for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
  check "mini game: no panic" test -z "$(grep -l panicked "$out/novel.app.log")"
  cp "$work/novel.jsonl" "$out/novel.jsonl"
fi
sed 's/\x1b\[[0-9;]*m//g' "$out/app.log" | grep -E 'x11 (backend|window|input region)|alpha mode|hotkey' >"$out/backend.log" || true
cat /proc/loadavg >>"$out/loadavg.txt"
e2e_finish "\"display\":$disp,\"mode\":\"run-window\",\"translator\":\"${IWR_X11_E2E_TRANSLATOR:-opus-mt}\""
