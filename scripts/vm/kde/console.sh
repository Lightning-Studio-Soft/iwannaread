#!/usr/bin/env bash
# A console through a capture card, end to end, in the KDE Plasma VM:
# iwr-hdmi-sim plays a fake console into the v4l2loopback node /dev/video20
# (configuration.nix); `iwannaread run`, started with no --capture, reads the
# capture card chosen in Settings ([console] in config.toml), shows the
# translated mirror on the Plasma screen, and serves the phone view, which
# headless Chromium opens as a phone would.
#
#   scripts/vm/kde/run.sh ssh "IWR_CHROMIUM=$(nix build --builders "" --inputs-from . nixpkgs#chromium --no-link --print-out-paths)/bin/chromium \
#     bash /repo/scripts/vm/kde/console.sh /tmp/console-vn vn"        # or rhythm
#   scripts/vm/kde/run.sh fetch /tmp/console-vn .cache/vm/kde/out/console-vn
#
# Needs release builds of iwannaread and iwr-hdmi-sim in /repo/.cache/vm/kde/bin
# (copied from the host; the guest runs them against the host's /nix/store).
# The console's lines advance one at a time: each must be read from the
# card's frames (CER ≤ 5%), translated, and drawn in the mirror before the next.
#
#   IWR_TRANSLATOR  opus-mt (default) | openrouter, with IWR_ENV_FILE holding
#                   OPENROUTER_API_KEY=… (read, never printed)
#   IWR_APP         dev (default): the dev-shell build in .cache/vm/kde/bin;
#                   flatpak: the installed Flatpak, as on a user's PC (the
#                   Fedora VM, scripts/vm/fedora/). IWR_FRESH=1 also deletes
#                   its data, so the first run downloads the models again.
set -uo pipefail
out=${1:?out dir}; scene=${2:-vn}
case $scene in vn | rhythm | images) ;; *) echo "console.sh: vn, rhythm or images" >&2; exit 2 ;; esac
[ -n "${WAYLAND_DISPLAY:-}" ] || { echo "run it in the Plasma session (scripts/vm/kde/run.sh ssh)" >&2; exit 2; }
B=/repo/.cache/vm/kde/bin
DEV=/dev/video20
lines=${IWR_LINES:-4}
app_mode=${IWR_APP:-dev}
APP_ID=com.lightningstudiosoft.iwannaread
cd /tmp || exit 1
state=/tmp/iwr-console-state
rm -rf "$state" "$out"; mkdir -p "$state" "$out"
if [ "$app_mode" = flatpak ]; then
  # The installed Flatpak: its settings live in its own ~/.var/app directory
  # and its control socket in the app's runtime directory (the launcher).
  # The guest's own programs (flatpak, spectacle) keep the system libraries;
  # only the test tools from /nix/store get the dev shell's.
  tools() { (source /repo/.cache/vm/kde/devenv.sh; exec "$@"); }
  [ "${IWR_FRESH:-0}" = 1 ] && rm -rf "${HOME:?}/.var/app/$APP_ID"
  rm -rf "${HOME:?}/.var/app/$APP_ID/config"
  cfgdir=$HOME/.var/app/$APP_ID/config/iwannaread
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/app/$APP_ID/iwannaread.sock
  # The first start downloads the models (134 MB) before anything else.
  slow=${IWR_SLOW_START:-3000}
else
  # shellcheck disable=SC1091
  source /repo/.cache/vm/kde/devenv.sh
  tools() { "$@"; }
  cfgdir=$state/cfg/iwannaread
  export XDG_CONFIG_HOME=$state/cfg XDG_DATA_HOME=$state/data XDG_STATE_HOME=$state/statehome
  export IWR_CONTROL_SOCKET=$XDG_RUNTIME_DIR/iwr-console-$$.sock
  slow=${IWR_SLOW_START:-300}
