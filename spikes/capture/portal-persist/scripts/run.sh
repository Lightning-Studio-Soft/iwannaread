#!/usr/bin/env bash
# Portal ScreenCast WINDOW source with persist_mode=2, with the picker driven by
# injected input, on one desktop's real portal backend. From the repo root:
#
#   nix develop -c spikes/capture/portal-persist/scripts/run.sh kde 140
#   nix develop -c spikes/capture/portal-persist/scripts/run.sh cosmic 142
#   nix develop .#gnome -c spikes/capture/portal-persist/scripts/run.sh gnome 144
#   (optional third argument: evidence dir, default
#    docs/verification/phase0/capture/portal-persist/<desktop>)
#
# Phases, each a fresh client process asking for types=WINDOW, persist_mode=2:
#   run1          no token: the picker appears, injected clicks pick the game.
#   run2-portals  token from run1, after stopping and restarting PipeWire,
#                 WirePlumber, the permission store, the backend and the frontend.
#                 Same compositor, same game window.
#   run2-relaunch token from the previous phase, after the portal stack restart
#                 and a game relaunch (same title), compositor kept.
#   run2-full     token from the previous phase, after stopping everything,
#                 including the compositor, and relaunching the game.
# When a run2 phase shows the picker, it is recorded, then picked again with the
# same clicks, so the next phase still has a token to try.
#
# Evidence per phase: screenshots before Start, of any picker, after each click
# and after Start; the compositor's window list before/during/after Start; the
# client's JSON and log; the best PipeWire frame cropped to the window content
# and its pixel probe; the permission store. Summary in <desktop>-summary.txt.
set -uo pipefail
# Nothing started here may name the real login session (the GNOME env file
# does not unset these; the nested one does).
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
desk=${1:?usage: run.sh <kde|cosmic|gnome> <number> [out-dir]}; num=${2:?number}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
# shellcheck source=../../../../scripts/rt.sh
source "$repo/scripts/rt.sh"
cd "$repo"
out=${3:-$repo/docs/verification/phase0/capture/portal-persist/$desk}
mkdir -p "$out"; out=$(cd "$out" && pwd)
# IWR_PP_VARIANT=desktop-file (gnome only): the game runs on XWayland (WM_CLASS
# iwr-stimulus) and gnome-shell sees an iwr-stimulus.desktop, so GNOME gives it
# a stable app id instead of "window:<N>". Evidence prefix gnome-desktopfile-.
variant=${IWR_PP_VARIANT:-}
P=$desk$([ -n "$variant" ] && echo "-${variant//-/}")
rm -f "$out/$P"-[0-9][0-9]-* "$out/$P"-run* "$out/$P"-{summary.txt,matrix.csv,portal-stack.txt,backend.log,frontend.log}
work=$repo/.cache/portal-persist/run-$P
state=$work/state; persist=$work/persist
rm -rf "$work"; mkdir -p "$state" "$persist"
bin=$here/../target/release/iwr-portal-window
(cd "$here/.." && cargo build --release -q) || exit 1
DESK=$(tr '[:lower:]' '[:upper:]' <<<"$desk")
appid=io.github.iwannaread.PortalWindow
summary=$out/$P-summary.txt
: >"$summary"
note() { echo "$*" | tee -a "$summary"; }

sp() { nix build --no-link --print-out-paths "nixpkgs#$1" 2>/dev/null | head -n1; }
GST_LAUNCH="$(sp gst_all_1.gstreamer.bin)/bin/gst-launch-1.0"
GST_PLUGIN_SYSTEM_PATH_1_0="$(sp gst_all_1.gstreamer.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-base.out)/lib/gstreamer-1.0:$(sp gst_all_1.gst-plugins-good.out)/lib/gstreamer-1.0:$(sp pipewire.out)/lib/gstreamer-1.0"
export GST_LAUNCH GST_PLUGIN_SYSTEM_PATH_1_0 GST_REGISTRY=$work/gst-registry.bin
# Qt and PipeWire log to the host journal when stderr is not a tty.
export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false

case "$desk" in
kde) W=1280; H=800 ;;
cosmic) W=1280; H=800 ;;
gnome) W=1920; H=1080 ;;
*) echo "unknown desktop $desk" >&2; exit 2 ;;
esac

