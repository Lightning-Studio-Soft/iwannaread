#!/bin/bash
# `iwannaread run` end to end on macOS (docs/phase4/app-macos.md). It runs
# INSIDE the S6 runner app (spikes/appkit-overlay/harness/Runner.swift), started
# by scripts/mac/run-e2e.sh through `open`, so screen capture, injected input
# and Input Monitoring use the runner's grants. Never run it from an SSH shell.
#
#   run-e2e-scenario.sh <out-dir> <repo> <parts>
#
# <parts> is a comma list of: main (the app from a terminal, over the test
# visual novel), finder (the app as a bundle started the way Finder starts it,
# with no privacy grant at all), fresh (a first start that downloads the models,
# then Local AI and the file chooser).
#
# Nothing here answers or raises a macOS permission prompt. Every click goes
# through the runner's guard (the topmost window under the point must be the
# test's own) and every key needs a test app to be frontmost. The person's
# settings are set aside and put back.
set -uo pipefail
OUT=${1:?out dir}
REPO=${2:?repo}
PARTS=,${3:-main,finder,fresh},
R=${RUNNER:?run me through the runner app}
IWR=$REPO/target/release/iwannaread
KEY=$REPO/target/release/examples/mac_platform_probe
ORT=$REPO/.cache/ort/pkg/runtimes/osx-arm64/native
CFG="$HOME/Library/Application Support/iwannaread"
LOGDIR=$HOME/Library/Logs/iwannaread
KEEP=$OUT/../keep # the Local AI model between runs (1.1 GB)
mkdir -p "$OUT" "$KEEP"
RES=$OUT/results.jsonl
: >"$RES"
exec >>"$OUT/run.log" 2>&1
T0=$(date +%s)
say() { echo "[$(date +%H:%M:%S)] $*"; }
info() { jq -cn --arg t "$*" '{kind:"info",text:$t}' >>"$RES"; say "INFO $*"; }
load() { sysctl -n vm.loadavg; }
check() { # name command...: passes when the command succeeds
    local name=$1 pass=false
    shift
    "$@" >/dev/null && pass=true
    jq -cn --arg c "$name" --argjson p $pass '{kind:"check",check:$c,pass:$p}' >>"$RES"
    say "CHECK $pass $name"
    [ $pass = true ]
}
within() { # seconds command...: until it succeeds
    local end=$(($(date +%s) + $1))
    shift
    while (($(date +%s) <= end)); do "$@" >/dev/null 2>&1 && return 0; sleep 0.1; done
    say "timed out: $*"
    return 1
}
part() { [[ $PARTS == *,$1,* ]]; }

# --- preflight ----------------------------------------------------------------
"$R" preflight | jq -c '{screen_capture, post_event, locked}' >"$OUT/preflight.json"
if [ "$(jq .locked "$OUT/preflight.json")" != false ]; then echo blocked-locked >"$OUT/status"; exit 4; fi
if ! jq -e '.post_event and .screen_capture' "$OUT/preflight.json" >/dev/null; then echo blocked-permissions >"$OUT/status"; exit 5; fi
if pgrep -x iwannaread >/dev/null || pgrep -x llama-server >/dev/null; then echo blocked-running >"$OUT/status"; exit 6; fi
[ -x "$IWR" ] && [ -x "$KEY" ] || { echo blocked-build >"$OUT/status"; exit 7; }
echo running >"$OUT/status"
{ sw_vers; uname -srm; sysctl -n machdep.cpu.brand_string hw.ncpu; } >"$OUT/env.txt"
info "load at the start: $(load)"

# The person's frontmost app and pointer come back at the end; the app's name
# never goes into a file that leaves the Mac.
FRONT0=$("$R" frontmost | jq -r .bundle)
MOUSE0=$("$R" mouse)
DOCKPID=$(pgrep -x Dock | head -1)
DOCKPID=${DOCKPID:-0}

