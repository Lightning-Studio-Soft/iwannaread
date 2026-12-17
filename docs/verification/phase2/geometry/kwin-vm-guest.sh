#!/usr/bin/env bash
# Runs inside the KDE Plasma VM (agent-notes/machines.md "KDE Plasma VM"),
# started by kwin-vm.sh, which copies it and the binaries to /tmp/g. KWin
# offers no window capture to apps (only the ScreenCast portal and its
# picker), so each phase asks the geometry chain directly with the frame
# size a window capture would deliver (`iwr-capture-probe geometry
# --frame-size`): exactly what a capture session's Frame::geometry is built
# from. References: KWin's own clientGeometry and fullScreen (a KWin script),
# and a full-screen screenshot (spectacle) in which
#   - the Wayland game's red tick marker sits at the reported content origin
#     (pixel probe just inside and just outside the corner), and
#   - the X11 game's own pixels (xwd of its X window) are found (NCC) at it.
# Phases: a Wayland game (iwr-stimulus) and an X11 game (x11-game), windowed
# and fullscreen, at scale 1 and at scale 2 (kscreen-doctor; X11 apps scale
# themselves at 200 %, Plasma's default, so X coordinates are pixels).
set -uo pipefail
g=/tmp/g; out=$g/out; rm -rf "$out"; mkdir -p "$out"
# shellcheck disable=SC1091
source "$g/devenv.sh"
export IWR_PROBE_IN_KDE_VM=1
cat /proc/loadavg >"$out/loadavg-start.txt"
xd=$(ls /tmp/.X11-unix 2>/dev/null | sed -n 's/^X//p' | head -n1)
export DISPLAY=:${xd:-0}
export XAUTHORITY=${XAUTHORITY:-$(ls /run/user/$(id -u)/xauth_* 2>/dev/null | head -n1)}
echo "DISPLAY=$DISPLAY XAUTHORITY=$XAUTHORITY" >"$out/x11-env.txt"
out_name=$(kscreen-doctor -j | jq -r '.outputs[] | select(.enabled) | .name' | head -n1)
kscreen-doctor -j >"$out/kscreen-start.json"
kwin_script() { # kwin_script <javascript>
  local js=$g/kwin-$RANDOM.js name=iwr$RANDOM id
  printf '%s\n' "$1" >"$js"
  id=$(dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript \
    "string:$js" "string:$name" | awk '/int32/ {print $2}')
  dbus-send --session --print-reply --dest=org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null
  sleep 0.3
  dbus-send --session --print-reply --dest=org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "string:$name" >/dev/null
}
# kwin_window <caption>: KWin's own view of the window, as JSON.
kwin_window() {
  local tag="IWR-GEO-$RANDOM" since; since=$(date '+%Y-%m-%d %H:%M:%S')
  kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$1\") console.log(\"$tag \" + JSON.stringify({
    caption: w.caption, client: [w.clientGeometry.x, w.clientGeometry.y, w.clientGeometry.width, w.clientGeometry.height],
    frame: [w.frameGeometry.x, w.frameGeometry.y, w.frameGeometry.width, w.frameGeometry.height],
    fullScreen: w.fullScreen, output: w.output.name, outputGeometry: [w.output.geometry.x, w.output.geometry.y,
    w.output.geometry.width, w.output.geometry.height]}));"
  for _ in $(seq 40); do
    journalctl --user --since "$since" -o cat 2>/dev/null | grep -o "$tag .*" | tail -n1 | cut -d' ' -f2- | grep . && return 0
    sleep 0.1
  done
  echo null
}
place() { kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$1\") { w.fullScreen = false;
  w.frameGeometry = {x: $2, y: $3, width: w.frameGeometry.width, height: w.frameGeometry.height}; workspace.activeWindow = w; }"; sleep 1; }
fullscreen() { kwin_script "for (const w of workspace.windowList()) if (w.caption === \"$1\") { w.fullScreen = $2; workspace.activeWindow = w; }"; sleep 1.5; }
wait_window() { for _ in $(seq 15); do [ "$(kwin_window "$1")" != null ] && return 0; sleep 0.2; done; return 1; }