fi
mkdir -p "$cfgdir"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_PHONE_BIND=127.0.0.1:0
export IWR_DEBUG_EVENTS=file:$out/events.jsonl
# What the user picked in Settings: the capture card, and the phone view on.
cat >"$cfgdir/config.toml" <<EOF
version = 2
[console]
enabled = true
device = "$DEV"
[phone]
enabled = true
EOF
# A game glossary (IWR_GLOSSARY: a built-in id, or a .toml file in the repo).
glossary=${IWR_GLOSSARY:-}
if [ -n "$glossary" ]; then
  if [ "${glossary%.toml}" != "$glossary" ]; then
    mkdir -p "$cfgdir/glossaries"
    cp "/repo/$glossary" "$cfgdir/glossaries/"
    glossary=$(basename "$glossary" .toml)
  fi
  sed -i "1a glossary = \"$glossary\"" "$cfgdir/config.toml"
fi
cp "$cfgdir/config.toml" "$out/config.toml"
# IWR_FIRST_RUN=1: no settings at all; the first-run setup makes them.
first_run=${IWR_FIRST_RUN:-0}
if [ "$first_run" = 1 ]; then
  rm "$cfgdir/config.toml" "$out/config.toml"
  unset IWR_NO_SETUP
fi

results=(); fail=0
check() { # check <name> <condition-command...>
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
ctl() { tools "$B/iwannaread" ctl "$@"; }
status() { ctl status | tee -a "$out/status.jsonl"; }
wait_until() { # wait_until <tenths> <command...>
  local n=$1; shift
  for _ in $(seq "$n"); do "$@" && return 0; sleep 0.1; done
  return 1
}
shot() { # shot <name>: the whole Plasma screen (a test VM: nothing private on it)
  rm -f "$state/shot.png"
  spectacle --background --nonotify --fullscreen --output "$state/shot.png" >/dev/null 2>&1
  wait_until 50 test -s "$state/shot.png" && cp "$state/shot.png" "$out/$1"
}
# CER of $2 against reference $1, whitespace ignored (Levenshtein over chars).
cer() {
  awk -v a="$1" -v b="$2" 'BEGIN {
    gsub(/[ \t\r\n　]/, "", a); gsub(/[ \t\r\n　]/, "", b)
    n = split(a, x, ""); m = split(b, y, "")
    if (n == 0) { print (m == 0 ? 0 : 1); exit }
    for (j = 0; j <= m; j++) d[0, j] = j
    for (i = 1; i <= n; i++) { d[i, 0] = i
      for (j = 1; j <= m; j++) { c = (x[i] == y[j]) ? 0 : 1
        v = d[i-1, j] + 1; if (d[i, j-1] + 1 < v) v = d[i, j-1] + 1
        if (d[i-1, j-1] + c < v) v = d[i-1, j-1] + c; d[i, j] = v } }
    printf "%.4f\n", d[n, m] / n }'
}

# Full-width and half-width forms are the same character for scoring.
narrow() { sed 'y/（）！？：＋０１２３４５６７８９ＡＢＣ　·/()!?:+0123456789ABC ・/' <<<"$1"; }
# CER of $1 against its best match anywhere inside $2 (a block may hold a
# whole menu bar): an alignment free to start and end anywhere in $2.
cer_in() {
  awk -v a="$(narrow "$1")" -v b="$(narrow "$2")" 'BEGIN {
    gsub(/[ \t\r\n]/, "", a); gsub(/[ \t\r\n]/, "", b)
    n = split(a, x, ""); m = split(b, y, "")
    if (n == 0) { print 0; exit }
    for (j = 0; j <= m; j++) d[0, j] = 0
    for (i = 1; i <= n; i++) { d[i, 0] = i
      for (j = 1; j <= m; j++) { c = (x[i] == y[j]) ? 0 : 1
        v = d[i-1, j] + 1; if (d[i, j-1] + 1 < v) v = d[i, j-1] + 1
        if (d[i-1, j-1] + c < v) v = d[i-1, j-1] + c; d[i, j] = v } }
    best = n; for (j = 0; j <= m; j++) if (d[n, j] < best) best = d[n, j]
    printf "%.4f\n", best / n }'
}