# --- the person's settings, set aside -------------------------------------------
SAVED=$OUT/../saved-settings
if [ -e "$SAVED" ]; then say "an earlier run left $SAVED: put it back first"; echo blocked-saved-settings >"$OUT/status"; exit 8; fi
mkdir -p "$SAVED" "$CFG"
for f in "$CFG"/*; do
    [ -e "$f" ] && [ "$(basename "$f")" != models ] && mv "$f" "$SAVED/"
done
LOGS0=$([ -e "$LOGDIR" ] && echo yes || echo no)
[ "$LOGS0" = yes ] && mv "$LOGDIR" "$SAVED/.logs"

APID="" GPID="" BUNDLE="" BPID=""
FRESHBIN=$HOME/iwannaread-phase0/fresh-app
# Only what the test's own app saved: the person's files are in $SAVED by now.
clear_settings() {
    local f
    [ -d "$SAVED" ] || return 1
    for f in "$CFG"/*; do
        [ -e "$f" ] && [ "$(basename "$f")" != models ] && rm -rf "$f"
    done
}
gone() { ! kill -0 "$1" 2>/dev/null; }
stop_app() {
    [ -n "$APID" ] || return 0
    "$IWR" ctl quit >/dev/null 2>&1
    within 10 gone "$APID" || kill "$APID" 2>/dev/null
    APID=
}
redact() { # UUIDs and the home folder, in every text file that leaves the Mac
    local f
    for f in "$OUT"/*.json "$OUT"/*.jsonl "$OUT"/*.log "$OUT"/*.txt; do
        [ -f "$f" ] && sed -i '' -E "s#$HOME#~#g; s#/(private/)?var/folders/[^\" ]*#TMPDIR#g; s/[0-9A-Fa-f]{8}(-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}/uuid/g; s#(https?://)[0-9.]+(:[0-9]+)#\1HOST\2#g" "$f"
    done
}
cleanup() {
    say cleanup
    stop_app
    [ -n "$GPID" ] && kill "$GPID" 2>/dev/null
    backdrop_off
    [ -n "$BUNDLE" ] && rm -rf "$BUNDLE"
    rm -rf "$FRESHBIN"
    clear_settings
    for f in "$SAVED"/*; do [ -e "$f" ] && mv "$f" "$CFG/"; done
    rm -rf "$LOGDIR"
    [ -d "$SAVED/.logs" ] && mv "$SAVED/.logs" "$LOGDIR"
    rmdir "$SAVED" || say "left in saved-settings: $(ls -A "$SAVED" | wc -l)"
    "$R" warp "$(jq .x <<<"$MOUSE0")" "$(jq .y <<<"$MOUSE0")" >/dev/null
    [ -n "$FRONT0" ] && [ "$FRONT0" != com.apple.loginwindow ] && open -b "$FRONT0"
    jq -s '{checks: map(select(.kind=="check")) | length, failed: map(select(.kind=="check" and .pass != true) | .check)}' "$RES" >"$OUT/summary.json"
    [ "$(cat "$OUT/status")" = running ] && echo "done" >"$OUT/status"
    say "done in $(($(date +%s) - T0)) s"
    redact
}
trap cleanup EXIT
trap 'exit 1' INT TERM

export IWR_FONT_REGULAR=$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Regular.ttc
export IWR_FONT_BOLD=$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Bold.ttc
export RUST_LOG=info,wgpu_core=warn,wgpu_hal=warn,naga=warn
# ONNX Runtime for the app started from here. Exported by this bash: macOS drops
# DYLD_* when a system binary is started, so nothing may sit in between.
export DYLD_LIBRARY_PATH=$ORT

# --- helpers --------------------------------------------------------------------
status() { "$IWR" ctl status 2>/dev/null; }
S() { status | jq -c "$@"; }
is() { status | jq -e "$@" >/dev/null; } # a jq filter true on ctl status
front() { "$R" frontmost | jq .pid; }
front_is() { [ "$(front)" = "$1" ]; }
n() { [ -f "$1" ] && jq -s --arg e "$2" 'map(select(.event == $e)) | length' "$1" || echo 0; }
more() { [ "$(n "$1" "$2")" -gt "$3" ]; } # more FILE EVENT COUNT
game_lines() { jq -s 'map(select((.event == "text_complete" or (.event == "text_shown" and .complete)) and .kind == "dialogue")) | length' "$OUT/game.jsonl"; }
more_lines() { [ "$(game_lines)" -gt "$1" ]; }
game_screen() { jq -s -r 'map(select(.event == "screen")) | last | .screen' "$OUT/game.jsonl"; }
click() { # x y pid: a guarded click
    "$R" click "$1" "$2" --expect "$3" --skip "$DOCKPID${APID:+,$APID}" >>"$OUT/clicks.jsonl"
}
click_app() { "$R" click "$1" "$2" --expect "$APID" --skip "$DOCKPID" >>"$OUT/clicks.jsonl"; }
key() { # code[,flags] pid: only while that process is frontmost
    local k=$1 p=$2
    shift 2
    "$KEY" --post "$k" --front "$p" "$@" | tee -a "$OUT/keys.jsonl" | jq -e '.event == "posted"' >/dev/null
}
shot() { # name x,y,w,h window|sheet
    screencapture -x -R"$2" "$OUT/$1.png"
    printf '%s\t%s\t%s\n' "$1" "${3:-window}" "$2" >>"$OUT/shots.tsv"
}
park() { "$R" move $((GX + GW - 24)) $((GY + 50)) >/dev/null; }
# Plain panels of the test's own around the game's window (backdrop.swift): a
# see-through bar outside the window then blurs them, not another app's window.
backdrop_off() { [ -n "$BPID" ] && kill "$BPID" 2>/dev/null; BPID=; }
backdrop_on() {
    backdrop_off
    [ -x "$BACKDROP" ] || { info "no backdrop: backdrop.swift did not build"; return 0; }
    "$BACKDROP" "$GX,$GY,$GW,$GH" >"$OUT/backdrop.log" 2>&1 &
    BPID=$!
    if within 5 grep -q '"backdrop"' "$OUT/backdrop.log"; then info "backdrop: $(cat "$OUT/backdrop.log")"
    else info "the backdrop did not start: $(cat "$OUT/backdrop.log")"; fi
}
game_shot() { park; sleep 0.4; shot "$1" "$GX,$GY,$GW,$GH"; }
sheet_rect() { S -r '.settings_rect | [.x,.y,.width,.height] | map(floor) | join(",")'; }
# The sheet keeps out of the menu bar and the Dock, so its window can sit a
# little away from settings_rect: use the window itself.
sheet_window() { "$R" windows --pids "$APID" | jq -r '[.[] | select(.layer == 1002)][0].bounds // empty | map(floor) | join(",")'; }
sheet_shown() { [ -n "$(sheet_window)" ]; }
sheet_shot() { sleep 0.8; shot "$1" "$(sheet_window)" sheet; }
# A click gives a sheet the keyboard, Escape closes it. The app is an accessory
# (no Dock icon), so macOS may go on naming the game as the frontmost app while
# the sheet is key: the app's log says who has the keyboard.
plain() { sed $'s/\x1b\\[[0-9;]*m//g' "$1"; }
sheet_has_keys() { plain "$1" | grep 'appkit key status' | tail -1 | grep -q 'role=Sheet key=true'; }
tray_chosen() { plain "$OUT/app.log" | grep -q 'tray item chosen'; }
# AppKit's rectangle: (x, y, width, height), the menu bar at the top of the screen.
tray_placed() { plain "$OUT/app.log" | grep 'tray item chosen' | grep -Eq 'rect=Some\(\([1-9][0-9.]*, [1-9][0-9.]*, [1-9][0-9.]*, [1-9][0-9.]*\)\)'; }
close_sheet() { # what app-log
    local x y w h
    IFS=, read -r x y w h <<<"$(sheet_window)"
    click_app $((x + w / 2)) $((y + 12))
    check "a click on $1 gives it the keyboard" within 3 sheet_has_keys "$2"
    if key 0x35 "$APID"; then info "Escape posted with the app frontmost"
    elif [ -n "$GPID" ] && key 0x35 "$GPID"; then info "Escape posted with the game still named frontmost"; fi
    check "Escape closes $1" within 5 is '.settings_open | not'
}
# Scrolls the open Settings sheet down until a widget of ctl status's
# settings_fields shows, with room below it for a line that appears. A status
# measures again, so its answer is one status late: ask twice.
scroll_settings_to() { # field
    local x y w h
    IFS=, read -r x y w h <<<"$(sheet_window)"
    "$R" move $((x + w / 2)) $((y + h * 6 / 10)) >/dev/null
    for _ in $(seq 40); do
        S >/dev/null
        sleep 0.2
        is ".settings_rect as \$r | .settings_fields.$1 as \$f | \$f != null and \$f.height >= 8 and \$f.y >= \$r.y and \$f.y + \$f.height <= \$r.y + \$r.height - 160" && return 0
        "$TYPE" --wheel -3 --expect-over "$APID" >/dev/null || return 1
    done
    return 1
}
translations() { n "$PLOG" translation; }
advance() { # yes|no [x y]: one click (a key at a choice); yes = wait for its translation
    local l0 t0
    l0=$(game_lines)
    t0=$(translations)
    [ "$(game_screen)" = choice ] || click "${2:-$CX}" "${3:-$CY}" "$GPID" || return 1
    within 10 line_or_choice "$l0" || return 1
    if ! more_lines "$l0"; then
        key 0x12 "$GPID"
        within 10 more_lines "$l0" || return 1
    fi
    [ "$1" = yes ] || return 0
    within 60 more "$PLOG" translation "$t0" && sleep 0.7
}
line_or_choice() { more_lines "$1" || [ "$(game_screen)" = choice ]; }
# Past the story's one choice, so that the next press brings a line.
past_choice() {
    jq -s -e 'map(select(.event == "text_complete" and .kind == "dialogue")) | last | .text | test("どうする")' "$OUT/game.jsonl" >/dev/null && advance yes
}
refocus() { front_is "$GPID" || { click $((GX + GW / 2)) $((GY + 12)) "$GPID"; within 3 front_is "$GPID"; }; }

start_game() {
    "$REPO/target/release/iwr-novel" --title GAME-NOVEL --size 1120x700 --position 190,80 --cps 60 \
        --font "$IWR_FONT_REGULAR" --log "$OUT/game.jsonl" 2>"$OUT/game.log" &
    GPID=$!
    within 20 more "$OUT/game.jsonl" text_shown 0
    sleep 1.5
    IFS=, read -r GX GY GW GH <<<"$("$R" windows --pids "$GPID" | jq -r '[.[] | select(.layer == 0)][0].bounds | map(floor) | join(",")')"
    TB=$((GH - 700)) # the title bar
    CX=$((GX + GW / 2)); CY=$((GY + TB + 210))
    info "game window $GX,$GY ${GW}x$GH, title bar $TB"
    backdrop_on
    front_is "$GPID" || click $((GX + GW / 2)) $((GY + 12)) "$GPID"
    within 3 front_is "$GPID"
}

# --- main: the app from a terminal, over the test visual novel --------------------
main_part() {
    local s t0 l0 p0 ok b x y w h
    PLOG=$OUT/pipeline.jsonl
    OLOG=$OUT/overlay.jsonl
    export IWR_CONTROL_SOCKET=$OUT/../app.sock
    start_game || { info "the test game did not come to the front"; return 1; }
    check "the game is the frontmost app" front_is "$GPID"
    # Past the chapter card, to the first line.
    l0=$(game_lines)
    click "$CX" "$CY" "$GPID"
    within 10 more_lines "$l0"
    game_shot 00-game-only

    (
        export IWR_NO_SETUP=1 IWR_DEBUG_EVENTS="file:$OUT/events.jsonl" IWR_APPKIT_SHOW_IN_CAPTURE=1 IWR_PHONE_BIND=127.0.0.1:0 IWR_TRAY_TEST="$OUT/tray-go"
        exec "$IWR" run --window GAME-NOVEL --translator opus-mt --tm "$OUT/tm.sqlite" --max-fps 30 \
            --log "$PLOG" --overlay-log "$OLOG" 2>"$OUT/app.log"
    ) &
    APID=$!
    check "the app answers ctl status" within 60 is true || return 1
    check "it captures the window through ScreenCaptureKit" within 30 jq -s -e \
        'map(select(.event == "capture_started"))[0] | .source == "window" and .backend == "screencapturekit" and .window.title == "GAME-NOVEL"' "$PLOG"
    check "the capture leaves the overlay out" jq -s -e 'map(select(.event == "capture_started"))[0].excludes_overlays' "$PLOG"
    within 90 more "$PLOG" translation 0
    sleep 1.5
    S . >"$OUT/status-first.json"
    check "the first line read is Japanese" jq -s -e 'map(select(.event == "line_found"))[0].text | test("[぀-ヿ一-鿿]")' "$PLOG"
    check "it is translated offline by OPUS-MT" jq -s -e 'map(select(.event == "translation"))[0] | (.translator | test("opus")) and (.text | test("[A-Za-z]{3,}"))' "$PLOG"
    check "the overlay shows that translation" jq -e --arg t "$(jq -s -r 'map(select(.event == "translation"))[0].text' "$PLOG")" '.text | contains($t)' "$OUT/status-first.json"
    check "the overlay runs on the appkit backend" jq -e '.backend == "appkit"' "$OUT/status-first.json"
    # It starts centred at the bottom of the game's screen, as on every system;
    # the desktop shows there, so it goes over the game's window for the rest.
    check "the subtitle bar opens at the bottom of the game's screen" jq -e '.outputs[0][1] as $o | .panel | .x >= $o.x and .x + .width <= $o.x + $o.width and .y > $o.y + $o.height / 2 and .y + .height <= $o.y + $o.height and ((.x + .width / 2) - ($o.x + $o.width / 2) | fabs) <= 1' "$OUT/status-first.json"
    "$IWR" ctl move $((GX + 80)) $((GY + TB + 300)) >/dev/null
    check "ctl move puts it over the game's window" within 3 is ".panel | .x >= $GX and .y >= $GY and .x + .width <= $((GX + GW)) and .y + .height <= $((GY + GH))"
    check "Screen Recording is allowed and nothing asks for it" jq -e '.screen_recording == null' "$OUT/status-first.json"
    check "the app left the game frontmost" front_is "$GPID"
    game_shot 01-first-line

    p0=$(S .pointer_presses)
    ok=0
    for _ in 1 2 3 4 5 6; do advance yes && ok=$((ok + 1)); done
    info "clicks on the game whose new line was translated: $ok of 6"
    check "each of 6 clicks on the game brought a line that was translated" [ "$ok" = 6 ]
    game_shot 02-after-clicks
    # On the translation itself, away from its grip.
    read -r x y < <(S -r '.panel | [.x + .width * 0.3, .y + .height * 0.6] | map(floor) | @tsv')
    check "a click on the translation goes through to the game" advance yes "$x" "$y"
    check "the overlay got none of these clicks" is ".pointer_presses == $p0 and .key_presses == 0"
    check "the game is still frontmost" front_is "$GPID"

    # The hotkey: Control+Shift+A with the game focused.
    key 0x00,0x060000 "$GPID" --modkeys
    check "Control+Shift+A switches the overlay to Arrange" within 5 is '.mode == "arrange"'
    game_shot 03-arrange-by-hotkey
    key 0x00,0x060000 "$GPID" --modkeys
    check "and again back to Reading" within 5 is '.mode == "reading"'

    # The menu-bar item: the app says where it is and chooses it itself. No
    # click: the menu bar is the system's, and what looks like a new item there
    # may be macOS's own screen-recording sign.
    touch "$OUT/tray-go"
    within 5 tray_chosen
    info "the menu-bar item: $(plain "$OUT/app.log" | grep 'tray item chosen' | sed 's/.*chosen by the test//')"
    check "the menu-bar item has a place in the menu bar" tray_placed
    check "choosing it switches to Arrange" within 5 is '.mode == "arrange"'
    "$IWR" ctl read >/dev/null
    check "and ctl read goes back" within 5 is '.mode == "reading"'

    # Settings, with "Choose a model file" from it.
    refocus
    "$IWR" ctl settings >/dev/null
    check "ctl settings opens Settings" within 10 sheet_shown
    sheet_shot 05-settings
    "$IWR" ctl setting local-choose x >/dev/null
    check "Choose a model file opens the system's Open panel" within 15 panel_up
    check "the app goes on answering while the panel is open" is .settings_open
    sleep 1
    key 0x35 "$APID"
    check "Escape closes the panel" within 5 panel_down
    check "and no model was chosen" [ "$(n "$OLOG" local_ai_choice)" = 0 ]
    close_sheet "the Settings sheet" "$OUT/app.log"
    check "after it closes the game is frontmost again" within 3 front_is "$GPID"

    "$IWR" ctl setup >/dev/null
    check "ctl setup opens the setup sheet" within 10 is '.settings_open and .setup_step != null'
    within 5 sheet_shown
    sheet_shot 06-setup
    close_sheet "the setup sheet" "$OUT/app.log"
    check "and the game has the keyboard again" keys_to_game
    refocus

    # The picker, then "Translate here": in place.
    past_choice
    "$IWR" ctl select >/dev/null
    check "ctl select opens the area picker" within 10 is .picking
    x=$((GX + GW / 5)); y=$((GY + TB + 700 * 74 / 100))
    "$R" move "$x" "$y" >/dev/null
    sleep 0.2
    "$R" move $((x + 2)) $((y + 1)) >/dev/null
    sleep 1
    shot 07-picker "$GX,$GY,$GW,$GH"
    click_app $((x + 2)) $((y + 1))
    check "a click on the dialogue selects the block found there" within 5 is '.selection != null and .picker_bar != null'
    shot 08-picker-selected "$GX,$GY,$GW,$GH"
    if read -r x y < <(S -r '.picker_bar | [.x + 40, .y + 23] | map(floor) | @tsv'); then click_app "$x" "$y"; fi
    check "Translate here sets the area and shows it in place" within 10 is '(.picking | not) and .area != null and .display == "in_place"'
    check "the translated blocks lie over the game's text" within 60 is \
        '.area as $a | [.blocks[] | select(.text != "")] | length > 0 and all(.rect | .x >= $a.x - 8 and .y >= $a.y - 8 and .x + .width <= $a.x + $a.width + 8 and .y + .height <= $a.y + $a.height + 8)'
    sleep 1
    game_shot 09-in-place
    "$IWR" ctl clear-area >/dev/null
    "$IWR" ctl display subtitle >/dev/null
    sleep 1
    refocus

    # The game minimised for 6 s (its N key), with an area shown in place.
    "$IWR" ctl area $((GX + 100)) $((GY + TB + 500)) 700 130 in-place >/dev/null
    check "an area is shown in place before the game is minimised" within 60 is '.display == "in_place" and (.blocks | length) > 0'
    S .area >"$OUT/area-before.json"
    key 0x2D "$GPID"
    check "a minimised game: the bar says so, in plain words" within 5 is \
        '(.unplaced // "" | test("minimised, hidden or closed")) and .badge == .unplaced and .area == null'
    S .unplaced | tee "$OUT/minimised-message.json"
    info "the game was away: $(jq -s -c '[.[] | select(.event == "game_unplaced")] | last | {away, after_ms}' "$PLOG")"
    # The overlay's own window alone: the person's desktop is behind it now.
    b=$("$R" windows --pids "$APID" | jq '[.[] | select(.layer == 1000)][0].number // empty')
    if [ -n "$b" ] && read -r x y w h < <(S -r '.panel | [.x - 20, .y - 10, .width + 40, .height + 20] | map(. * 2 | floor) | @tsv'); then
        screencapture -x -o -l"$b" "$OUT/10-game-minimised.png"
        sips -c "$h" "$w" --cropOffset "$y" "$x" "$OUT/10-game-minimised.png" >/dev/null
    fi
    check "the game's window comes back" within 10 more "$OUT/game.jsonl" restored 0
    check "the message goes, and the area is back in its place" within 5 is --argjson a "$(cat "$OUT/area-before.json")" \
        '.unplaced == null and .badge == null and .area == $a and .display == "in_place"'
    refocus
    past_choice
    check "and the next line is translated" advance yes
    "$IWR" ctl clear-area >/dev/null
    "$IWR" ctl display subtitle >/dev/null
    sleep 1
    refocus

    # The phone view, on loopback only.
    "$IWR" ctl setting phone on >/dev/null
    within 10 is '.phone_url != null'
    s=$(S -r .phone_url)
    check "the phone view serves its page" phone_page "$s"
    "$IWR" ctl setting phone off >/dev/null
    check "and stops when turned off" within 5 is '.phone_url == null'

    # ctl verbs.
    "$IWR" ctl pause >/dev/null
    check "ctl pause pauses" within 3 is .paused
    t0=$(translations)
    advance no
    sleep 3
    check "while paused a new line is not translated" [ "$(translations)" = "$t0" ]
    "$IWR" ctl resume >/dev/null
    check "ctl resume translates the waiting line" within 60 more "$PLOG" translation "$t0"
    "$IWR" ctl toggle >/dev/null
    check "ctl toggle: Arrange" within 5 is '.mode == "arrange"'
    "$IWR" ctl toggle >/dev/null
    check "ctl toggle: Reading" within 5 is '.mode == "reading"'
    "$IWR" ctl peek on >/dev/null
    check "ctl peek on hides the translation" within 5 is .peeking
    "$IWR" ctl peek off >/dev/null
    check "ctl peek off shows it" within 5 is '.peeking | not'

    # Read on press: Return in the game, then a click.
    refocus
    past_choice
    "$IWR" ctl setting read-on presses >/dev/null
    check "read on press watches with a Quartz event tap" within 30 jq -s -e 'map(select(.event == "press_watch")) | last | .watching and .backend == "quartz-event-tap"' "$PLOG"
    info "its note: $(S .press_note)"
    sleep 2
    past_choice
    l0=$(game_lines); t0=$(translations)
    key 0x24 "$GPID"
    check "Return still reaches the game" within 10 more_lines "$l0"
    check "and the app reads on it" within 30 jq -s -e 'any(.event == "trigger" and .from == "key")' "$PLOG"
    check "and translates the line it brought" within 60 more "$PLOG" translation "$t0"
    sleep 1
    past_choice
    check "a click reads the next line too" advance yes
    check "the trigger was the click" jq -s -e 'any(.event == "trigger" and .from == "click")' "$PLOG"
    "$IWR" ctl setting read-on changes >/dev/null
    info "load at the end of the main part: $(load)"

    "$IWR" ctl quit >/dev/null
    check "ctl quit ends the app" within 15 gone "$APID"
    APID=
    check "no iwannaread or llama-server is left" nothing_left
    check "the game is frontmost after it" within 3 front_is "$GPID"
    check "the app logged no panic" no_panic "$OUT/app.log"
}
# F13 does nothing in the game; its log says whether a key arrived.
keys_to_game() {
    local k0
    k0=$(n "$OUT/game.jsonl" input)
    key 0x69 "$GPID"
    within 3 more "$OUT/game.jsonl" input "$k0"
}
no_panic() { ! grep -q panicked "$1"; }
nothing_left() { ! pgrep -x iwannaread && ! pgrep -x llama-server; }
phone_page() { curl -s -m 10 "http://127.0.0.1:$(sed -E 's#^https?://[^:/]+:([0-9]+).*#\1#' <<<"$1")$(sed -E 's#^https?://[^/]+##' <<<"$1")" | grep -qi '<html'; }
# The Open panel: a window of the app above the sheet's level.
panel_rect() { "$R" windows --pids "$APID" | jq -r '[.[] | select(.layer == 1003)][0].bounds // empty | map(floor) | join(",")'; }
panel_up() { [ -n "$(panel_rect)" ]; }
panel_down() { [ -z "$(panel_rect)" ]; }

# --- finder: a bundle started as Finder starts it, with no grant ------------------
# Its own bundle id, so the real one's privacy entries stay untouched.
# Nothing presses its "Ask macOS" button: that would raise macOS's prompt.
finder_part() {
    local pid2 log=$LOGDIR/iwannaread.log
    BUNDLE="$OUT/../bundle/iwannaread run test.app"
    unset IWR_CONTROL_SOCKET
    # A first start: without the settings the main part's app saved.
    clear_settings
    # The test game stays in front, so a key meant for the app can only land in it
    # or in the game.
    [ -n "$GPID" ] || start_game
    refocus
    rm -rf "$BUNDLE"
    mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Frameworks"
    cp "$IWR" "$BUNDLE/Contents/MacOS/iwannaread"
    cp "$ORT/libonnxruntime.dylib" "$BUNDLE/Contents/Frameworks/libonnxruntime.1.dylib"
    cat >"$BUNDLE/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.lightningstudiosoft.iwannaread.runtest</string>
<key>CFBundleName</key><string>iwannaread run test</string>
<key>CFBundleExecutable</key><string>iwannaread</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
<key>LSMinimumSystemVersion</key><string>14.0</string>
</dict></plist>
P
    codesign --force --deep --sign - "$BUNDLE" || return 1
    # 1. No arguments and no environment, exactly as a double click.
    (unset DYLD_LIBRARY_PATH RUST_LOG IWR_FONT_REGULAR IWR_FONT_BOLD; open "$BUNDLE")
    check "a double-clicked bundle runs the app" within 30 finder_app || { tail -20 "$log"; return 1; }
    check "it answers ctl on the default socket" within 60 is true
    check "its working directory is /" [ "$(lsof -a -p "$APID" -d cwd -Fn | sed -n 's/^n//p')" = / ]
    check "its log is in Library/Logs/iwannaread" grep -q . "$log"
    check "the first start opens the setup" within 20 is '.settings_open and .setup_step != null'
    check "ctl status says Screen Recording is missing" within 20 is '.screen_recording != null'
    info "what it says: $(S .screen_recording)"
    stop_app
    check "it quits and leaves nothing" nothing_left

    # 2. The setup again, visible to the captures, up to its permission step.
    finder_open
    # The first start saved its settings, so the setup is asked for.
    "$IWR" ctl setup >/dev/null
    within 20 is '.setup_step != null'
    for _ in 1 2 3 4 5 6; do
        is '.setup_step == "permission"' && break
        [ "$(S -r .setup_step)" = source ] && "$IWR" ctl setting source pc >/dev/null
        "$IWR" ctl setting setup next >/dev/null
        sleep 0.5
    done
    check "the setup has a permission step" is '.setup_step == "permission"'
    sheet_shot 11-finder-setup-permission
    "$IWR" ctl setting setup finish >/dev/null
    # The setup's end asks for a click on the game's window; a right click
    # skips it. Until that step is over the saved settings say the setup is
    # unfinished, and the next start opens it again.
    if within 10 is '.setup_step == "window"'; then
        sleep 0.5
        "$R" move $((GX + GW / 2)) $((GY + GH / 2)) >/dev/null
        sleep 0.3
        "$TYPE" --right-click --expect-over "$APID" >>"$OUT/clicks.jsonl"
    fi
    check "a right click skips the window click, and the setup is saved as finished" \
        within 10 eval '! grep -q "^setup_complete = false" "$CFG/config.toml"'
    sleep 1
    # Read on press is saved, so the next start has its note to say.
    "$IWR" ctl setting display subtitle >/dev/null
    stop_app
    cp "$CFG/config.toml" "$OUT/finder-config.toml" 2>/dev/null
    if grep -q '^read_on' "$CFG/config.toml"; then sed -i '' 's/^read_on.*/read_on = "presses"/' "$CFG/config.toml"
    elif grep -q '^\[advanced\]' "$CFG/config.toml"; then sed -i '' 's/^\[advanced\]/[advanced]\
read_on = "presses"/' "$CFG/config.toml"
    else printf '\n[advanced]\nread_on = "presses"\n' >>"$CFG/config.toml"; fi

    # 3. Set up, but not allowed: Settings opens itself with the sentence.
    finder_open
    check "without Screen Recording Settings opens by itself" within 30 is '.settings_open and .setup_step == null and .screen_recording != null'
    check "read on press says why Enter is not watched" within 10 is '.press_note != null and (.press_note | test("Input Monitoring"))'
    info "what it says: $(S .press_note)"
    sheet_shot 12-finder-no-screen-recording
    close_sheet "Settings without the permission" "$log"
    # Opened again from Finder while it runs.
    open "$BUNDLE"
    check "opening the app again shows Settings" within 10 is .settings_open
    pid2=$(pgrep -x iwannaread)
    check "and starts no second copy" [ "$pid2" = "$APID" ]
    check "nothing asked for a permission" [ "$(grep -c 'asked for Input Monitoring\|screen_recording_asked' "$log")" = 0 ]
    # The quit event macOS sends at log-out.
    "$TERMINATE" "$APID"
    check "macOS's quit event ends it" within 10 gone "$APID"
    APID=
    check "its log has no panic" no_panic "$log"
    cp "$log" "$OUT/finder-app.log"
    rm -rf "$BUNDLE"
}
finder_app() { APID=$(pgrep -x iwannaread) && [ -n "$APID" ]; }
finder_open() {
    (unset DYLD_LIBRARY_PATH; open --env IWR_APPKIT_SHOW_IN_CAPTURE=1 "$BUNDLE")
    within 30 finder_app
    within 60 is true
}

