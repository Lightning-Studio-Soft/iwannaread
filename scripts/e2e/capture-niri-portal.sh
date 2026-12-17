#!/usr/bin/env bash
# niri window capture through the portal: niri 26.04 has no
# ext-image-copy-capture (only wlr-screencopy, output-only), so a window
# source on niri must come from xdg-desktop-portal-gnome, which drives niri's
# Mutter-compatible ScreenCast D-Bus API. Run from the repo root:
#
#   nix develop .#gnome -c scripts/e2e/capture-niri-portal.sh <display-number> <out-dir>
#
# - niri runs with IWR_NIRI_DBUS=1 (session.sh adds `debug {
#   dbus-interfaces-in-non-session-instances }`; `niri --session` would touch
#   the real systemd user session).
# - The portal stack is spikes/capture/portal-persist/scripts/portals.sh gnome,
#   with GSK_RENDERER=cairo: the picker's default Vulkan renderer hands niri
#   GPU dmabufs, which nested niri on llvmpipe cannot import, and it drops
#   the picker's connection.
# - The picker (types=WINDOW) is clicked with xdotool on the session's Xvfb.
# Records what happens. In this harness niri answers RecordWindow and then
# fails with "no GBM device available": nested on Xvfb it renders with
# llvmpipe and has no render node to allocate stream buffers from.
# Writes <out>/niri-portal-* and <out>/niri-portal-results.json.
set -uo pipefail
unset XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_CLASS
num=${1:?display number}; out=${2:?out dir}
repo=$(cd "$(dirname "$0")/../.." && pwd)
pp=$repo/spikes/capture/portal-persist/scripts
bin=$repo/target/debug
mkdir -p "$out"; out=$(cd "$out" && pwd)
P=niri-portal
rm -f "$out/$P"-*
work=$repo/.cache/sessions/niri-portal-$num; rm -rf "$work"; mkdir -p "$work"
state=$work/state; persist=$work/persist; mkdir -p "$persist/data/applications"
export QT_FORCE_STDERR_LOGGING=1 PIPEWIRE_LOG_SYSTEMD=false
IWR_NIRI_DBUS=1 "$repo/scripts/nested/session.sh" start niri "$num" "$state" >"$work/harness.log" 2>&1 || { cat "$work/harness.log"; exit 1; }
pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null; done; "$pp/portals.sh" stop "$state"; "$repo/scripts/nested/session.sh" stop "$state"; }
trap cleanup EXIT
# shellcheck disable=SC1091
source "$state/env"
case "$XDG_RUNTIME_DIR" in "/tmp/claude-1000/iwr-rt$num") ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ListNames |
  grep -o 'string "[^"]*"' | grep -v '":' >"$out/$P-bus-names.txt"
appid=io.github.iwannaread.CaptureProbe
printf '[Desktop Entry]\nType=Application\nName=iwannaread capture probe\nExec=%s\nNoDisplay=true\n' "$bin/iwr-capture-probe" \
  >"$persist/data/applications/$appid.desktop"
# Software GL for clients: nested niri on llvmpipe cannot import GPU dmabufs.
WGPU_BACKEND=gl LIBGL_ALWAYS_SOFTWARE=1 "$bin/iwr-stimulus" --title "Stimulus VN" --size 800x500 --log "$work/game.jsonl" >"$work/game.stderr" 2>&1 &
pids+=($!)
sleep 3
GSK_RENDERER=cairo "$pp/portals.sh" start gnome "$state" "$persist" >>"$work/harness.log" 2>&1 || { echo "portal stack failed"; exit 1; }
( source "$state/portal-env"; exec "$bin/iwr-capture-probe" portal --restore-key game --token-dir "$persist/tokens" \
   --app-id "$appid" --window-only --duration 4 --png-first "$out/$P-03-frame.png" ) >"$out/$P-client.json" 2>"$out/$P-client.log" &
probe=$!; pids+=($probe)
sleep 5
"$repo/scripts/nested/shot.sh" "$state" "$out/$P-01-picker.png"
# The picker lists two rows, "niri Dynamic Cast Target" and the game, in an
# order that changes between runs (niri's window map). Pick the game's row by
# the width of its label: "Stimulus VN" is about half as wide. Then Share.
# (Row centres and the Share button were read off the picker screenshot.)
label_w() { magick "$out/$P-01-picker.png" -crop "500x18+395+$(($1 - 9))" +repage -colorspace gray -threshold 50% -trim -format '%w' info: 2>/dev/null; }
w1=$(label_w 337); w2=$(label_w 392)
row=337; [ "${w2:-999}" -lt "${w1:-999}" ] && row=392
echo "picker label widths: row 337: $w1 px, row 392: $w2 px; the game is the row at y=$row" | tee "$out/$P-row-choice.txt"
DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 440 "$row"; sleep 0.2
DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 440 $((row + 1)) click 1; sleep 1.2
"$repo/scripts/nested/shot.sh" "$state" "$out/$P-02-after-click-row.png"
DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 924 172; sleep 0.2
DISPLAY=$IWR_XVFB_DISPLAY xdotool mousemove 924 173 click 1
for _ in $(seq 20); do kill -0 "$probe" 2>/dev/null || break; sleep 0.5; done
grep -aE 'mutter_screen_cast|screencast|GBM' "$state/log/compositor.log" | sed -e 's/\x1b\[[0-9;]*m//g' | cut -c1-300 >"$out/$P-niri-log.txt"
grep -avE 'Gdk-INFO|SPIR-V|XDP: Monitoring|XDP: providing' "$state/portal-log/backend.log" | cut -c1-300 | tail -20 >"$out/$P-backend-log.txt"
streamed=$(jq -r '.frames // 0' "$out/$P-client.json" 2>/dev/null)
jq -n --arg names "$(tr '\n' ' ' <"$out/$P-bus-names.txt")" --arg niri "$(cat "$out/$P-niri-log.txt")" --argjson frames "${streamed:-0}" \
  --arg client "$(jq -r '.error // ""' "$out/$P-client.json" 2>/dev/null)" \
  '{desktop:"niri", pass:($frames > 0), frames:$frames,
    mutter_screencast_on_bus:($names | test("org.gnome.Mutter.ScreenCast")),
    niri_record_window_requested:($niri | test("record_window")),
    niri_error:([$niri | split("\n")[] | select(test("error"))] | first), client_error:$client,
    note:"nested niri on Xvfb has no GBM device, so it cannot allocate screencast buffers; untestable in this harness"}' \
  | tee "$out/$P-results.json"
