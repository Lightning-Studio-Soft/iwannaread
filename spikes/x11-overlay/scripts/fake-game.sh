#!/usr/bin/env bash
# The "game" for spike S1: run inside `foot --fullscreen`, a Wayland-native
# client. It paints a recognisable pattern (again on every resize, e.g. after a
# monitor scale change), turns on xterm mouse reporting (1000 + SGR 1006) and
# focus reporting (1004), and records every input byte foot sends to the log.
# decode-game-log.sh turns the log into readable lines:
#   ESC [ < b ; col ; row M/m   button press/release at a cell (1-based)
#   ESC [ I / ESC [ O           keyboard focus in / out
#   plain bytes                 keys typed while foot has keyboard focus
# "<log>.size" holds "rows cols draws" after each paint.
#   scripts/fake-game.sh <log-file>
set -eu
log=${1:?log file}
draws=0

draw() {
  local rows cols r c band bg line out=""
  read -r rows cols <<<"$(stty size)"
  out+=$'\033[?25l\033[2J\033[H'
  for ((r = 1; r <= rows; r++)); do
    printf -v line '\033[%d;1H' "$r" # raw mode: no \n -> \r\n translation
    band=$(((r - 1) / 4 % 6))
    for ((c = 0; c < cols; c += 8)); do
      # 8-column blocks in a checkerboard of two colours per band.
      if (((c / 8 + (r - 1) / 4) % 2 == 0)); then bg=$((22 + band * 36)); else bg=$((17 + band * 6)); fi
      printf -v line '%s\033[48;5;%dm        ' "$line" "$bg"
    done
    out+="$line"$'\033[0m'
  done
  out+=$'\033[2;3H\033[1;97;40m FAKE GAME: foot --fullscreen (Wayland). Clicks and focus changes are logged. \033[0m'
  printf '%s' "$out"
  draws=$((draws + 1))
  echo "$rows $cols $draws" >"$log.size"
}

# Wait for the fullscreen configure to land (the first size is the 80x24 default).
prev=""
for _ in $(seq 1 50); do
  cur=$(stty size)
  if [ "$cur" = "$prev" ] && [ "$cur" != "24 80" ]; then break; fi
  prev=$cur
  sleep 0.1
done
stty raw -echo
draw
printf '\033[?1000h\033[?1006h\033[?1004h'
: >"$log"
# Record input in the background (explicit <&0: a non-interactive shell would
# otherwise give a background job /dev/null as stdin) and repaint on resize.
cat <&0 >"$log" &
recorder=$! # keep it: the process substitution in draw() resets $!
trap draw WINCH
while kill -0 "$recorder" 2>/dev/null; do wait "$recorder" || true; done