guard() { # the env of every client must be this harness session's
  case "$XDG_RUNTIME_DIR" in */iwr-rt"$num") ;; *) echo "refusing: XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
  case "${DBUS_SESSION_BUS_ADDRESS:-}" in "" | *"/run/user/"*) echo "refusing: live session bus" >&2; exit 2 ;; esac
}
comp_start() {
  case "$desk" in
  kde) "$here/kwin-virtual.sh" start "$num" "$state" ;;
  cosmic) "$repo/scripts/nested/session.sh" start cosmic "$num" "$state" ;;
  gnome) "$repo/scripts/gnome/session.sh" start "$num" "$state" ;;
  esac >>"$work/harness.log" 2>&1 || { note "FATAL: compositor did not start (see $work/harness.log)"; exit 1; }
}
comp_stop() {
  case "$desk" in
  kde) "$here/kwin-virtual.sh" stop "$state" ;;
  cosmic) "$repo/scripts/nested/session.sh" stop "$state" ;;
  gnome) "$repo/scripts/gnome/session.sh" stop "$state" ;;
  esac >>"$work/harness.log" 2>&1
}
game_pid=""
game_start() { # game_start <launch number>
  (
    source "$state/env"; guard
    # The desktop-file variant: XWayland only (DISPLAY is the session's own :<num>).
    [ "$variant" = desktop-file ] && unset WAYLAND_DISPLAY
    exec "$repo/target/debug/iwr-stimulus" --title "Stimulus VN" --line "PORTAL PERSIST $DESK launch $1" \
      --size 800x500 --log "$work/game$1.jsonl" >"$work/game$1.stderr" 2>&1 </dev/null
  ) &
  game_pid=$!
  for _ in $(seq 60); do
    "$here/windows.sh" "$desk" "$state" 2>/dev/null | grep -q 'Stimulus VN' && break
    sleep 0.25
  done
  if [ "$variant" = desktop-file ]; then
    # winit sets no WM_CLASS on X11 and no app_id on Wayland (tools/stimulus has no
    # flag for it), so give the X11 window the WM_CLASS a real game would carry.
    # gnome-shell re-resolves the app on notify::wm-class (shell-window-tracker.c:566).
    (
      source "$state/env"; guard
      # By pid: Mutter's frame window carries the same title.
      # Set it once the window is up (set too early, it read back empty), then check.
      for _ in 1 2 3 4 5; do
        for wid in $(xdotool search --pid "$game_pid" --name '^Stimulus VN$'); do
          xdotool set_window --classname iwr-stimulus --class iwr-stimulus "$wid"
        done
        sleep 1
        "$repo/scripts/gnome/eval.sh" "$state" 'global.get_window_actors().map(a => imports.gi.Shell.WindowTracker.get_default().get_window_app(a.meta_window).get_id())' |
          grep -q iwr-stimulus.desktop && { echo "game (pid $game_pid) now has GNOME app id iwr-stimulus.desktop"; break; }
      done
    ) >>"$work/harness.log" 2>&1
  fi
  sleep 1.5
}
game_stop() { [ -n "$game_pid" ] && kill "$game_pid" 2>/dev/null; game_pid=""; sleep 0.5; }
stack_start() {
  "$here/portals.sh" start "$desk" "$state" "$persist" >>"$work/harness.log" 2>&1 || { note "FATAL: portal stack did not start"; exit 1; }
  "$here/input.sh" "$desk" "$state" start >>"$work/harness.log" 2>&1 || { note "FATAL: input driver did not start"; exit 1; }
}
stack_stop() {
  local pids; pids=$(awk "{print \$1}" "$state/portal-pids" 2>/dev/null)
  "$here/input.sh" "$desk" "$state" stop >>"$work/harness.log" 2>&1
  "$here/portals.sh" stop "$state" >>"$work/harness.log" 2>&1
  for p in $pids; do kill -0 "$p" 2>/dev/null && note "WARNING: portal stack pid $p survived stop"; done
  return 0
}
cleanup() { stack_stop; game_stop; comp_stop; }
trap cleanup EXIT

