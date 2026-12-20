#!/bin/bash
# The overlay e2e on macOS (docs/phase4/appkit-backend.md). It runs INSIDE the
# S6 runner app (spikes/appkit-overlay/harness/Runner.swift), started by
# scripts/mac/overlay-e2e.sh through `open`, so screencapture and the injected
# events use the runner's screen-recording and event-posting grants. Never run
# it from a plain SSH shell.
#
#   overlay-e2e-scenario.sh <out-dir> <repo> <harness-build-dir>
#
# The "game" is the S6 test app (a titled window in one flat blue that logs its
# clicks, keys and activation). The overlay is `iwannaread overlay` from
# <repo>/target/release. Every injected click is guarded by the runner: it is
# refused unless the topmost window under the point (skipping the pids named
# with --skip) belongs to the pid it expects. Screenshots cover only the test
# app's window, or the whole display while the test app is full screen.
set -uo pipefail
OUT=${1:?out dir}
REPO=${2:?repo}
BUILD=${3:?harness build dir}
R=${RUNNER:?run me through the runner app}
IWR=$REPO/target/release/iwannaread
TGT="$BUILD/IWR S6 Target.app"
DRY=${DRY:-0}
mkdir -p "$OUT"
RES=$OUT/results.jsonl
: >"$RES"
exec >>"$OUT/run.log" 2>&1
T_START=$(date +%s)
say() { echo "[$(date +%H:%M:%S)] $*"; }
check() { # name true|false [detail-json]
    echo "{\"kind\":\"check\",\"check\":\"$1\",\"pass\":$2,\"detail\":${3:-null}}" >>"$RES"
    say "CHECK $1 = $2 ${3:-}"
}
record() { echo "{\"kind\":\"$1\",\"data\":$2}" >>"$RES"; say "$1 $2"; }
tf() { if "$@" >/dev/null 2>&1; then echo true; else echo false; fi; }
# jqt prints true or false for a check, and fails (status 1) when the filter
# is false or jq cannot run it, so `jqt a || jqt b` falls back. jq's own
# errors go to the run log.
jqt() { if jq -e "$@" >/dev/null; then echo true; else echo false; return 1; fi; }
wait_for() { # file jq-filter timeout-s (the filter runs on the slurped file)
    local f=$1 q=$2 end=$(($(date +%s) + ${3:-5}))
    while (($(date +%s) <= end)); do
        [[ -f $f ]] && jq -s -e "$q" "$f" >/dev/null 2>&1 && return 0
        sleep 0.05
    done
    return 1
}
until_true() { # timeout-s command...
    local end=$(($(date +%s) + $1))
    shift
    while (($(date +%s) <= end)); do "$@" >/dev/null 2>&1 && return 0; sleep 0.1; done
    return 1
}
DOCKPID=$(pgrep -x Dock | head -1)
DOCKPID=${DOCKPID:-0}

# --- preflight ----------------------------------------------------------------
"$R" preflight >"$OUT/preflight.json"
if [[ $(jq .locked "$OUT/preflight.json") == true ]]; then
    say "the session is locked"; echo blocked-locked >"$OUT/status"; exit 4
fi
if [[ $DRY != 1 ]] && ! jq -e '.post_event and .screen_capture' "$OUT/preflight.json" >/dev/null; then
    say "missing grants: $(cat "$OUT/preflight.json")"; echo blocked-permissions >"$OUT/status"; exit 5
fi
if pgrep -x iwannaread >/dev/null; then
    say "an iwannaread already runs here; not starting"; echo blocked-running >"$OUT/status"; exit 6
fi
[[ -x $IWR ]] || { say "no $IWR: build it first"; echo blocked-build >"$OUT/status"; exit 7; }
echo running >"$OUT/status"
{ sw_vers; echo; uname -srvm; sysctl -n hw.model machdep.cpu.brand_string; echo
  system_profiler SPDisplaysDataType | grep -E '^\s*(Chipset Model|Type|Resolution|Main Display|UI Looks like|Display Type):'; } >"$OUT/env.txt"
"$R" frontmost >"$OUT/frontmost-initial.json" # stays on the Mac (it names the user's app)
MOUSE0=$("$R" mouse)
NSCREENS=$(system_profiler SPDisplaysDataType | grep -c 'Resolution:')

