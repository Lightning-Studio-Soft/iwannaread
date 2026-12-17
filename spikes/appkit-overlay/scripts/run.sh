#!/bin/bash
# Spike S6 (AppKit) scenario. It runs INSIDE "IWR S6 Runner.app" (scripts/mac.sh
# starts it with `open`), so screencapture and the injected events inherit the
# runner's TCC grants. Never run it from a plain SSH shell.
#
#   run.sh <out-dir>          full run (needs an unlocked session and both grants)
#   DRY=1 run.sh <out-dir>    plumbing only: no clicks, no keys, no screenshots
#
# Every injected click is guarded: the runner refuses it unless the topmost
# window under the point (ignoring the overlay) belongs to the test app.
set -uo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?out dir}
R=${RUNNER:?run me through the runner app}
# The Dock keeps a full-screen, click-through window at the Dock level (layer
# 20) on macOS 26. The window server routes clicks through it, but it is in the
# window list above the test app, so the click guard skips the Dock's pid. The
# test clicks are far from the Dock bar (y 633-753 pt; the Dock starts at 1017).
DOCKPID=$(pgrep -x Dock | head -1)
DOCKPID=${DOCKPID:-0}
DRY=${DRY:-0}
OVL=$HERE/target/release/s6-overlay
TGT="$HERE/build/IWR S6 Target.app"
OVL_APP="$HERE/build/IWR S6 Overlay.app"
P=s6-appkit
mkdir -p "$OUT"
RES=$OUT/results.jsonl
: > "$RES"
exec >>"$OUT/run.log" 2>&1
T_START=$(date +%s)

say() { echo "[$(date +%H:%M:%S)] $*"; }
check() { # name true|false [detail-json]
    echo "{\"kind\":\"check\",\"check\":\"$1\",\"pass\":$2,\"detail\":${3:-null}}" >> "$RES"
    say "CHECK $1 = $2 ${3:-}"
}
record() { # kind json
    echo "{\"kind\":\"$1\",\"data\":$2}" >> "$RES"
    say "$1 $2"
}
tf() { if "$@" >/dev/null 2>&1; then echo true; else echo false; fi; }
wait_for() { # file jq-filter timeout-s   (the filter runs on the slurped file)
    local f=$1 q=$2 end=$(( $(date +%s) + ${3:-5} ))
    while (( $(date +%s) <= end )); do
        [[ -f $f ]] && jq -s -e "$q" "$f" >/dev/null 2>&1 && return 0
        sleep 0.05
    done
    return 1
}

# --- preflight -------------------------------------------------------------
"$R" preflight > "$OUT/preflight.json"
if [[ $DRY != 1 && $(jq .locked "$OUT/preflight.json") == true ]]; then
    say "the session is locked: unlock the Mac first"; echo blocked-locked > "$OUT/status"; exit 4
fi
if [[ $DRY != 1 ]] && ! jq -e '.post_event and .screen_capture' "$OUT/preflight.json" >/dev/null; then
    say "missing TCC grants: $(cat "$OUT/preflight.json")"; echo blocked-permissions > "$OUT/status"; exit 5
fi
echo running > "$OUT/status"
{ sw_vers; echo; uname -srvm; sysctl -n hw.model machdep.cpu.brand_string hw.memsize; echo
  system_profiler SPDisplaysDataType | grep -v -i serial; } > "$OUT/env.txt"
"$OVL" list-screens > "$OUT/screens.json"
"$R" frontmost > "$OUT/frontmost-initial.json"   # stays on the Mac (names the user's app)
MOUSE0=$("$R" mouse)
NSCREENS=$(jq length "$OUT/screens.json")
SW=$(jq '.[0].frame[2]|floor' "$OUT/screens.json")
SH=$(jq '.[0].frame[3]|floor' "$OUT/screens.json")
SCALE=$(jq '.[0].backing_scale|floor' "$OUT/screens.json")