shotn=0
shot_ev() { # shot_ev <desc>: numbered evidence screenshot; its path in $SHOT
  shotn=$((shotn + 1))
  SHOT=$out/$P-$(printf %02d "$shotn")-$1.png
  "$here/shot.sh" "$desk" "$state" "$SHOT"
}
park() { # the pointer away from everything (cursors appear in COSMIC screenshots)
  "$here/input.sh" "$desk" "$state" move $((W - 6)) $((H - 6)) >/dev/null 2>&1
}
windows() { "$here/windows.sh" "$desk" "$state" 2>/dev/null | jq -c . 2>/dev/null; }
picker_in() { # picker_in <windows json>: is the portal's own dialog a window?
  case "$desk" in
  kde) jq -e 'any(.[]; .resourceClass == "org.freedesktop.impl.portal.desktop.kde")' <<<"$1" >/dev/null 2>&1 ;;
  gnome) jq -e 'any(.stack_bottom_to_top[]; .wm_class == "xdg-desktop-portal-gnome")' <<<"$1" >/dev/null 2>&1 ;;
  cosmic) return 1 ;; # a layer-shell surface: no protocol lists it, see diff_px
  esac
}
picker_rect() { # x y w h of the picker window
  case "$desk" in
  kde) jq -r '.[] | select(.resourceClass == "org.freedesktop.impl.portal.desktop.kde") | .geometry | map(tostring) | join(" ")' <<<"$1" | head -n1 ;;
  gnome) jq -r '.stack_bottom_to_top[] | select(.wm_class == "xdg-desktop-portal-gnome") | .rect | map(tostring) | join(" ")' <<<"$1" | head -n1 ;;
  esac
}
diff_px() { # diff_px <a.png> <b.png>: pixels that differ (GNOME: below the top bar, whose clock ticks)
  local crop=()
  [ "$desk" = gnome ] && crop=(-crop "${W}x$((H - 32))+0+32" +repage)
  magick compare -metric AE -fuzz 3% \( "$1" "${crop[@]}" \) \( "$2" "${crop[@]}" \) null: 2>&1 | awk '{print int($1)}'
}
click() { "$here/input.sh" "$desk" "$state" click "$1" "$2"; }
pick() { # pick <tag> <windows json>: the injected clicks, a screenshot after each
  local x y w h
  case "$desk" in
  kde)
    # Single-selection dialog: clicking the window's card selects it and accepts
    # (PipeWireLayout.qml:79-82). "Allow restoring on future sessions" is on by default.
    read -r x y w h <<<"$(picker_rect "$2")"
    note "  $1: KDE picker at [$x,$y,${w}x$h]; click the 'Stimulus VN' card at $((x + w / 2)),$((y + 215))"
    click $((x + w / 2)) $((y + 215)); sleep 1.5
    shot_ev "$1-after-click-card" ;;
  cosmic)
    # Layer-shell dialog centred on the 1280x800 output: the window row, then Share.
    note "  $1: COSMIC picker; click the 'Stimulus VN' row at 478,417, then Share at 866,491"
    click 478 417; sleep 0.8
    shot_ev "$1-after-click-row"
    click 866 491; sleep 1.5
    shot_ev "$1-after-click-share" ;;
  gnome)
    # New windows are listed first (shellintrospect.c:298), so row 1 is the
    # dialog itself ("Share Screen") and row 2 the game. Then Share, top right.
    # "Remember this selection" is on by default.
    read -r x y w h <<<"$(picker_rect "$2")"
    note "  $1: GNOME picker at [$x,$y,${w}x$h]; click row 2 ('Stimulus VN') at $((x + 131)),$((y + 247)), then Share at $((x + 662)),$((y + 23))"
    click $((x + 131)) $((y + 247)); sleep 0.8
    shot_ev "$1-after-click-row"
    click $((x + 662)) $((y + 23)); sleep 1.5
    shot_ev "$1-after-click-share" ;;
  esac
}
probe_frame() { # probe_frame <buffer.png> <out.png> <probe.json>
  # Crop to the non-black bounding box (Mutter sends a monitor-sized buffer with
  # the window in the top-left corner), then sample two regions of the game:
  # its warm gradient (top left) and its navy dialogue box (bottom right).
  local bb wb hb xb yb
  bb=$(magick "$1" -alpha off -bordercolor black -border 1 -fuzz 3% -format '%@' info:)
  wb=${bb%%x*}; hb=${bb#*x}; hb=${hb%%+*}; xb=$(cut -d+ -f2 <<<"$bb"); yb=$(cut -d+ -f3 <<<"$bb")
  magick "$1" -alpha off -crop "${wb}x${hb}+$((xb - 1))+$((yb - 1))" +repage "$2"
  local fx='%[fx:mean.r] %[fx:mean.g] %[fx:mean.b]'
  local tl box
  tl=$(magick "$2" -crop "8%x10%+$((wb * 2 / 100))+$((hb * 20 / 100))" +repage -format "$fx" info:)
  box=$(magick "$2" -crop "12%x10%+$((wb * 80 / 100))+$((hb * 80 / 100))" +repage -format "$fx" info:)
  jq -n --arg buf "$(basename "$1")" --arg raw "$(magick identify -format '%wx%h' "$1")" --arg crop "${wb}x${hb}+$((xb - 1))+$((yb - 1))" \
    --arg tl "$tl" --arg box "$box" '
    def rgb: split(" ") | map(tonumber);
    ($tl | rgb) as $t | ($box | rgb) as $b |
    ($crop | capture("(?<w>[0-9]+)x(?<h>[0-9]+)") | {w: (.w|tonumber), h: (.h|tonumber)}) as $s |
    { buffer: $buf, buffer_size: $raw, content_crop: $crop,
      gradient_top_left_rgb: $t, dialogue_box_rgb: $b,
      checks: {
        size_is_game_window: ($s.w >= 760 and $s.w <= 840 and $s.h >= 480 and $s.h <= 560),
        top_left_is_warm_gradient: ($t[0] > 0.55 and $t[0] > $t[2] + 0.1),
        box_is_navy: ($b[2] > $b[0] + 0.03 and ($b | max) < 0.35) } }
    | .pass = (.checks | all)' >"$3"
}
pstore() { # pstore <file>: the permission store's screencast table
  (
    source "$state/env"; guard
    echo "# PermissionStore.List(\"screencast\")"
    dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore \
      org.freedesktop.impl.portal.PermissionStore.List string:screencast
    for t in $(dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore \
      org.freedesktop.impl.portal.PermissionStore.List string:screencast | grep -oE 'string "[^"]+"' | cut -d'"' -f2); do
      echo "# PermissionStore.Lookup(\"screencast\", \"$t\")"
      dbus-send --print-reply --dest=org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore \
        org.freedesktop.impl.portal.PermissionStore.Lookup string:screencast "string:$t"
    done
  ) >"$1" 2>&1
}
app_ids() { # how the compositor/portal identifies the game window (the restore key)
  case "$desk" in
  kde) windows | jq -c '[.[] | {caption, resourceClass, desktopFileName}]' ;;
  cosmic) windows | jq -c '[.toplevels[] | {title, "app-id", identifier}]' ;;
  gnome) "$repo/scripts/gnome/eval.sh" "$state" 'global.get_window_actors().map(a => { const w = a.meta_window; const app = imports.gi.Shell.WindowTracker.get_default().get_window_app(w); return {title: w.title, wm_class: w.get_wm_class(), shell_app_id: app ? app.get_id() : null, stable_sequence: w.get_stable_sequence()}; })' ;;
  esac
}