# --- fresh: the first start's downloads, Local AI, the file chooser -----------------
fresh_part() {
    local m=$OUT/../fresh/models l=$OUT/../fresh/llama notice=no child=no end phase prog=no t0 gguf x y w h
    PLOG=$OUT/pipeline-fresh.jsonl
    OLOG=$OUT/overlay-fresh.jsonl
    export IWR_CONTROL_SOCKET=$OUT/../fresh.sock
    rm -rf "$OUT/../fresh" "$FRESHBIN"
    mkdir -p "$m" "$l" "$FRESHBIN"
    # The program looks for .cache/models above itself and its working directory
    # (a developer's copy), so this one runs from outside the checkout.
    cp "$IWR" "$FRESHBIN/iwannaread"
    [ -n "$GPID" ] || start_game
    [ "$(game_screen)" = title_card ] && advance no
    refocus
    t0=$(date +%s)
    (
        # llama.cpp's server at 4 MB/s, so its progress can be seen.
        export IWR_MODELS_DIR=$m IWR_LLAMA_DIR=$l IWR_LLAMA_DOWNLOAD_PACE=4000000 IWR_NO_SETUP=1 IWR_NO_TRAY=1 IWR_NO_HOTKEYS=1 IWR_APPKIT_SHOW_IN_CAPTURE=1
        cd "$FRESHBIN" || exit 1
        exec ./iwannaread run --window GAME-NOVEL --translator opus-mt --tm "$OUT/../fresh/tm.sqlite" --log "$PLOG" --overlay-log "$OLOG" 2>"$OUT/app-fresh.log"
    ) &
    APID=$!
    end=$(($(date +%s) + 900))
    while (($(date +%s) < end)) && ! gone "$APID"; do
        pgrep -f '[i]wannaread download-models' >/dev/null && child=yes
        if [ $notice = no ] && is '.text | test("ownload")'; then
            notice=yes
            info "the notice: $(S -r .text)"
            sleep 1
            # The notice has no game to follow and can sit outside its window:
            # the shot is the notice itself.
            S -r '.panel | [.x, .y, .width, .height] | map(floor) | join(",")' >"$OUT/notice-rect.txt"
            park
            shot 13-download-notice "$(cat "$OUT/notice-rect.txt")" sheet
        fi
        [ $child = yes ] && ! pgrep -f '[i]wannaread download-models' >/dev/null && more "$PLOG" capture_started 0 && break
        sleep 0.3
    done
    info "models ready after $(($(date +%s) - t0)) s: $(ls "$m" | tr '\n' ' ')"
    check "an empty models folder is filled by a download-models child" [ $child = yes ]
    check "a notice says so on the overlay" [ $notice = yes ]
    check "then the app translates the game's line" within 90 more "$PLOG" translation 0

    "$IWR" ctl settings >/dev/null
    "$IWR" ctl setting engine local-ai >/dev/null
    "$IWR" ctl setting local-way managed >/dev/null
    [ -d "$KEEP/hf" ] && mv "$KEEP/hf" "$m/hf" && info "the Local AI model is kept from an earlier run (its SHA-256 is checked)"
    "$IWR" ctl setting local-get hy-mt3-1.8b >/dev/null
    info "Settings scrolled to Local AI: $(scroll_settings_to local_buttons && echo yes || echo no)"
    end=$(($(date +%s) + 2400))
    while (($(date +%s) < end)) && ! gone "$APID"; do
        S .local_ai >"$OUT/local-ai.json"
        phase=$(jq -r '.phase // "none"' "$OUT/local-ai.json")
        if [ $prog = no ] && jq -e '.engine_progress[0] > 0 and (.settings_line | test("llama.cpp"))' "$OUT/local-ai.json" >/dev/null 2>&1; then
            prog=yes
            info "Settings says: $(jq -r .settings_line "$OUT/local-ai.json")"
            sheet_shot 14-settings-local-ai
        fi
        [ "$phase" = ready ] || [ "$phase" = failed ] && break
        sleep 0.2
    done
    info "Local AI: $(jq -c '{phase, model, device}' "$OUT/local-ai.json"); load $(load)"
    check "Settings shows llama.cpp's server downloading" [ $prog = yes ]
    check "Local AI gets to Ready" [ "$phase" = ready ]
    check "its server is the app's child" [ "$(ps -o ppid= -p "$(pgrep -x llama-server | head -1)" | tr -d ' ')" = "$APID" ]
    close_sheet "Settings" "$OUT/app-fresh.log"
    refocus
    t0=$(translations)
    click "$CX" "$CY" "$GPID"
    check "Local AI translates the game's next line" within 120 jq -s -e --argjson n "$t0" 'map(select(.event == "translation"))[$n:] | any(.translator != "opus-mt" and .translator != "translation-memory" and (.fallback | not))' "$PLOG"
    info "by Local AI: $(jq -s -c 'map(select(.event == "translation" and .translator != "opus-mt")) | last | {translator, text, ms: .timing.total_ms}' "$PLOG")"
    # The bar itself: this app has no profile for the game, so it can sit
    # outside the game's window.
    S -r '.panel | [.x, .y, .width, .height] | map(floor) | join(",")' >"$OUT/bar-rect.txt"
    info "the bar is at $(cat "$OUT/bar-rect.txt"), the game at $GX,$GY,$GW,$GH"
    park
    shot 15-local-ai "$(cat "$OUT/bar-rect.txt")" sheet

    # The file chooser: a typed path.
    gguf=$(find "$m" -name '*.gguf' | head -1)
    gguf=$(cd "$(dirname "$gguf")" && pwd -P)/$(basename "$gguf")
    "$IWR" ctl settings >/dev/null
    within 10 sheet_shown
    "$IWR" ctl setting local-choose x >/dev/null
    check "the Open panel opens" within 15 panel_up
    sleep 1
    IFS=, read -r x y w h <<<"$(panel_rect)"
    shot 16-open-panel "$x,$y,$w,$h" panel
    # Command+Shift+G opens the panel's "go to folder" field.
    key 0x05,0x120000 "$APID" --modkeys
    sleep 1
    "$TYPE" "$gguf" --expect-front "$APID"
    sleep 1
    key 0x24 "$APID"
    sleep 1.5
    info "after Return the panel is $(panel_up && echo up || echo gone)"
    IFS=, read -r x y w h <<<"$(panel_rect)"
    [ -n "$x" ] && shot 17-open-panel-file-chosen "$x,$y,$w,$h" panel
    # Return there does not press the default button: click "Use this model",
    # in the panel's bottom-right corner.
    [ -n "$x" ] && click_app $((x + w - 82)) $((y + h - 32))
    sleep 1
    info "after a click on Use this model it is $(panel_up && echo up || echo gone)"
    check "a typed path chooses the model" within 10 jq -s -e --arg m "$gguf" 'map(select(.event == "local_ai_choice")) | last | .model == $m' "$OLOG"
    check "Local AI is Ready on it" within 180 is '.local_ai.phase == "ready"'
    "$IWR" ctl quit >/dev/null
    check "ctl quit ends the app" within 20 gone "$APID"
    APID=
    check "and no llama-server is left" within 10 nothing_left
    check "the app logged no panic" no_panic "$OUT/app-fresh.log"
    rm -rf "$KEEP/hf"
    [ -d "$m/hf" ] && mv "$m/hf" "$KEEP/hf"
    rm -rf "$OUT/../fresh"
}

# --- small tools, built here when older than their source ---------------------------
BIN=$OUT/../bin
mkdir -p "$BIN"
for t in type-keys terminate backdrop; do
    [ -x "$BIN/$t" ] && [ ! "$REPO/scripts/mac/$t.swift" -nt "$BIN/$t" ] || swiftc -O -o "$BIN/$t" "$REPO/scripts/mac/$t.swift" || say "$t did not build"
done
TYPE=$BIN/type-keys
TERMINATE=$BIN/terminate
BACKDROP=$BIN/backdrop

part main && main_part
part finder && finder_part
part fresh && fresh_part