n=0
# sample <tag> <caption> <wayland|x11>
sample() {
  local tag=$1 t=$2 kind=$3 nn; n=$((n + 1)); nn=$(printf '%02d' "$n")
  sleep 1
  kwin_window "$t" >"$out/$nn-$tag-kwin.json"
  local s fw fh; s=$(kscreen-doctor -j | jq -r --arg o "$out_name" '.outputs[] | select(.name == $o) | .scale')
  # The frame a window capture would deliver: the content in buffer pixels.
  fw=$(jq -r --argjson s "$s" '.client[2] * $s | round' "$out/$nn-$tag-kwin.json")
  fh=$(jq -r --argjson s "$s" '.client[3] * $s | round' "$out/$nn-$tag-kwin.json")
  rm -f "$out/$nn-$tag-screen.png"
  spectacle --background --nonotify --fullscreen --output "$out/$nn-$tag-screen.png" >/dev/null 2>&1
  for _ in $(seq 50); do [ -s "$out/$nn-$tag-screen.png" ] && break; sleep 0.1; done
  "$g/iwr-capture-probe" geometry --title "$t" --frame-size "${fw}x${fh}" >"$out/$nn-$tag-chain.json" 2>"$out/$nn-$tag-chain.stderr"
  "$g/iwr-capture-probe" geometry --title "$t" --frame-size "${fw}x${fh}" --provider kwin >"$out/$nn-$tag-kwin-alone.json" 2>&1
  if [ "$kind" = x11 ]; then
    "$g/iwr-capture-probe" geometry --title "$t" --frame-size "${fw}x${fh}" --provider xwayland >"$out/$nn-$tag-xwayland-alone.json" 2>&1
    local wid; wid=$(xwininfo -name "$t" 2>/dev/null | awk '/Window id:/ {print $4}')
    xwd -silent -id "$wid" | magick xwd:- "$out/$nn-$tag-xwd.png"
    "$g/iwr-capture-probe" locate --screen "$out/$nn-$tag-screen.png" --window "$out/$nn-$tag-xwd.png" \
      >"$out/$nn-$tag-locate.json" 2>/dev/null
  else
    echo null >"$out/$nn-$tag-xwayland-alone.json"; echo null >"$out/$nn-$tag-locate.json"
  fi
  # Red marker probe (Wayland game): physical pixels 4 logical units inside
  # and outside the reported content corner.
  local cx cy; read -r cx cy < <(jq -r '.geometry.global // [0,0] | "\(.[0]) \(.[1])"' "$out/$nn-$tag-chain.json")
  pix() { magick "$out/$nn-$tag-screen.png" -format '%[fx:int(255*p{'"$1"','"$2"'}.r)] %[fx:int(255*p{'"$1"','"$2"'}.g)] %[fx:int(255*p{'"$1"','"$2"'}.b)]' info: 2>/dev/null; }
  local inside outside
  inside=$(pix "$(awk -v c="$cx" -v s="$s" 'BEGIN{print int((c+4)*s)}')" "$(awk -v c="$cy" -v s="$s" 'BEGIN{print int((c+4)*s)}')")
  outside=$(pix "$(awk -v c="$cx" -v s="$s" 'BEGIN{print int((c-4)*s)}')" "$(awk -v c="$cy" -v s="$s" 'BEGIN{print int((c+4)*s)}')")
  jq -n --arg tag "$tag" --arg kind "$kind" --argjson s "$s" --arg inside "$inside" --arg outside "$outside" \
    --slurpfile k "$out/$nn-$tag-kwin.json" --slurpfile c "$out/$nn-$tag-chain.json" \
    --slurpfile ka "$out/$nn-$tag-kwin-alone.json" --slurpfile xa "$out/$nn-$tag-xwayland-alone.json" \
    --slurpfile loc "$out/$nn-$tag-locate.json" --arg fs "${fw}x${fh}" --arg load "$(cat /proc/loadavg)" '
    {n: '"$n"', tag: $tag, kind: $kind, scale: $s, frame_size: $fs, kwin: $k[0],
     chain: $c[0].geometry, chain_provider: $c[0].geometry.source,
     kwin_alone: $ka[0].geometry, xwayland_alone: ($xa[0].geometry // null),
     marker_inside_rgb: ($inside | split(" ") | map(tonumber? // null)),
     marker_outside_rgb: ($outside | split(" ") | map(tonumber? // null)),
     ncc: ($loc[0] // null), loadavg: $load}' >"$out/$nn-$tag.phase.json"
  echo "$nn $tag: kwin $(jq -c '[.kwin.client, .kwin.fullScreen]' "$out/$nn-$tag.phase.json") chain $(jq -c '.chain | [.global, .fullscreen, .source, .output]' "$out/$nn-$tag.phase.json")"
}

T="iwr kwin game"; X=iwr-game-x11
"$g/iwr-stimulus" --title "$T" --size 600x400 --animate-fps 5 >"$out/game.jsonl" 2>"$out/game.stderr" &
gp=$!
"$g/x11-game" --name "$X" --size 500x300 --pos 60,60 >"$out/x11-game.jsonl" 2>"$out/x11-game.stderr" &
xp=$!
wait_window "$T" || echo "the Wayland game never mapped" | tee -a "$out/failures.txt"
wait_window "$X" || echo "the X11 game never mapped" | tee -a "$out/failures.txt"
for sc in 1 2; do
  kscreen-doctor "output.$out_name.scale.$sc" >"$out/kscreen-scale-$sc.log" 2>&1; sleep 3
  kscreen-doctor -j >"$out/kscreen-scale-$sc.json"
  if [ "$sc" = 1 ]; then tp="100 300" xp_="300 100"; else tp="20 30" xp_="40 40"; fi
  place "$T" $tp; sample "s$sc-windowed" "$T" wayland
  fullscreen "$T" true; sample "s$sc-fullscreen" "$T" wayland; fullscreen "$T" false
  place "$X" $xp_; sample "s$sc-x11-windowed" "$X" x11
  fullscreen "$X" true; sample "s$sc-x11-fullscreen" "$X" x11; fullscreen "$X" false
done
kscreen-doctor "output.$out_name.scale.1" >/dev/null 2>&1
kill "$gp" "$xp" 2>/dev/null
cat /proc/loadavg >"$out/loadavg-end.txt"
jq -s '.' "$out"/*.phase.json >"$out/phases.json"
echo done