declare -A R # results, per phase
phase() { # phase <tag>
  local tag=$1
  local log=$out/$P-$tag-client.log js=$out/$P-$tag-start.json t0 picker=0 how="" answered=0 cpid base after
  note "== $tag"
  for f in backend frontend; do echo "=== $tag $(date -Is) ===" >>"$state/portal-log/$f.log"; done
  park; sleep 0.8
  shot_ev "$tag-before-start"; base=$SHOT
  windows >"$out/$P-$tag-windows-before.json"
  app_ids >"$out/$P-$tag-game-identity.json" 2>&1
  note "  game window identity: $(cat "$out/$P-$tag-game-identity.json")"
  local tin; tin=$(cat "$work/token.txt" 2>/dev/null || true)
  note "  restore token in: ${tin:-none}"
  (
    source "$state/env"; source "$state/portal-env"; guard
    exec "$bin" --token-file "$work/token.txt" --app-id "$appid" --types window \
      --frames "$work/$tag-frame" --buffers 3 --grab-timeout 8 --hold 6
  ) >"$js" 2>"$log" </dev/null &
  cpid=$!
  for _ in $(seq 50); do grep -q 'Start sent' "$log" 2>/dev/null && break; sleep 0.1; done
  t0=$SECONDS
  : >"$out/$P-$tag-windows-during-start.jsonl"
  while ((SECONDS - t0 < 15)); do
    if grep -qE 'Start (answered|failed)' "$log"; then answered=1; break; fi
    local wl; wl=$(windows)
    echo "{\"t\":$((SECONDS - t0)),\"windows\":$wl}" >>"$out/$P-$tag-windows-during-start.jsonl"
    if picker_in "$wl"; then picker=1; how="window list"; break; fi
    if [ "$desk" = cosmic ]; then
      "$here/shot.sh" "$desk" "$state" "$work/poll.png" 2>/dev/null
      local d; d=$(diff_px "$base" "$work/poll.png")
      if [ "${d:-0}" -gt 5000 ]; then picker=1; how="screen diff ($d px changed)"; break; fi
    fi
    sleep 0.5
  done
  if [ "$picker" = 1 ]; then
    sleep 1.5
    local pw; pw=$(windows)
    echo "$pw" >"$out/$P-$tag-windows-picker.json"
    shot_ev "$tag-picker"; after=$SHOT
    note "  PICKER shown (detected by $how): $(basename "$after")"
    pick "$tag" "$pw"
    for _ in $(seq 100); do grep -qE 'Start (answered|failed)' "$log" && break; sleep 0.2; done
  elif [ "$answered" = 1 ]; then
    shot_ev "$tag-after-start"; after=$SHOT
    windows >"$out/$P-$tag-windows-after-start.json"
    local d; d=$(diff_px "$base" "$after")
    local pick_win=no; picker_in "$(cat "$out/$P-$tag-windows-after-start.json")" && pick_win=yes
    note "  no picker: Start answered with no input; picker window after Start: $pick_win; pixels changed vs before Start: $d ($(basename "$after"))"
    R[$tag.diff]=$d
  else
    note "  Start neither answered nor showed a picker within 15 s"
  fi
  for _ in $(seq 100); do grep -qE 'frames done|Start failed' "$log" && break; sleep 0.2; done
  # While the client still holds the session: every process of this session,
  # portal stack and client included, must be connected only inside it.
  "$here/audit.sh" "$state" >"$out/$P-$tag-isolation-audit.txt" 2>&1
  note "  isolation: $(tail -n1 "$out/$P-$tag-isolation-audit.txt")"
  wait "$cpid"; local st=$?
  note "  client: $(cat "$js") (exit $st)"
  R[$tag.picker]=$picker
  R[$tag.token_in]=${tin:-none}
  R[$tag.token_out]=$(jq -r '.new_restore_token // "none"' "$js" 2>/dev/null)
  R[$tag.start_ms]=$(jq -r '.start_ms // "?"' "$js" 2>/dev/null)
  # The best buffer: the last non-empty one.
  local best=""
  for f in "$work/$tag"-frame-buf*.png; do
    [ -e "$f" ] || continue
    awk -v m="$(magick "$f" -alpha off -format '%[fx:mean]' info:)" 'BEGIN { exit !(m > 0.02) }' && best=$f
  done
  if [ -n "$best" ]; then
    probe_frame "$best" "$out/$P-$(printf %02d $((shotn + 1)))-$tag-frame.png" "$out/$P-$tag-frame-probe.json"
    shotn=$((shotn + 1))
    R[$tag.frame]=$(jq -r 'if .pass then "yes" else "BAD" end' "$out/$P-$tag-frame-probe.json")
    note "  frame: $(jq -c . "$out/$P-$tag-frame-probe.json")"
  else
    R[$tag.frame]=no
    note "  frame: none"
  fi
  pstore "$out/$P-$tag-permission-store.txt"
}