app_pid=; sim_pid=
cleanup() {
  [ -n "$app_pid" ] && { ctl quit >/dev/null 2>&1; sleep 1; kill "$app_pid" 2>/dev/null; }
  [ -n "$sim_pid" ] && { exec 4>&- 2>/dev/null; kill "$sim_pid" 2>/dev/null; }
  rm -f "$IWR_CONTROL_SOCKET"
}
trap cleanup EXIT

# ---- the console: lines advance only when this script says "next"
script=/repo/scripts/e2e/pipeline-vn.txt
[ "$scene" = rhythm ] && script=/repo/scripts/e2e/pipeline-lyrics.txt
source_args=(--scene "$scene" --script "$script")
truth=
if [ "$scene" = images ]; then
  # Real screenshots (IWR_IMAGES: a folder, absolute or in the repo), one per
  # step. A truth.tsv beside them (file name, a tab, a line the screen
  # shows; one row per line) scores what OCR read. A line of "-" marks a
  # screen with nothing to read (a stylised title logo): the app must show
  # nothing for it.
  imgdir=${IWR_IMAGES:?IWR_IMAGES: a folder of screenshots}
  [ "${imgdir#/}" = "$imgdir" ] && imgdir=/repo/$imgdir
  source_args=(--images "$imgdir")
  n=$(find "$imgdir" -maxdepth 1 -iregex '.*\.\(png\|jpe?g\)' | wc -l)
  lines=${IWR_LINES:-$n}
  [ -f "$imgdir/truth.tsv" ] && truth=$imgdir/truth.tsv
fi
fifo=$state/sim.fifo; mkfifo "$fifo"
tools "$B/iwr-hdmi-sim" --device "$DEV" --format yuyv "${source_args[@]}" --stdin \
  --log "$out/sim.jsonl" <"$fifo" 2>"$out/sim.stderr" &
sim_pid=$!
exec 4>"$fifo"
wait_until 100 grep -q '"event":"line_shown"' "$out/sim.jsonl" || { echo "the simulator did not start"; cat "$out/sim.stderr"; exit 1; }

# ---- iwannaread run: no --capture, so the card saved in Settings
loadavg_start=$(cat /proc/loadavg)
# The first run picks its engine in the setup, not on the command line.
app_args=(run --tm off --log "$out/pipeline.jsonl" --overlay-log "$out/overlay.jsonl")
translator=${IWR_TRANSLATOR:-opus-mt}
[ "$first_run" = 1 ] || app_args+=(--translator "$translator")
if [ "$translator" = openrouter ] && [ -z "${OPENROUTER_API_KEY:-}" ]; then
  # Read only that variable, never echo it.
  OPENROUTER_API_KEY=$(sed -n 's/^OPENROUTER_API_KEY=//p' "${IWR_ENV_FILE:?IWR_ENV_FILE for openrouter}" | tr -d "\"'")
  export OPENROUTER_API_KEY
fi
if [ "$app_mode" = flatpak ]; then
  # The sandbox gets the test's environment (IWR_*) and, for its logs only,
  # the output directory; nothing else beyond the manifest's permissions.
  flatpak run --filesystem="$out" "$APP_ID" "${app_args[@]}" >"$out/app.stderr" 2>&1 &
else
  "$B/iwannaread" "${app_args[@]}" >"$out/app.stderr" 2>&1 &