# --- geometry (global top-left points) -------------------------------------
TW=960; TH=600
TX=$(( (SW - TW) / 2 )); TY=$(( (SH - TH) / 2 )); (( TY < 80 )) && TY=80
PW=720; PH=120
PX=$(( TX + (TW - PW) / 2 )); PY=$(( TY + TH - PH - 40 ))
GX=$(( PX + PW / 2 )); GY=$(( PY + 14 ))          # grip centre (64x16 at the panel's top)
PTX=$(( PX + 120 )); PTY=$(( PY + 40 ))           # on the first line of text
PPX=$(( PX + PW - 30 )); PPY=$(( PY + PH / 2 ))   # plain backplate, no text
OX=$(( PX + PW / 2 )); OY=$(( PY - 60 ))          # transparent overlay over the test app
BX=$(( PX - 40 )); BY=$(( PY + PH / 2 ))          # beside the panel
REGION="$TX,$TY,$TW,$TH"
record geometry "{\"screen\":[$SW,$SH],\"scale\":$SCALE,\"screens\":$NSCREENS,\"target\":[$TX,$TY,$TW,$TH],\"panel\":[$PX,$PY,$PW,$PH],\"grip_centre\":[$GX,$GY],\"panel_text\":[$PTX,$PTY],\"panel_plain\":[$PPX,$PPY],\"outside\":[$OX,$OY],\"beside\":[$BX,$BY]}"