note "# portal window persistence on $desk, $(date -Is), runtime dir $IWR_RT_BASE/iwr-rt$num"
note "# command: $0 $*"
t_begin=$(date '+%Y-%m-%d %H:%M:%S')
if [ "$variant" = desktop-file ]; then
  [ "$desk" = gnome ] || { note "FATAL: the desktop-file variant is for gnome"; exit 2; }
  mkdir -p "$work/xdg-data/applications"
  printf '[Desktop Entry]\nType=Application\nName=Stimulus VN (test game)\nExec=%s\nStartupWMClass=iwr-stimulus\n' \
    "$repo/target/debug/iwr-stimulus" >"$work/xdg-data/applications/iwr-stimulus.desktop"
  # gnome-shell (started by scripts/gnome/session.sh) inherits XDG_DATA_DIRS.
  export XDG_DATA_DIRS="$work/xdg-data:${XDG_DATA_DIRS:-/run/current-system/sw/share}"
  note "# variant desktop-file: the game runs on XWayland; $work/xdg-data/applications/iwr-stimulus.desktop is visible to gnome-shell"
fi
# ---- run1
comp_start; game_start 1; stack_start
cp "$state/portal-versions.txt" "$out/$P-portal-stack.txt"
phase run1
# ---- run2-portals: restart PipeWire, WirePlumber, permission store, backend, frontend
stack_stop
note "-- stopped PipeWire, WirePlumber, the permission store, the backend and the frontend (the client had exited)"
stack_start
phase run2-portals
# ---- run2-relaunch: portal stack restart and a new game window, same compositor
stack_stop; game_stop; game_start 2; stack_start
phase run2-relaunch
# ---- run2-full: everything restarted, compositor included
stack_stop; game_stop; comp_stop
sleep 1
note "-- stopped the compositor, the game and the portal stack; kept only $persist (the permission store DB)"
comp_start; game_start 3; stack_start
phase run2-full
stack_stop; game_stop; comp_stop
trap - EXIT
# Host user journal: lines written during this run by the programs this run
# starts (store paths of this run; another agent running the same builds at
# the same time would show up here too).
{
  echo "# journalctl --user --since \"$t_begin\" --until \"$(date '+%Y-%m-%d %H:%M:%S')\", lines per _EXE of this run's programs"
  journalctl --user --since "$t_begin" --no-pager -o verbose 2>/dev/null | grep -E '^\s+_EXE=' | sort | uniq -c |
    grep -E 'kwin|kbuildsycoca|kscreenlocker|xdg-desktop-portal|xdg-permission|pipewire|wireplumber|cosmic-comp|gnome-shell|mutter|Xwayland|Xvfb|iwr-|gst-launch|dbus-daemon' || echo "  none"
} >"$out/$P-host-journal.txt"
note "# host journal lines from this run's programs: $(tail -n +2 "$out/$P-host-journal.txt" | tr -s ' ' | tr '\n' ';')"