fi
app_pid=$!
if [ "$first_run" = 1 ]; then
  # The setup, as a person would go through it (the same setting changes
  # its buttons and lists make), a screenshot of each step.
  step() { status | jq -r '.setup_step // "none"'; }
  wait_until "$slow" test "$(step)" = welcome
  check setup_opens_on_first_run test "$(step)" = welcome
  sleep 1.5; shot setup-01-welcome.png
  ctl setting setup next >/dev/null
  ctl setting source console >/dev/null
  ctl setting card "$DEV" >/dev/null
  sleep 1; shot setup-02-source.png
  check nothing_captured_during_setup test ! -s "$out/pipeline.jsonl"
  ctl setting setup next >/dev/null
  ctl setting engine built-in >/dev/null
  sleep 1; shot setup-03-engine.png
  ctl setting setup next >/dev/null
  [ -n "$glossary" ] && ctl setting glossary "$glossary" >/dev/null
  sleep 1; shot setup-04-names.png
  ctl setting setup next >/dev/null
  ctl setting phone on >/dev/null
  sleep 1.5; shot setup-05-phone.png
  ctl setting setup next >/dev/null
  sleep 1; shot setup-06-done.png
  check setup_reaches_its_last_step test "$(step)" = done
  ctl setting setup finish >/dev/null
  sleep 0.5
  check setup_closes test "$(step)" = none
  cfg=$cfgdir/config.toml
  cp "$cfg" "$out/config.toml"
  check setup_saved_the_choices test "$(grep -cE '^(enabled = true|device = "/dev/video20"|kind = "online")$' "$cfg")" -ge 3
fi
external() { [ "$(status | jq -c '.external // [] | map(round)')" = "[1920,1080]" ]; }
wait_until "$slow" external
# The overlay may reach external mode before it knows its monitors.
has_output() { [ "$(status | jq -r '(.output != "") and (.outputs | length > 0)')" = true ]; }
wait_until 100 has_output
check settings_card_is_read test "$(jq -r 'select(.event == "card_started") | .device' "$out/pipeline.jsonl" | head -n1)" = "$DEV"
check capture_is_external test "$(jq -r 'select(.event == "capture_started") | "\(.source) \(.external) \(.excludes_overlays)"' "$out/pipeline.jsonl" | head -n1)" = "external true true"
check overlay_mirrors_the_1920x1080_frame external
s=$(status)
check the_mirror_is_shown test "$(jq -r .display <<<"$s")" = copy
check mirror_inside_its_monitor test "$(jq '.output as $o | (.outputs[] | select(.[0] == $o) | .[1]) as $m | .panel as $p
  | ($p.x >= $m.x and $p.y >= $m.y and $p.x + $p.width <= $m.x + $m.width and $p.y + $p.height <= $m.y + $m.height)' <<<"$s")" = true
# The frame's 16:9 fitted into 80% of its monitor, centred, whatever the
# monitor's size: the first area comes before the overlay knows its monitor,
# and on a 1536x864 monitor the mirror kept the 1280x800 fallback's size
# (docs/phase2/capture-card.md "Real hardware"). Within a pixel.
check mirror_fits_its_monitor test "$(jq '.output as $o | (.outputs[] | select(.[0] == $o) | .[1]) as $m | .panel as $p
  | ([($m.width * 0.8) / 1920, ($m.height * 0.8) / 1080] | min) as $k
  | (1920 * $k) as $w | (1080 * $k) as $h
  | ((($p.width - $w) | fabs) < 1 and (($p.height - $h) | fabs) < 1
     and (($p.x - ($m.x + ($m.width - $w) / 2)) | fabs) < 1 and (($p.y - ($m.y + ($m.height - $h) / 2)) | fabs) < 1)' <<<"$s")" = true
url=$(jq -r '.phone_url // ""' <<<"$s")
check phone_view_on_from_settings test "${url#http://127.0.0.1:}" != "$url"