CT=$OUT/ctl/target; CO=$OUT/ctl/overlay
mkdir -p "$CT" "$CO"
OPIDS=()
cleanup() {
    say "cleanup"
    for d in "$OUT"/ctl/*; do [[ -d $d && $d != "$CT" ]] && echo quit > "$d/cmd"; done
    sleep 0.5
    for p in "${OPIDS[@]}"; do kill "$p" 2>/dev/null; done
    if [[ -n ${TPID:-} ]]; then
        echo quit > "$CT/cmd"
        for _ in $(seq 40); do kill -0 "$TPID" 2>/dev/null || break; sleep 0.1; done
        kill "$TPID" 2>/dev/null
    fi
    pgrep -x s6-overlay >/dev/null && { say "leftover s6-overlay"; pkill -x s6-overlay; }
    "$R" warp "$(jq .x <<<"$MOUSE0")" "$(jq .y <<<"$MOUSE0")" >/dev/null
    sleep 0.5
    local b0 b1
    b0=$(jq -r .bundle "$OUT/frontmost-initial.json"); b1=$("$R" frontmost | jq -r .bundle)
    if [[ -n $b0 && $b0 != "$b1" && $b0 != com.apple.loginwindow ]]; then open -b "$b0"; fi
    "$R" frontmost > "$OUT/frontmost-final.json"
    say "done in $(( $(date +%s) - T_START )) s"
}
trap cleanup EXIT

# --- the test app ------------------------------------------------------------
open -n "$TGT" --args --log "$OUT/target.jsonl" --control "$CT" --frame "$REGION" --max-seconds 170
wait_for "$OUT/target.jsonl" 'map(select(.ev=="ready"))|length>0' 10 || { say "test app did not start"; exit 6; }
TPID=$(jq -s 'map(select(.ev=="ready"))[0].pid' "$OUT/target.jsonl")
wait_for "$OUT/target.jsonl" 'map(select(.ev=="app_active"))|length>0' 4 || say "test app not active yet"
front() { "$R" frontmost | jq .pid; }
if [[ $(front) != "$TPID" ]]; then
    echo activate > "$CT/cmd"; sleep 0.5
fi
# Cooperative activation (macOS 14+) may refuse both; a click on the app's own
# window always activates it. Guarded like every other click.
if [[ $(front) != "$TPID" && $DRY != 1 ]]; then
    "$R" click $((TX + TW - 60)) $((TY + 20)) --expect "$TPID" --skip "$DOCKPID" >> "$OUT/clicks.jsonl"
    sleep 0.4
    record activation "{\"needed_click\":true,\"frontmost_is_target\":$(tf [ "$(front)" == "$TPID" ])}"
fi
check target_frontmost_at_start "$(tf [ "$(front)" == "$TPID" ])"
sleep 0.3

shot() { # name rect|display
    [[ $DRY == 1 ]] && return
    if [[ $2 == display ]]; then screencapture -x -D1 "$OUT/$P-$1.png"
    else screencapture -x -R"$2" "$OUT/$P-$1.png"; fi
}
shot 00-target-only "$REGION"

# --- overlay helpers ---------------------------------------------------------
ACK=0
start_overlay() { # control-dir tag args...
    local dir=$1 tag=$2; shift 2
    rm -rf "$dir"; mkdir -p "$dir"
    "$OVL" run --screen 0 --panel "$PX,$PY,$PW,$PH" --control "$dir" --log "$OUT/overlay-$tag.jsonl" \
        --tag "$tag" --max-seconds 150 "$@" &
    LASTPID=$!
    OPIDS+=("$LASTPID")
    wait_for "$dir/state.json" '.[0].pid' 5 || say "overlay $tag did not start"
}
cmdto() { # dir "cmd;cmd"
    ACK=$((ACK + 1))
    { echo "id $ACK"; tr ';' '\n' <<<"$2"; } > "$1/cmd.tmp"
    mv "$1/cmd.tmp" "$1/cmd"
    wait_for "$1/state.json" ".[0].ack == $ACK" 3 || say "no ack for $2"
}
cmd() { cmdto "$CO" "$1"; }
st() { jq -c "$1" "$CO/state.json"; }
stb() { jq -e "$1" "$CO/state.json" >/dev/null && echo true || echo false; }
tcount() { jq -s 'map(select(.ev=="mouse_down"))|length' "$OUT/target.jsonl"; }
tkeys() { jq -s 'map(select(.ev=="key_down"))|length' "$OUT/target.jsonl"; }
ocount() { st '.counts.mouse_down_main + .counts.mouse_down_proxy'; }
owin() { st '.counts.window_mouse_down'; }
okeys() { st '.counts.key_down'; }

# Pixel helpers: (global point, region origin) -> image pixel.
pix() { # file gx gy ox oy -> "r g b"
    "$R" pixel "$1" $(( ($2 - $4) * SCALE )) $(( ($3 - $5) * SCALE )) | jq -r '.pixels[0].rgb|map(tostring)|join(" ")'
}
luma() { awk -v r="$1" -v g="$2" -v b="$3" 'BEGIN{printf "%d", (r*299+g*587+b*114)/1000}'; }
close_rgb() { # "r g b" "r g b" tol
    awk -v a="$1" -v b="$2" -v t="$3" 'BEGIN{split(a,x," ");split(b,y," ");m=0;for(i=1;i<=3;i++){d=x[i]-y[i];if(d<0)d=-d;if(d>m)m=d};exit !(m<=t)}'
}
probe_overlay() { # tag file ox oy  (needs the 00 baseline)
    [[ $DRY == 1 ]] && return
    local tag=$1 f=$2 ox=$3 oy=$4 base="$OUT/$P-00-target-only.png"
    local thr bth pl bpl bes
    thr=$(pix "$f" $OX $OY "$ox" "$oy"); bth=$(pix "$base" $OX $OY $TX $TY)
    pl=$(pix "$f" $PPX $PPY "$ox" "$oy"); bpl=$(pix "$base" $PPX $PPY $TX $TY)
    bes=$(pix "$f" $BX $BY "$ox" "$oy")
    check "${tag}_app_visible_through_overlay" "$(tf close_rgb "$thr" "$bth" 3)" "{\"overlay\":\"$thr\",\"baseline\":\"$bth\"}"
    local l1 l0
    l1=$(luma $pl); l0=$(luma $bpl)
    check "${tag}_backplate_drawn" "$(tf [ $(( l1 * 100 )) -lt $(( l0 * 60 )) ])" "{\"panel_luma\":$l1,\"app_luma\":$l0,\"panel\":\"$pl\",\"beside\":\"$bes\"}"
}

# One click, attributed to whoever logged a mouse-down.
CLICKS=$OUT/clicks.jsonl
click_at() { # kind(check|matrix) name x y want
    local kind=$1 name=$2 x=$3 y=$4 want=$5
    if [[ $DRY == 1 ]]; then record skipped "{\"name\":\"$name\"}"; return; fi
    local t0 o0 w0 t1 o1 w1 got hit f out
    t0=$(tcount); o0=$(ocount); w0=$(owin)
    out=$("$R" click "$x" "$y" --expect "$TPID" --skip "$OPID,$DOCKPID")
    echo "$out" >> "$CLICKS"
    if jq -e .refused <<<"$out" >/dev/null 2>&1; then
        check "$name" false "{\"refused\":$out}"; return
    fi
    sleep 0.25
    t1=$(tcount); o1=$(ocount); w1=$(owin)
    got=none
    (( t1 > t0 )) && got=target
    if (( o1 > o0 )); then [[ $got == target ]] && got=both || got=overlay; fi
    [[ $got == none ]] && (( w1 > w0 )) && got=overlay-window-only
    hit=$("$R" hit "$x" "$y" | jq -r --argjson t "$TPID" --argjson o "$OPID" \
        'if .pid==$t then "target" elif .pid==$o then "overlay" else "other:\(.layer)" end')
    f=$(front)
    local detail="{\"want\":\"$want\",\"got\":\"$got\",\"windowNumberAtPoint\":\"$hit\",\"frontmost_is_target\":$(tf [ "$f" == "$TPID" ]),\"overlay_key\":$(st .is_key),\"at\":[$x,$y]}"
    if [[ $kind == check ]]; then check "$name" "$(tf [ "$got" == "$want" ])" "$detail"
    else record matrix "{\"name\":\"$name\",\"pass\":$(tf [ "$got" == "$want" ]),\"detail\":$detail}"; fi
}

# === B. Reading mode, InputRegion::Empty ======================================
say "B: reading, empty region"
start_overlay "$CO" main --mode reading --region empty --strategy toggle-poll
OPID=$LASTPID
sleep 0.4
cp "$CO/state.json" "$OUT/state-01-reading.json"
check overlay_level_is_screensaver "$(stb '.level==1000')" "$(st .level)"
check overlay_collection_behaviour "$(stb '.collection==262481')" "$(st .collection)"
check overlay_style_borderless_nonactivating "$(stb '.style_mask==128')" "$(st .style_mask)"
check overlay_hides_on_deactivate_off "$(stb '.hides_on_deactivate==false')"
check reading_ignores_mouse_events "$(stb '.ignoring==true')"
check overlay_cannot_become_key_or_main "$(stb '.can_become_key==false and .can_become_main==false and .is_key==false')"
check overlay_app_never_active "$(stb '.app_active==false')"
check focus_unchanged_after_overlay_show "$(tf [ "$(front)" == "$TPID" ])"
check target_still_key_after_overlay_show "$(tf jq -s -e 'map(select(.ev=="window_resign_key"))|length==0' "$OUT/target.jsonl")"
# occlusionState lags the window's appearance: attended3 read false right
# after the show and true later over full screen. The overlay writes its state
# only after a command, so re-send the current mode and region (no change)
# until it turns visible, and record how long that took.
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
occ_t0=$(ms); occ_ms=null
for _ in $(seq 1 40); do
    cmd "mode reading;region empty"
    if [[ $(stb '.occlusion_visible') == true ]]; then occ_ms=$(( $(ms) - occ_t0 )); break; fi
    sleep 0.1
done
record occlusion_lag "{\"ms_until_visible_after_first_check\":$occ_ms}"
check overlay_visible_on_active_space "$(stb '.on_active_space and .occlusion_visible and .is_visible')" "$(st '{on_active_space,occlusion_visible,is_visible}')"
check retina_backing_scale_2 "$(stb '.window_scale==2 and .screen_scale==2')" "$(st '[.window_scale,.screen_scale]')"
check overlay_covers_whole_screen "$(stb ".frame==[0,0,$SW,$SH]")" "$(st .frame)"
"$R" windows --pids "$TPID,$OPID" > "$OUT/windows-01-reading.json"
check windowserver_layer_1000 "$(tf jq -e --argjson o "$OPID" 'map(select(.pid==$o))[0].layer==1000' "$OUT/windows-01-reading.json")"
shot 01-reading-over-window "$REGION"
probe_overlay reading "$OUT/$P-01-reading-over-window.png" $TX $TY
click_at check reading_click_on_panel_reaches_app $PTX $PTY target
click_at check reading_click_outside_reaches_app $OX $OY target
if [[ $DRY != 1 ]]; then
    k0=$(tkeys)
    "$R" keys abc --expect-front "$TPID" >> "$CLICKS"
    sleep 0.3
    check reading_keys_reach_app "$(tf [ $(( $(tkeys) - k0 )) -eq 3 ])"
    check reading_overlay_gets_no_keys "$(stb '.counts.key_down==0')"
fi

# === C. Reading mode with InputRegion::Rects([grip]): the five strategies =====
say "C: grip region strategies"
for s in toggle-poll toggle-monitor hittest alpha proxy; do
    cmd "strategy $s;region grip"
    sleep 0.2
    record strategy_state "{\"strategy\":\"$s\",\"ignoring\":$(st .ignoring),\"proxy\":$(st .proxy)}"
    click_at matrix "grip/$s/grip" $GX $GY overlay
    click_at matrix "grip/$s/panel-text" $PTX $PTY target
    click_at matrix "grip/$s/outside" $OX $OY target
done
# The proxy again, with a barely visible fill (alpha 0.01) instead of alpha 0.
cmd "proxy-alpha 0.01;strategy proxy;region grip"
sleep 0.2
click_at matrix "grip/proxy-a0.01/grip" $GX $GY overlay
click_at matrix "grip/proxy-a0.01/outside" $OX $OY target
cmd "proxy-alpha 0"

# Races: move into / out of the grip and click after a short delay.
if [[ $DRY != 1 ]]; then
    for s in toggle-poll toggle-monitor; do
        cmd "strategy $s;region grip"
        sleep 0.2
        for d in 0 10 40; do
            for trial in 1 2 3; do
                for dir in in out; do
                    if [[ $dir == in ]]; then a=($OX $OY $GX $GY); want=overlay; else a=($GX $GY $OX $OY); want=target; fi
                    t0=$(tcount); o0=$(ocount); w0=$(owin)
                    out=$("$R" race "${a[@]}" 150 $d --expect "$TPID" --skip "$OPID,$DOCKPID")
                    sleep 0.25
                    t1=$(tcount); o1=$(ocount); w1=$(owin)
                    got=none; (( t1 > t0 )) && got=target; (( o1 > o0 || w1 > w0 )) && got=overlay
                    # A refused click has no t_move: record null, never an empty value.
                    tm=$(jq '.t_move // null' <<<"$out" 2>/dev/null); tm=${tm:-null}
                    lat=null
                    if [[ $tm != null ]]; then
                        lat=$(jq -s --argjson tm "$tm" --argjson want "$([[ $dir == in ]] && echo false || echo true)" \
                            '([.[]|select(.ev=="ignores" and .value==$want and .t>=$tm)][0].t // null) as $x | if $x == null then null else $x - $tm end' "$OUT/overlay-main.jsonl")
                        lat=${lat:-null}
                    fi
                    record race "{\"strategy\":\"$s\",\"dir\":\"$dir\",\"delay_ms\":$d,\"trial\":$trial,\"want\":\"$want\",\"got\":\"$got\",\"toggle_latency_ms\":$lat}"
                done
            done
        done
        # Idle CPU of the strategy, pointer still, 2 s.
        c0=$(ps -o time= -p "$OPID"); sleep 2; c1=$(ps -o time= -p "$OPID")
        record idle_cpu "{\"strategy\":\"$s\",\"before\":\"$c0\",\"after\":\"$c1\"}"
    done
fi

# === D. Arrange mode (InputRegion::Full) ======================================
say "D: arrange"
cmd "strategy toggle-poll;region grip;mode arrange"
sleep 0.3
check arrange_takes_mouse_events "$(stb '.ignoring==false')"
shot 02-arrange "$REGION"
click_at check arrange_click_on_panel_taken_by_overlay $PTX $PTY overlay
click_at check arrange_click_outside_taken_by_overlay $OX $OY overlay
check arrange_focus_unchanged "$(tf [ "$(front)" == "$TPID" ])"
check arrange_overlay_not_key "$(stb '.is_key==false and .app_active==false')"
check arrange_target_kept_key "$(tf jq -s -e 'map(select(.ev=="window_resign_key" or .ev=="app_inactive"))|length==0' "$OUT/target.jsonl")"
if [[ $DRY != 1 ]]; then
    k0=$(tkeys)
    "$R" keys xyz --expect-front "$TPID" >> "$CLICKS"
    sleep 0.3
    check arrange_keys_reach_app "$(tf [ $(( $(tkeys) - k0 )) -eq 3 ])"
    check arrange_overlay_gets_no_keys "$(stb '.counts.key_down==0')"
    t0=$(tcount)
    p0=$(st .panel)
    "$R" drag $PPX $PPY $((PPX + 150)) $((PPY - 60)) 8 --expect "$TPID" --skip "$OPID,$DOCKPID" >> "$CLICKS"
    sleep 0.3
    p1=$(st .panel)
    check drag_moved_panel "$(tf jq -n -e --argjson a "$p0" --argjson b "$p1" '(($b[0]-$a[0])-150|fabs)<=1 and (($b[1]-$a[1])+60|fabs)<=1')" "{\"before\":$p0,\"after\":$p1}"
    check drag_not_seen_by_app "$(tf [ "$(tcount)" == "$t0" ])"
    shot 03-after-drag "$REGION"
fi
cmd "panel $PX $PY $PW $PH;mode reading;region empty"
click_at check reading_again_click_reaches_app $PTX $PTY target

# === E. Capture exclusion: sharingType = none ===================================
say "E: sharing none"
cmd "sharing none"
sleep 0.3
"$R" windows --pids "$OPID" > "$OUT/windows-02-sharing-none.json"
shot 04-sharing-none "$REGION"
if [[ $DRY != 1 ]]; then
    pl=$(pix "$OUT/$P-04-sharing-none.png" $PPX $PPY $TX $TY); bpl=$(pix "$OUT/$P-00-target-only.png" $PPX $PPY $TX $TY)
    record capture_exclusion "{\"sharing_state\":$(jq '.[0].sharing_state' "$OUT/windows-02-sharing-none.json"),\"panel_pixel\":\"$pl\",\"baseline\":\"$bpl\",\"overlay_absent_from_screencapture\":$(tf close_rgb "$pl" "$bpl" 3)}"
fi
cmd "sharing readonly"

# === F. Keyboard on demand ====================================================
say "F: keyboard on demand"
cmd "keyboard ondemand;mode arrange"
sleep 0.2
click_at matrix ondemand/click-panel $PTX $PTY overlay
sleep 0.2
record ondemand_state "{\"overlay_key\":$(st .is_key),\"overlay_app_active\":$(st .app_active),\"frontmost_is_target\":$(tf [ "$(front)" == "$TPID" ])}"
if [[ $DRY != 1 ]]; then
    k0=$(tkeys); ok0=$(okeys)
    "$R" keys q --expect-front "$TPID,$OPID" >> "$CLICKS"
    sleep 0.3
    record ondemand_keys "{\"app_keys\":$(( $(tkeys) - k0 )),\"overlay_keys\":$(( $(okeys) - ok0 ))}"
fi
cmd "keyboard none;mode reading;region empty"
click_at matrix ondemand/click-app-to-restore $OX $OY target
sleep 0.2
record after_ondemand "{\"overlay_key\":$(st .is_key),\"frontmost_is_target\":$(tf [ "$(front)" == "$TPID" ])}"

# === G. Full screen ===========================================================
say "G: full screen"
echo fullscreen > "$CT/cmd"
wait_for "$OUT/target.jsonl" 'map(select(.ev=="fullscreen_entered"))|length>0' 8 || say "no fullscreen_entered"
sleep 1.0
cmd "noop"   # refresh state.json without touching the window
cp "$CO/state.json" "$OUT/state-05-fullscreen.json"
check fullscreen_app_frontmost "$(tf [ "$(front)" == "$TPID" ])"
check fullscreen_overlay_on_active_space "$(stb '.on_active_space and .occlusion_visible')" "$(st '{on_active_space,occlusion_visible,is_visible}')"
"$R" windows --pids "$TPID,$OPID" > "$OUT/windows-05-fullscreen.json"
shot 05-reading-over-fullscreen display
if [[ $DRY != 1 ]]; then
    f="$OUT/$P-05-reading-over-fullscreen.png"
    pl=$(pix "$f" $PPX $PPY 0 0); bes=$(pix "$f" $BX $BY 0 0); ab=$(pix "$f" $OX $OY 0 0)
    check fullscreen_backplate_drawn "$(tf [ $(( $(luma $pl) * 100 )) -lt $(( $(luma $bes) * 60 )) ])" "{\"panel\":\"$pl\",\"beside\":\"$bes\"}"
    check fullscreen_app_visible_through_overlay "$(tf close_rgb "$ab" "$bes" 3)" "{\"above\":\"$ab\",\"beside\":\"$bes\"}"
fi
click_at check fullscreen_reading_click_reaches_app $PTX $PTY target
cmd "mode arrange"
sleep 0.2
shot 06-arrange-over-fullscreen display
click_at check fullscreen_arrange_click_taken_by_overlay $PTX $PTY overlay
check fullscreen_focus_unchanged "$(tf [ "$(front)" == "$TPID" ])"
cmd "mode reading;region empty"

# Which collection behaviours / policies reach the full-screen Space?
say "G2: collection behaviour controls"
CN=$OUT/ctl/control
NPX=$((PX)); NPY=$((PY - 200))
for v in "none|accessory" "all-spaces|accessory" "fs-aux|accessory" "all-spaces,fs-aux|accessory" \
         "all-spaces,all-apps,fs-aux,stationary,ignores-cycle|regular" "move-to-active,fs-aux|accessory"; do
    coll=${v%|*}; pol=${v#*|}
    tag="ctl-${coll//,/+}-$pol"
    rm -rf "$CN"; mkdir -p "$CN"
    "$OVL" run --screen 0 --panel "$NPX,$NPY,$PW,$PH" --control "$CN" --log "$OUT/overlay-controls.jsonl" \
        --tag "$tag" --max-seconds 10 --mode reading --region empty --collection "$coll" --policy "$pol" &
    cp_pid=$!; OPIDS+=("$cp_pid")
    wait_for "$CN/state.json" '.[0].pid' 5
    sleep 0.6
    vis=$(jq -c '{on_active_space,occlusion_visible,is_visible,collection,activation_policy,app_active}' "$CN/state.json")
    pixel=null
    if [[ $DRY != 1 ]]; then
        screencapture -x -D1 "$OUT/control.png"
        pl=$(pix "$OUT/control.png" $((NPX + PW - 30)) $((NPY + PH / 2)) 0 0)
        pixel="\"$pl\""
    fi
    record fullscreen_control "{\"collection\":\"$coll\",\"policy\":\"$pol\",\"state\":$vis,\"panel_pixel\":$pixel,\"frontmost_is_target\":$(tf [ "$(front)" == "$TPID" ])}"
    echo quit > "$CN/cmd"; sleep 0.3; kill "$cp_pid" 2>/dev/null
done
rm -f "$OUT/control.png"
echo fullscreen > "$CT/cmd"
wait_for "$OUT/target.jsonl" 'map(select(.ev=="fullscreen_exited"))|length>0' 8 || say "no fullscreen_exited"
sleep 0.8

# === H. CAMetalLayer content (what wgpu/iced will use) =========================
say "H: metal"
echo quit > "$CO/cmd"; sleep 0.4
start_overlay "$CO" metal --content metal --mode reading --region empty --strategy toggle-poll
OPID=$LASTPID
sleep 0.4
shot 07-metal-reading "$REGION"
probe_overlay metal "$OUT/$P-07-metal-reading.png" $TX $TY
click_at check metal_reading_click_reaches_app $PTX $PTY target
for s in alpha toggle-poll; do
    cmd "strategy $s;region grip"
    sleep 0.2
    click_at matrix "metal/$s/grip" $GX $GY overlay
    click_at matrix "metal/$s/backplate" $PPX $PPY target
    click_at matrix "metal/$s/outside" $OX $OY target
done
echo quit > "$CO/cmd"; sleep 0.4

# === I. Launch through LaunchServices (like a user starting the app) ===========
say "I: launch via open"
CL=$OUT/ctl/launch
mkdir -p "$CL"
f0=$(front)
open -n "$OVL_APP" --args run --screen 0 --panel "$PX,$PY,$PW,$PH" --control "$CL" \
    --log "$OUT/overlay-launch.jsonl" --tag launch --max-seconds 8 --mode reading --region empty
wait_for "$CL/state.json" '.[0].pid' 6
sleep 0.8
LPID=$(jq .pid "$CL/state.json"); OPIDS+=("$LPID")
f1=$(front)
record launch_via_open "{\"frontmost_before_is_target\":$(tf [ "$f0" == "$TPID" ]),\"frontmost_after_is_target\":$(tf [ "$f1" == "$TPID" ]),\"frontmost_after_is_overlay\":$(tf [ "$f1" == "$LPID" ]),\"overlay_app_active\":$(jq .app_active "$CL/state.json")}"
echo quit > "$CL/cmd"; sleep 0.4
if [[ $(front) != "$TPID" && $DRY != 1 ]]; then
    OPID=$LPID click_at matrix launch/click-app-to-refocus $OX $OY target
fi

# === summary ==================================================================
jq -s '{checks: (map(select(.kind=="check"))|length),
        passed: (map(select(.kind=="check" and .pass))|length),
        failed: [ .[]|select(.kind=="check" and (.pass|not))|.check ]}' "$RES" > "$OUT/summary.json"
say "summary $(jq -c . "$OUT/summary.json")"
echo done > "$OUT/status"