# --- geometry (global top-left points) ----------------------------------------
TX=160; TY=120; TW=960; TH=600
REGION="$TX,$TY,$TW,$TH"
CT=$OUT/ctl-target
mkdir -p "$CT"
export IWR_CONTROL_SOCKET=$OUT/iwannaread.sock
export IWR_FONT_REGULAR=${IWR_FONT_REGULAR:-$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Regular.ttc}
export IWR_FONT_BOLD=${IWR_FONT_BOLD:-$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Bold.ttc}
export IWR_NO_SETUP=1 IWR_NO_HOTKEYS=1
export RUST_LOG=warn,iwannaread=info,iced_layershell=info
# ONNX Runtime as scripts/mac/cargo.sh fetched it. Set here, in bash: macOS
# strips DYLD_* when it starts a system binary (bash itself, env), but passes
# what bash exports on to the iwannaread it starts.
export DYLD_LIBRARY_PATH=$REPO/.cache/ort/pkg/runtimes/osx-arm64/native
OPID=
# Redaction of the text evidence: display UUIDs (and any other UUID) become
# display-1, display-2, ... in the order they first appear; the home folder
# becomes ~. The screenshots are greyed out on the Linux side.
redact_text() {
    local files=() f n u script=
    # overlay.log is a link to the current overlay-<tag>.log, already listed.
    for f in "$OUT"/*.json "$OUT"/*.jsonl "$OUT"/*.log "$OUT"/*.txt; do [[ -f $f && ! -L $f ]] && files+=("$f"); done
    while read -r u n; do
        script+="s/$u/display-$n/g;"
    done < <(cat "${files[@]}" | grep -oiE '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}' |
        awk '{ k = toupper($0) } !(k in id) { id[k] = ++m } !seen[$0]++ { print $0, id[k] }')
    script+="s#$HOME#~#g;"
    for f in "${files[@]}"; do sed -i '' -E "$script" "$f"; done
}
cleanup() {
    say "cleanup"
    [[ -n $OPID ]] && { "$IWR" ctl quit >/dev/null 2>&1; sleep 0.5; kill "$OPID" 2>/dev/null; }
    if [[ -n ${TPID:-} ]]; then
        echo quit >"$CT/cmd"
        for _ in $(seq 40); do kill -0 "$TPID" 2>/dev/null || break; sleep 0.1; done
        kill "$TPID" 2>/dev/null
    fi
    "$R" warp "$(jq .x <<<"$MOUSE0")" "$(jq .y <<<"$MOUSE0")" >/dev/null
    sleep 0.5
    local b0 b1
    b0=$(jq -r .bundle "$OUT/frontmost-initial.json"); b1=$("$R" frontmost | jq -r .bundle)
    if [[ -n $b0 && $b0 != "$b1" && $b0 != com.apple.loginwindow ]]; then open -b "$b0"; fi
    say "done in $(($(date +%s) - T_START)) s"
    [[ $(cat "$OUT/status") == running ]] && echo "done" >"$OUT/status"
    redact_text
}
trap cleanup EXIT

# --- the game -----------------------------------------------------------------
open -n "$TGT" --args --log "$OUT/game.jsonl" --control "$CT" --frame "$REGION" --max-seconds 400
wait_for "$OUT/game.jsonl" 'map(select(.ev=="ready"))|length>0' 10 || { say "the game did not start"; exit 8; }
TPID=$(jq -s 'map(select(.ev=="ready"))[0].pid' "$OUT/game.jsonl")
front() { "$R" frontmost | jq .pid; }
if [[ $(front) != "$TPID" ]]; then echo activate >"$CT/cmd"; sleep 0.5; fi
if [[ $(front) != "$TPID" && $DRY != 1 ]]; then
    "$R" click $((TX + TW - 60)) $((TY + 20)) --expect "$TPID" --skip "$DOCKPID" >>"$OUT/clicks.jsonl"
    sleep 0.4
fi
check game_frontmost_at_start "$(tf [ "$(front)" == "$TPID" ])"
PARK_X=$((TX + TW - 30)); PARK_Y=$((TY + 40))
"$R" warp $PARK_X $PARK_Y >/dev/null
# Every shot is listed in shots.tsv (name, kind, rect in points) so that
# scripts/mac/overlay-e2e.sh greys out what is not the test's own windows:
# the rounded corners of a window (the desktop shows there), the strip above
# a full-screen game.
shot() { # name x,y,w,h|display [window|sheet]
    [[ $DRY == 1 ]] && return
    if [[ $2 == display ]]; then screencapture -x -D1 "$OUT/$1.png"
    else screencapture -x -R"$2" "$OUT/$1.png"; fi
    printf '%s\t%s\t%s\n' "$1" "${3:-$([[ $2 == display ]] && echo display || echo window)}" "$2" >>"$OUT/shots.tsv"
}
# The window opens with an animation that shows the desktop at its edges:
# capture until the left and right edges have the colour of the middle.
settled() {
    local f=$OUT/00-game-only.png
    screencapture -x -R"$REGION" "$f"
    SCALE=$(($("$R" pixel "$f" | jq .width) / TW))
    "$R" pixel "$f" $((TW * SCALE / 2)) $((TH * SCALE / 2)) 2 $((TH * SCALE / 2)) \
        $((TW * SCALE - 3)) $((TH * SCALE / 2)) |
        jq -e '[.pixels[].rgb] | .[0] as $m | all(. as $p | [range(3)] | all(($p[.] - $m[.]) | fabs <= 6))'
}
SCALE=1
if [[ $DRY != 1 ]]; then
    check game_window_settled "$(tf until_true 5 settled)"
    SCALE=$(($("$R" pixel "$OUT/00-game-only.png" | jq .width) / TW))
    printf '00-game-only\twindow\t%s\n' "$REGION" >>"$OUT/shots.tsv"
fi
GAMEC=$("$R" pixel "$OUT/00-game-only.png" $((TW * SCALE / 2)) $((TH * SCALE / 2)) | jq -c '.pixels[0].rgb')
record game "{\"pid\":$TPID,\"rect\":[$TX,$TY,$TW,$TH],\"scale\":$SCALE,\"colour\":$GAMEC,\"screens\":$NSCREENS}"
lines() { [[ -f $1 ]] && wc -l <"$1" | tr -d ' ' || echo 0; }
since() { tail -n +"$(($2 + 1))" "$1" 2>/dev/null; } # since FILE MARK: lines after MARK
game_lost_focus() { since "$OUT/game.jsonl" "$1" | jq -s -e 'map(select(.ev=="app_inactive" or .ev=="window_resign_key"))|length>0' >/dev/null; }
game_clicks() { since "$OUT/game.jsonl" "$1" | jq -s 'map(select(.ev=="mouse_down"))|length'; }
game_keys() { since "$OUT/game.jsonl" "$1" | jq -s -r 'map(select(.ev=="key_down")|.chars)|join("")'; }
status() { "$IWR" ctl status 2>/dev/null; }
S() { status | jq -c "$@"; }
# Polled by until_true. Functions, not `bash -c`: a new bash loses
# DYLD_LIBRARY_PATH (see above), and iwannaread would not start.
surface_up() { S -e '.surface.width > 0'; }
settings_up() { S -e .settings_open; }
overlay_gone() { ! kill -0 "$OPID"; }
near() { # rgb-json rgb-json tolerance
    jq -n -e --argjson a "$1" --argjson b "$2" --argjson t "$3" \
        '[range(3)] | all(. as $i | (($a[$i] - $b[$i]) | fabs) <= $t)' >/dev/null
}
darker() { jq -n -e --argjson a "$1" --argjson b "$2" '($a|add) + 60 < ($b|add)' >/dev/null; }
# A pixel of a screenshot of REGION, at global point (x, y).
px() { "$R" pixel "$1" $((($2 - $4) * SCALE)) $((($3 - $5) * SCALE)) | jq -c '.pixels[0].rgb'; }
windows() { "$R" windows --pids "$OPID,$TPID"; }
ov_windows() { windows | jq -c "[.[] | select(.pid == $OPID)]"; }
backend_log() { since "$OUT/overlay.log" "$1" | sed 's/\x1b\[[0-9;]*m//g'; }

# Two helpers, built here when missing or older than their source. sck-shot
# captures through ScreenCaptureKit as another app would (a display filter
# that leaves no window out); type-keys types with no modifier held.
BIN=$OUT/../bin
helper() { # name
    local src=$REPO/scripts/mac/$1.swift
    [[ $DRY == 1 || ( -x $BIN/$1 && ! $src -nt $BIN/$1 ) ]] && return
    mkdir -p "$BIN"
    swiftc -O -o "$BIN/$1" "$src" || say "$1 did not build"
}
helper sck-shot
helper type-keys
SCK=$BIN/sck-shot
TYPE=$BIN/type-keys
sck() { # name: a capture of REGION; fails without one (a consent prompt?)
    [[ $DRY != 1 && -x $SCK ]] || return 1
    local sp
    "$SCK" "$OUT/$1.png" "$TX" "$TY" "$TW" "$TH" &
    sp=$!
    for _ in $(seq 200); do kill -0 "$sp" 2>/dev/null || break; sleep 0.1; done
    kill "$sp" 2>/dev/null && say "sck-shot timed out (a consent prompt?)"
    [[ -f $OUT/$1.png ]] && printf '%s\twindow\t%s\n' "$1" "$REGION" >>"$OUT/shots.tsv"
}

start_overlay() { # tag [env assignments...]
    local tag=$1
    shift
    : >"$OUT/overlay-$tag.log"
    (
        for a in "$@"; do export "${a?}"; done
        exec "$IWR" overlay --log "$OUT/overlay-$tag.jsonl" \
            --panel "$((TX + 120)),$((TY + TH - 200)),720,140" 2>"$OUT/overlay-$tag.log"
    ) &
    OPID=$!
    ln -sf "overlay-$tag.log" "$OUT/overlay.log"
    until_true 60 surface_up || say "overlay $tag: no surface"
}

# --- 1. the overlay opens over the game without taking anything from it ------
g_mark=$(lines "$OUT/game.jsonl")
start_overlay visible IWR_APPKIT_SHOW_IN_CAPTURE=1
sleep 1
status >"$OUT/status-01.json"
st() { jq -c "$@" "$OUT/status-01.json"; }
check backend_is_appkit "$(jqt '.backend == "appkit"' "$OUT/status-01.json")" "$(st .backend)"
check every_screen_is_an_output "$(jqt ".outputs | length == $NSCREENS" "$OUT/status-01.json")" "$(st .outputs)"
OUTR=$(jq -c --arg o "$(st -r .output)" '.outputs[] | select(.[0] == $o) | .[1]' "$OUT/status-01.json")
check surface_covers_its_screen "$(jq -n -e --argjson o "$OUTR" --argjson s "$(st .surface)" \
    '(($o.width - $s.width)|fabs) <= 1 and (($o.height - $s.height)|fabs) <= 1' >/dev/null && echo true || echo false)" \
    "{\"output\":$OUTR,\"surface\":$(st .surface)}"
check starts_in_reading_mode "$(jqt '.mode == "reading"' "$OUT/status-01.json")"
check game_still_frontmost_after_overlay_start "$(tf [ "$(front)" == "$TPID" ])"
check game_kept_key_and_active_while_overlay_opened "$(game_lost_focus "$g_mark" && echo false || echo true)"
OPENED=$(backend_log 0 | grep 'appkit window opened' | head -1)
record overlay_window "\"$(sed 's/"/\\"/g' <<<"$OPENED")\""
# level 1000 (above the 25 of full-screen menus, under the screen saver);
# collection = canJoinAllSpaces(1) | stationary(16) | ignoresCycle(64) |
# fullScreenAuxiliary(256) | canJoinAllApplications(1<<18).
check overlay_level_1000 "$(tf grep -q 'level=1000' <<<"$OPENED")"
check overlay_collection_all_spaces_fullscreen_aux_stationary \
    "$(tf grep -q "collection=$((1 | 16 | 64 | 256 | (1 << 18)))" <<<"$OPENED")"
check overlay_ignores_mouse "$(tf grep -q 'ignores_mouse=true' <<<"$OPENED")"
check overlay_never_key "$(tf grep -q 'can_become_key=false' <<<"$OPENED")"
ov_windows >"$OUT/windows-01.json"
check overlay_window_layer_1000_on_screen "$(jqt 'map(select(.layer == 1000 and .onscreen))|length == 1' "$OUT/windows-01.json")" "$(jq -c . "$OUT/windows-01.json")"

# --- 2. text, pixels, click-through --------------------------------------------
"$IWR" ctl line 1 "物語はここから始まる。" "語り手" >/dev/null
"$IWR" ctl delta 1 "The story begins here." >/dev/null
"$IWR" ctl "done" 1 >/dev/null
sleep 0.8
status >"$OUT/status-02.json"
P=$(jq -c .panel "$OUT/status-02.json")
read -r PX PY PW PH < <(jq -r '[.x,.y,.width,.height]|map(floor)|@tsv' <<<"$P")
"$R" warp $PARK_X $PARK_Y >/dev/null
shot 01-reading "$REGION"
check panel_shows_the_translation "$(jqt '.text | test("story begins")' "$OUT/status-02.json")"
if [[ -f $OUT/01-reading.png ]]; then
    BESIDE=$(px "$OUT/01-reading.png" $((PX + PW + 20)) $((PY + PH / 2)) "$TX" "$TY")
    PLATE=$(px "$OUT/01-reading.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")
    check game_shows_beside_the_panel_exactly "$(near "$BESIDE" "$GAMEC" 3 && echo true || echo false)" "{\"beside\":$BESIDE,\"game\":$GAMEC}"
    check backplate_darker_than_game "$(darker "$PLATE" "$GAMEC" && echo true || echo false)" "{\"plate\":$PLATE}"
fi
if sck 01b-sck-control; then
    q=$(px "$OUT/01b-sck-control.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")
    check sck_control_sees_an_overlay_with_sharing_on "$(tf darker "$q" "$GAMEC")" "{\"at_panel\":$q}"
else
    check sck_control_sees_an_overlay_with_sharing_on false '"no ScreenCaptureKit capture"'
fi
SURF_Y0=$(jq -n --argjson o "$OUTR" '$o.y')
SURF_X0=$(jq -n --argjson o "$OUTR" '$o.x')
check reading_input_region_is_one_grip "$(jqt '.input_region | length == 1 and .[0].width <= 64' "$OUT/status-02.json")" "$(jq -c .input_region "$OUT/status-02.json")"
read -r GX GY < <(jq -r --argjson x0 "$SURF_X0" --argjson y0 "$SURF_Y0" \
    '.input_region[0] | [$x0 + .x + .width / 2, $y0 + .y + .height / 2] | map(floor) | @tsv' "$OUT/status-02.json")
record grip "[$GX,$GY]"

click_case() { # label x y game|overlay
    local c0 p0 c1 p1 got
    c0=$(lines "$OUT/game.jsonl"); p0=$(S .pointer_presses)
    if [[ $4 == game ]]; then
        "$R" click "$2" "$3" --expect "$TPID" --skip "$OPID,$DOCKPID" >>"$OUT/clicks.jsonl"
    else
        "$R" click "$2" "$3" --expect "$OPID" --skip "$DOCKPID" >>"$OUT/clicks.jsonl"
    fi
    sleep 0.5
    c1=$(game_clicks "$c0"); p1=$(S .pointer_presses)
    if [[ $c1 == 1 && $p1 == "$p0" ]]; then got=game
    elif [[ $c1 == 0 && $p1 -gt $p0 ]]; then got=overlay
    else got="mixed(game=$c1,overlay=$((p1 - p0)))"; fi
    check "click_$1_reaches_$4" "$(tf [ "$got" == "$4" ])" "{\"at\":[$2,$3],\"got\":\"$got\"}"
}
if [[ $DRY != 1 ]]; then
    click_case panel_body $((PX + PW / 4)) $((PY + PH * 3 / 5)) game
    click_case transparent_area $((TX + 80)) $((TY + 80)) game
    check game_still_frontmost_after_click_through "$(tf [ "$(front)" == "$TPID" ])"
    k0=$(lines "$OUT/game.jsonl")
    "$TYPE" "abc" --expect-front "$TPID" >/dev/null
    sleep 0.4
    check keys_reach_the_game "$(tf [ "$(game_keys "$k0")" == abc ])" "\"$(game_keys "$k0")\""
    check overlay_got_no_key "$(tf [ "$(S .key_presses)" == 0 ])"
    HIT=$("$R" hit "$GX" "$GY")
    check grip_window_is_the_overlays_input_panel "$(jqt ".pid == $OPID" <<<"$HIT")" "$HIT"

    # --- 3. Arrange: the grip, the input region, a drag -------------------
    g_mark=$(lines "$OUT/game.jsonl")
    click_case grip "$GX" "$GY" overlay
    sleep 0.4
    status >"$OUT/status-03.json"
    check grip_click_enters_arrange "$(jqt '.mode == "arrange"' "$OUT/status-03.json")" "$(jq -c .mode "$OUT/status-03.json")"
    check arrange_input_region_covers_the_surface "$(jqt '(.input_region | length) == 1 and .input_region[0].width >= .surface.width - 1 and .input_region[0].height >= .surface.height - 1' "$OUT/status-03.json")" "$(jq -c '{input_region, surface}' "$OUT/status-03.json")"
    check game_still_frontmost_after_grip_click "$(tf [ "$(front)" == "$TPID" ])"
    check game_kept_key_through_grip_click "$(game_lost_focus "$g_mark" && echo false || echo true)"
    "$R" warp $PARK_X $PARK_Y >/dev/null
    shot 02-arrange "$REGION"
    P0=$(S .panel)
    "$R" drag $((PX + PW / 2)) $((PY + PH / 2)) $((PX + PW / 2 + 180)) $((PY + PH / 2 - 120)) 12 \
        --expect "$OPID" --skip "$DOCKPID" >>"$OUT/clicks.jsonl"
    sleep 0.6
    P1=$(S .panel)
    check drag_moves_the_panel_by_180_-120 "$(jq -n -e --argjson a "$P0" --argjson b "$P1" \
        '(($b.x - $a.x - 180)|fabs) <= 2 and (($b.y - $a.y + 120)|fabs) <= 2' >/dev/null && echo true || echo false)" "{\"before\":$P0,\"after\":$P1}"
    "$R" warp $PARK_X $PARK_Y >/dev/null
    shot 03-dragged "$REGION"
    "$IWR" ctl read >/dev/null
    "$IWR" ctl move "$PX" "$PY" >/dev/null
    sleep 0.5
    check ctl_read_returns_to_reading "$(tf [ "$(S -r .mode)" == reading ])"
    check game_still_frontmost_after_arrange "$(tf [ "$(front)" == "$TPID" ])"

    # --- 4. the settings sheet: key only on a click, handed back on close --
    g_mark=$(lines "$OUT/game.jsonl"); l_mark=$(lines "$OUT/overlay.log")
    "$IWR" ctl settings >/dev/null
    until_true 5 settings_up || true
    sleep 0.8
    status >"$OUT/status-04.json"
    check ctl_settings_opens_the_sheet "$(jqt .settings_open "$OUT/status-04.json")"
    SHEET=$(backend_log "$l_mark" | grep 'appkit window opened' | tail -1)
    record sheet_window "\"$(sed 's/"/\\"/g' <<<"$SHEET")\""
    check sheet_level_1002_and_key_capable "$(tf grep -q 'level=1002.*can_become_key=true' <<<"$SHEET")"
    check opening_the_sheet_leaves_the_game_frontmost "$(tf [ "$(front)" == "$TPID" ])"
    check game_kept_key_while_sheet_opened "$(game_lost_focus "$g_mark" && echo false || echo true)"
    # Where the backend put the sheet (global points): the app's settings_rect
    # assumes the whole screen, but the sheet keeps out of the menu bar and
    # the Dock (the visible frame).
    field() { sed -n "s/.* $1=\([0-9.-]*\).*/\1/p" <<<"$SHEET" | cut -d. -f1; }
    SX=$(field x); SY=$(field y); SW=$(field width); SH=$(field height)
    record sheet_rect "[$SX,$SY,$SW,$SH]"
    click_mark=$(lines "$OUT/game.jsonl")
    "$R" click $((SX + SW / 2)) $((SY + 14)) --expect "$OPID" --skip "$DOCKPID" >>"$OUT/clicks.jsonl"
    sleep 0.6
    # The contract: a click makes the sheet key. S6 measured that the click
    # also activates our app; record who is frontmost now.
    check sheet_took_key_on_click "$(tf grep -q 'appkit key status role=Sheet key=true' < <(backend_log "$l_mark"))"
    record frontmost_after_sheet_click "{\"pid\":$(front),\"overlay\":$OPID,\"game\":$TPID}"
    shot 04-settings "$SX,$SY,$SW,$SH" sheet
    # The sheet's background is the Midnight theme's near-black, as on Linux.
    # An sRGB surface format would encode iced's colours twice (about 70,73,84).
    if [[ -f $OUT/04-settings.png ]]; then
        q=$(px "$OUT/04-settings.png" $((SX + 5)) $((SY + SH / 2)) "$SX" "$SY")
        check sheet_background_is_the_themes_colour "$(tf near "$q" "[15,17,23]" 8)" "{\"at\":$q}"
    fi
    k0=$(lines "$OUT/game.jsonl")
    # Keys go only to the test's own apps: type-keys refuses when anything
    # else is frontmost, and a refusal fails the run (no keys sent proves nothing).
    check sheet_keys_sent_to_a_test_app "$(tf "$TYPE" "iwr" --expect-front "$TPID,$OPID")"
    sleep 0.4
    check keys_while_sheet_is_key_do_not_reach_the_game "$(tf [ -z "$(game_keys "$k0")" ])" "\"$(game_keys "$k0")\""
    check escape_sent_to_a_test_app "$(tf "$TYPE" $'\e' --expect-front "$TPID,$OPID")"
    sleep 1
    close_mark=$(lines "$OUT/game.jsonl")
    check escape_closes_the_sheet "$(tf [ "$(S .settings_open)" == false ])"
    HB=$(backend_log "$l_mark" | grep 'key status handed back' | tail -1)
    record hand_back "\"$(sed 's/"/\\"/g' <<<"$HB")\""
    check after_close_the_game_is_frontmost_again "$(tf [ "$(front)" == "$TPID" ])" "{\"frontmost\":$(front)}"
    check after_close_our_app_is_not_active "$(tf [ "$(front)" != "$OPID" ])"
    if grep -q 'was_active=true' <<<"$HB"; then
        check hand_back_asked_the_game_to_activate "$(tf grep -q "to_pid=$TPID accepted=true" <<<"$HB")"
    fi
    k0=$(lines "$OUT/game.jsonl")
    "$TYPE" "z" --expect-front "$TPID" >/dev/null
    sleep 0.4
    check after_the_sheet_closes_keys_reach_the_game_again "$(tf [ "$(game_keys "$k0")" == z ])" "\"$(game_keys "$k0")\""
    check the_overlay_surface_got_no_key "$(tf [ "$(S .key_presses)" == 0 ])"
fi

# --- 5. hold-to-peek ----------------------------------------------------
"$IWR" ctl peek on >/dev/null
sleep 0.6
ov_windows >"$OUT/windows-05-hidden.json"
"$R" warp $PARK_X $PARK_Y >/dev/null
shot 05-hidden "$REGION"
# Peek draws an empty surface; the window itself stays, on every platform.
[[ -f $OUT/05-hidden.png ]] && check hidden_panel_shows_the_game "$(near "$(px "$OUT/05-hidden.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")" "$GAMEC" 3 && echo true || echo false)"
"$IWR" ctl peek off >/dev/null
sleep 0.6
ov_windows >"$OUT/windows-05-shown.json"
shot 06-shown "$REGION"
check peek_off_shows_the_overlay_again "$(jqt 'map(select(.layer == 1000 and .onscreen))|length == 1' "$OUT/windows-05-shown.json")"
[[ -f $OUT/06-shown.png ]] && check shown_panel_darker_again "$(darker "$(px "$OUT/06-shown.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")" "$GAMEC" && echo true || echo false)"
check game_still_frontmost_after_peek "$(tf [ "$(front)" == "$TPID" ])"

# --- 6. over a full-screen game ----------------------------------------------------
if [[ $DRY != 1 ]]; then
    echo fullscreen >"$CT/cmd"
    wait_for "$OUT/game.jsonl" 'map(select(.ev=="fullscreen_entered"))|length>0' 8 || say "no fullscreen_entered"
    sleep 1.5
    check fullscreen_game_frontmost "$(tf [ "$(front)" == "$TPID" ])"
    FR=$(jq -s -c 'map(select(.ev=="fullscreen_entered"))[0].frame' "$OUT/game.jsonl")
    "$IWR" ctl move "$((TX + 120))" "$((TY + TH - 200))" >/dev/null
    sleep 0.6
    ov_windows >"$OUT/windows-06-fullscreen.json"
    check overlay_on_screen_over_the_fullscreen_game "$(jqt 'map(select(.layer == 1000 and .onscreen))|length == 1' "$OUT/windows-06-fullscreen.json")"
    "$R" warp 400 400 >/dev/null
    shot 07-over-fullscreen display
    if [[ -f $OUT/07-over-fullscreen.png ]]; then
        # The bar hugs its text: ask where it is now.
        read -r FX FY FW FH < <(S -r '.panel | [.x,.y,.width,.height] | map(floor) | @tsv')
        q=$(px "$OUT/07-over-fullscreen.png" $((FX + FW - 12)) $((FY + FH - 12)) 0 0)
        check panel_drawn_over_the_fullscreen_game "$(darker "$q" "$GAMEC" && echo true || echo false)" "{\"plate\":$q,\"game_frame\":$FR}"
    fi
    echo fullscreen >"$CT/cmd"
    wait_for "$OUT/game.jsonl" 'map(select(.ev=="fullscreen_exited"))|length>0' 8 || say "no fullscreen_exited"
    sleep 1.5
fi

# --- 7. the scale change: only with a second screen of another scale -----------
if ((NSCREENS > 1)); then
    record scale_move "\"a second screen is attached: move by hand with ctl game-rect and ctl move (see docs/phase4/appkit-backend.md)\""
else
    record scale_move "\"one screen: the move between backing scales is not checked here\""
fi

# --- 8. capture exclusion: the product default ------------------------------------
"$IWR" ctl quit >/dev/null
check overlay_exits_on_ctl_quit "$(tf until_true 10 overlay_gone)"
start_overlay excluded
sleep 1
"$IWR" ctl line 2 "物語はここから始まる。" >/dev/null
"$IWR" ctl delta 2 "The story begins here." >/dev/null
"$IWR" ctl "done" 2 >/dev/null
sleep 0.8
EXCL=$(backend_log 0 | grep 'appkit window opened' | head -1)
check excluded_overlay_sharing_type_none "$(tf grep -q 'sharing_type=0' <<<"$EXCL")"
ov_windows >"$OUT/windows-08-excluded.json"
check excluded_overlay_window_sharing_state_none "$(jqt 'map(select(.layer == 1000))|length == 1 and all(.sharing_state == 0)' "$OUT/windows-08-excluded.json")" "$(jq -c . "$OUT/windows-08-excluded.json")"
"$R" warp $PARK_X $PARK_Y >/dev/null
shot 08-excluded-capture "$REGION"
if [[ -f $OUT/08-excluded-capture.png ]]; then
    q=$(px "$OUT/08-excluded-capture.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")
    check capture_shows_only_the_game_under_the_panel "$(near "$q" "$GAMEC" 3 && echo true || echo false)" "{\"at_panel\":$q}"
fi
# The same through ScreenCaptureKit, recorded as found. The control above
# shows that the tool sees an overlay whose sharing is on.
if sck 09-sck-capture; then
    q=$(px "$OUT/09-sck-capture.png" $((PX + PW - 12)) $((PY + PH - 12)) "$TX" "$TY")
    b=$(px "$OUT/09-sck-capture.png" $((PX + PW + 20)) $((PY + PH / 2)) "$TX" "$TY")
    record screencapturekit_sees_the_overlay "{\"sees\":$(tf darker "$q" "$GAMEC"),\"at_panel\":$q,\"beside\":$b,\"macos\":\"$(sw_vers -productVersion)\"}"
    check sck_capture_shows_the_game_beside_the_panel "$(tf near "$b" "$GAMEC" 3)"
else
    check sck_capture_shows_the_game_beside_the_panel false '"no ScreenCaptureKit capture"'
fi
check surface_reports_not_excluded_on_appkit "$(tf grep -q '"capture_exclusion": *"not-excluded"' < <("$IWR" probe 2>/dev/null))"
HIT=$("$R" hit "$GX" "$GY")
check excluded_overlay_still_on_screen_at_the_grip "$(jqt ".pid == $OPID" <<<"$HIT")" "$HIT"
"$IWR" ctl quit >/dev/null
until_true 10 overlay_gone || true
OPID=
check game_frontmost_at_the_end "$(tf [ "$(front)" == "$TPID" ])"
# The game may lose the activation only between the click on the sheet and
# its close (S6: the click activates our app).
inactive_outside_sheet() {
    awk -v a="${click_mark:-0}" -v b="${close_mark:-0}" 'NR <= a || NR > b' "$OUT/game.jsonl" |
        jq -s -e 'map(select(.ev=="app_inactive"))|length==0' >/dev/null
}
check game_never_lost_active_outside_the_sheet "$(inactive_outside_sheet && echo true || echo false)"
jq -s '{checks: map(select(.kind=="check")) | length, failed: map(select(.kind=="check" and .pass != true) | .check)}' "$RES" >"$OUT/summary.json"