# ---- each line: read from the card, translated, drawn in the mirror
: >"$out/lines.jsonl"
for i in $(seq 0 $((lines - 1))); do
  [ "$i" -gt 0 ] && echo next >&4
  wait_until 50 test "$(grep -c '"event":"line_shown"' "$out/sim.jsonl")" -ge $((i + 1))
  shown=$(grep '"event":"line_shown"' "$out/sim.jsonl" | sed -n "$((i + 1))p")
  want=$(jq -r .text <<<"$shown"); shown_ns=$(jq -r .mono_ns <<<"$shown")
  # The OCR read of this line: the first blocks_found after it with a block
  # that is this line (CER ≤ 5%; the speaker's name is its own block).
  got=; gen=
  for _ in $(seq 200); do
    while read -r rec; do
      # A screenshot has no known line: its first read with any text.
      if [ "$scene" = images ]; then
        got=$(jq -r '[.blocks[].source] | join(" | ")' <<<"$rec")
        [ -n "$got" ] && { gen=$(jq -r .generation <<<"$rec"); break; }
        continue
      fi
      while read -r src; do
        if awk "BEGIN{exit !($(cer "$want" "$src") <= 0.05)}"; then
          got=$src; gen=$(jq -r .generation <<<"$rec"); break 2
        fi
      done < <(jq -r '.blocks[].source' <<<"$rec")
    done < <(jq -c --argjson t "$shown_ns" 'select(.event == "blocks_found" and .t_ns >= $t)' "$out/pipeline.jsonl" 2>/dev/null)
    [ -n "$gen" ] && break; sleep 0.1
  done
  # Against the truth: each expected line's best CER over the blocks read.
  scored='[]'
  blank=false
  [ -n "$truth" ] && grep -qxF "$(basename "$want")"$'\t-' "$truth" && blank=true
  if [ -n "$truth" ] && [ -n "$gen" ]; then
    name=$(basename "$want")
    while IFS=$'\t' read -r file expected; do
      [ "$file" = "$name" ] && [ "$expected" != - ] || continue
      best=1
      while read -r src; do
        c=$(cer_in "$expected" "$src")
        awk "BEGIN{exit !($c < $best)}" && best=$c
      done < <(jq -r --argjson g "$gen" 'select(.event == "blocks_found" and .generation == $g) | .blocks[].source' "$out/pipeline.jsonl")
      scored=$(jq -c --arg l "$expected" --argjson c "$best" '. + [{line: $l, cer: $c}]' <<<"$scored")
    done <"$truth"
  fi
  # Drawn: the overlay's first redraw with that generation's translations.
  presented_ns() { jq -r --argjson g "${gen:-0}" 'select(.stage == "overlay_presented" and .generation == $g) | .t_ns' "$out/events.jsonl" 2>/dev/null | head -n1; }
  wait_until 150 test -n "$(presented_ns)"
  # The translation streams in: read it once it stops changing.
  texts=
  for _ in $(seq 30); do
    sleep 1
    now=$(status | jq -c '[.blocks[].text]')
    [ "$now" = "$texts" ] && break
    texts=$now
  done
  presented=$(presented_ns)
  ms=$(awk -v a="${presented:-0}" -v b="$shown_ns" 'BEGIN{ if (a > 0) printf "%.0f", (a - b) / 1e6; else print "null" }')
  jq -nc --arg want "$want" --arg got "$got" --argjson gen "${gen:-null}" --argjson ms "$ms" --argjson texts "$texts" \
    --argjson truth "$scored" --argjson blank "$blank" \
    '{line: $want, read: $got, generation: $gen, shown_to_presented_ms: $ms, translations: $texts, truth: $truth, blank: $blank}' >>"$out/lines.jsonl"
  echo "line $i: gen ${gen:-none}, ${ms} ms: $(jq -c . <<<"$texts")"
  move=$(printf '%02d' $((i + 1)))
  shot "console-$scene-$move-line.png"