# ---- logs and the matrix row
grep -aE '===|screencast|ScreenCast|restore|Restore|persist|token|Registry|app id|XdpAppInfo|session' "$state/portal-log/frontend.log" | cut -c1-300 >"$out/$P-frontend.log"
sed -e 's/\x1b\[[0-9;]*m//g' -e 's/\(.\)\(=== run[^=]*===\)/\1\n\2/' "$state/portal-log/backend.log" | grep -avE 'iced_wgpu|wgpu_hal|wgpu_core|naga|cosmic_config::dbus|MESA|XDP: Monitoring|Vulkan|Gdk-INFO|Gdk-DEBUG' | cut -c1-400 >"$out/$P-backend.log"
cp "$state/log/compositor.log" "$work/compositor.log" 2>/dev/null
{
  echo "desktop,phase,token_in,token_out,start_ms,picker_shown,frame"
  for t in run1 run2-portals run2-relaunch run2-full; do
    echo "$P,$t,${R[$t.token_in]:-},${R[$t.token_out]:-},${R[$t.start_ms]:-},${R[$t.picker]:-},${R[$t.frame]:-}"
  done
} >"$out/$P-matrix.csv"
note "# matrix"; sed 's/^/  /' "$out/$P-matrix.csv" | tee -a "$summary"
sleep 1
# Every process this run started carries XDG_RUNTIME_DIR=$IWR_RT_BASE/iwr-rt$num.
left=""
for e in /proc/[0-9]*/environ; do
  p=${e#/proc/}; p=${p%/environ}
  [ "$p" = $$ ] && continue
  env_of=$(tr "\0" "\n" 2>/dev/null <"$e") || continue
  grep -qx "XDG_RUNTIME_DIR=$IWR_RT_BASE/iwr-rt$num" <<<"$env_of" && left="$left $p($(cat "/proc/$p/comm" 2>/dev/null))"
done
note "# processes left with this run's runtime dir: ${left:- none}"