done
texted=$(jq -s 'map(select(.blank | not)) | length' "$out/lines.jsonl")
check every_line_read_from_the_card test "$(jq -s 'map(select((.blank | not) and .generation != null)) | length' "$out/lines.jsonl")" = "$texted"
check every_line_translated_in_the_mirror test "$(jq -s 'map(select((.blank | not) and (.translations | length > 0 and all(length > 0)))) | length' "$out/lines.jsonl")" = "$texted"
check every_line_presented test "$(jq -s 'map(select((.blank | not) and .shown_to_presented_ms != null)) | length' "$out/lines.jsonl")" = "$texted"
if [ "$texted" != "$lines" ]; then
  # A screen with nothing to read shows nothing: no junk read from the art.
  check blank_screens_show_nothing test "$(jq -s 'map(select(.blank)) | all(.generation == null and .translations == [])' "$out/lines.jsonl")" = true
fi
if [ -n "$truth" ]; then
  # Every line the screenshots show, read within 10% CER.
  check truth_lines_read test "$(jq -s '[.[].truth[]] | (length > 0) and all(.cer <= 0.10)' "$out/lines.jsonl")" = true
  # The numbers, whether or not every line passed (real screenshots).
  jq -s '[.[].truth[]] | {lines: length, within_10pct: (map(select(.cer <= 0.10)) | length),
    exact: (map(select(.cer == 0)) | length), mean_cer: ((map(.cer) | add) / length)}' \
    "$out/lines.jsonl" | tee "$out/truth-summary.json"
fi
if [ -n "$glossary" ]; then
  check glossary_loaded test "$(jq -r 'select(.event == "glossary") | .terms' "$out/pipeline.jsonl" | head -n1)" -gt 0
fi
case ${IWR_GLOSSARY:-}:$scene in
  *:images) ;; # screenshots carry no speakers in the log; truth.tsv covers them
  *.toml:*)
    # Every line's speaker is shown by the glossary's name.
    named=0
    for i in $(seq 1 "$lines"); do
      spk=$(grep '"event":"line_shown"' "$out/sim.jsonl" | sed -n "${i}p" | jq -r '.speaker // ""')
      en=$(awk -v jp="$spk" -F'"' '/^jp = /{j=$2} /^en = /{if (j == jp) print $2}' "/repo/$IWR_GLOSSARY")
      [ -n "$en" ] && sed -n "${i}p" "$out/lines.jsonl" | jq -e --arg en "$en" '.translations | index($en) != null' >/dev/null && named=$((named + 1))
    done
    check speakers_named_by_the_glossary test "$named" = "$lines"
    ;;
  scripts/e2e/pipeline-lyrics-glossary.toml:*)
    [ "$scene" = rhythm ] && check lyrics_say_mic_not_mike test \
      "$(jq -s '[.[].translations[]] | (map(select(test("\\bMike\\b"))) | length == 0) and (map(select(test("\\bmic(rophone)?\\b"; "i"))) | length > 0)' "$out/lines.jsonl")" = true
    ;;
esac

# ---- the phone beside the TV
if [ -n "${IWR_CHROMIUM:-}" ]; then
  tools env IWR_CHROMIUM_NO_SANDBOX=1 /repo/scripts/e2e/phone-shot.sh "$url" "$out/console-$scene-phone" || true
  last=$(tail -n1 "$out/lines.jsonl" | jq -r '.translations[]' | head -n1)
  check phone_shows_the_latest_translation grep -qF "$last" "$out/console-$scene-phone.html"
else
  echo "IWR_CHROMIUM not set: no phone shot"
fi

# ---- Settings, with the card picked
ctl settings >/dev/null
sleep 1.5
shot "console-$scene-settings.png"

kill -0 "$app_pid" 2>/dev/null; check app_still_running test $? = 0
loadavg_end=$(cat /proc/loadavg)
{
  printf '{"scene":"%s","device":"%s","lines":%s,"loadavg":["%s","%s"],"checks":[' "$scene" "$DEV" "$lines" "$loadavg_start" "$loadavg_end"
  (IFS=,; printf '%s' "${results[*]}")
  printf ']}\n'
} | jq . >"$out/results.json"
echo "results: $out/results.json (fail=$fail)"
exit $fail
