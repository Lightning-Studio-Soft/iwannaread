#!/usr/bin/env bash
# A first start on Fedora KDE, end to end, with the Flatpak installed as a user
# would install it (docs/phase2/fedora.md). Runs on the host and drives the
# Fedora VM (scripts/vm/fedora/run.sh) through its virtual keyboard and
# tablet; screenshots are the VM's screen as shown.
#
#   nix develop -c scripts/vm/fedora/first-start.sh OUT [ENV_FILE]   # jq, curl from the dev shell
#
# ENV_FILE (default .env) holds OPENROUTER_API_KEY=…: it is typed into the
# setup's key field, as a user would paste it, and never printed. The VM must be
# logged in (run.sh login) with the bundle built (scripts/packaging/flatpak.sh
# bundle). The guest sees this checkout at /repo over 9p (read-only, symlinks
# to the host do not resolve), so these must be real files inside it:
#   .cache/vm/kde/bin/{iwannaread,iwr-hdmi-sim}   cp target/release/{…} (ctl and the fake card)
#   .cache/vm/kde/devenv.sh                        the libraries they load (from the KDE VM's setup)
#   $IWR_SCREENS_DIR (default .cache/screens/real-game)   three or more screenshots (*.jpg) of a
#                                                  story game, the fake console's pictures (kept local: a
#                                                  game's art never goes into the repository)
# and, for that game: IWR_FIRST_START_GLOSSARY (a glossary id or a .toml in the checkout),
# IWR_FIRST_START_NAME (a glossary name the first screen's name box shows) and
# IWR_FIRST_START_WORD (a word the translated dialogue holds).
# The script checks for them first.
#
# The setup it walks (docs/phase2/setup.md): language, preset, console and its
# card, who translates (the key is typed into the field with the mouse and
# keyboard), the game's names, the phone, done: seven steps on the console path.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
out=$(realpath -m "${1:?out dir}")
env_file=${2:-$root/.env}
vm=$root/scripts/vm/fedora/run.sh
APP=com.lightningstudiosoft.iwannaread
sock=/run/user/1000/app/$APP/iwannaread.sock
mkdir -p "$out"
rm -f "$out"/*.png "$out"/*.json "$out"/*.txt
for f in .cache/vm/kde/bin/iwannaread .cache/vm/kde/bin/iwr-hdmi-sim .cache/vm/kde/devenv.sh .cache/packaging/iwannaread.flatpak; do
  [ -f "$root/$f" ] && [ ! -L "$root/$f" ] || { echo "missing $f in the checkout (see the header)" >&2; exit 2; }
done
screens=${IWR_SCREENS_DIR:-.cache/screens/real-game}
[ "$(find "$root/$screens" -maxdepth 1 -type f -name '*.jpg' 2>/dev/null | wc -l)" -ge 3 ] || { echo "missing three or more $screens/*.jpg (a real directory in the checkout, not a symlink)" >&2; exit 2; }
: "${IWR_FIRST_START_GLOSSARY:?a glossary for the game in the screenshots}" "${IWR_FIRST_START_NAME:?a name from it}" "${IWR_FIRST_START_WORD:?a word of the dialogue}"
[ -n "${env_file:-}" ] && grep -q '^OPENROUTER_API_KEY=.' "$env_file" || { echo "no OPENROUTER_API_KEY in $env_file" >&2; exit 2; }

g() { "$vm" ssh "$@" 2>/dev/null; } # a command in the guest's Plasma session
ctl() { g "source /repo/.cache/vm/kde/devenv.sh; IWR_CONTROL_SOCKET=$sock /repo/.cache/vm/kde/bin/iwannaread ctl $*"; }
status() { ctl status | tail -n1; }
shot() { "$vm" shot "$out/$1" 2>/dev/null; }
# The mirror of the console shows the game's art: those shots stay out of the
# repository (agent-notes/capture.md "Real screenshots"), looked at here.
art=${ART_DIR:-$root/.cache/vm/fedora/out/art}; mkdir -p "$art"
art_shot() { "$vm" shot "$art/$1" 2>/dev/null; }
click() { "$vm" click "$1" "$2" 2>/dev/null; }
key() { "$vm" key "$1" 2>/dev/null; }
typed() { "$vm" type 2>/dev/null; } # stdin
results=(); fail=0
check() { # check <name> <command...>
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
wait_for() { # wait_for <seconds> <command...>
  local n=$1; shift
  for _ in $(seq "$n"); do "$@" && return 0; sleep 1; done
  return 1
}
journal() { g "journalctl --user --since '@$t0' --no-pager -o cat | sed 's/\x1b\[[0-9;]*m//g'"; }
facts() { g "cat /etc/fedora-release; rpm -q plasma-workspace kwin plasma-login-manager flatpak xdg-desktop-portal-kde; getenforce; sudo firewall-cmd --get-default-zone"; }

# ---- a clean slate: no app, no app data, no saved key, and KDE has never
# seen its shortcuts (it asks only about shortcuts it has not seen). The runtime stays;
# its first download from Flathub is in fedora-install.txt.
facts >"$out/fedora-facts.txt"
check the_vm_answers grep -q "Fedora release 44" "$out/fedora-facts.txt"
g "flatpak kill $APP; flatpak uninstall --user -y --noninteractive --delete-data $APP" >/dev/null
g "for a in snapshot toggle-arrange retranslate hold-peek; do busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel unregister ss $APP \$a; done" >/dev/null
unseen() { [ "$(g "grep -c $APP ~/.config/kglobalshortcutsrc" | tail -n1)" = 0 ]; }
check kde_has_not_seen_the_shortcuts wait_for 10 unseen # KDE rewrites its file a moment later
g "for p in \$(busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service SearchItems 'a{ss}' 1 service iwannaread | grep -o '/org/freedesktop/secrets/collection/[^\"]*'); do busctl --user call org.freedesktop.secrets \$p org.freedesktop.Secret.Item Delete; done" >/dev/null
check no_iwannaread_key_before test -z "$(g "busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service SearchItems 'a{ss}' 1 service iwannaread | grep -o 'collection/[^\"]*'")"
key esc; key esc

# ---- install the bundle from Downloads, as a user would
g "mkdir -p ~/Downloads && cp /repo/.cache/packaging/iwannaread.flatpak ~/Downloads/ && flatpak install --user -y --noninteractive ~/Downloads/iwannaread.flatpak && flatpak info --user $APP" >"$out/fedora-install-app.txt" 2>&1
check app_installed grep -q "^ *ID: $APP" "$out/fedora-install-app.txt"

# ---- the console: the game's home screen on the fake card (v4l2loopback,
# built for the running kernel by provision.sh; loaded here if the boot raced it)
g "[ -e /dev/video20 ] || sudo modprobe v4l2loopback" >/dev/null
check the_fake_card_exists g "test -e /dev/video20"
g "pkill -x iwr-hdmi-sim; [ -f /tmp/sim-holder.pid ] && kill \$(cat /tmp/sim-holder.pid) 2>/dev/null; mkdir -p ~/screens && cd ~/screens && rm -f ./*.jpg && n=0 && for f in \$(ls /repo/$screens/*.jpg | head -3); do n=\$((n+1)); ln -s \$f \$n-\$(basename \$f); done; rm -f /tmp/sim.fifo /tmp/sim.jsonl; mkfifo /tmp/sim.fifo; setsid sleep infinity >/tmp/sim.fifo </dev/null 2>/dev/null & echo \$! >/tmp/sim-holder.pid; (source /repo/.cache/vm/kde/devenv.sh; setsid /repo/.cache/vm/kde/bin/iwr-hdmi-sim --device /dev/video20 --format yuyv --images ~/screens --stdin --log /tmp/sim.jsonl </tmp/sim.fifo >/tmp/sim.stderr 2>&1 &)"
check console_on_the_card wait_for 20 g "grep -q line_shown /tmp/sim.jsonl"

# ---- start it from the application menu
t0=$(g "date +%s" | tail -n1)
click 35 768; sleep 2
printf 'iwanna' | typed; sleep 2
shot fedora-01-menu.png
key ret
# The models download first, in the overlay alone (first_run.rs: its text starts
# "Downloading", or says the server is busy and asked it to wait), then the
# setup opens.
step_is() { [ "$(status | jq -r '.setup_step // "none"' 2>/dev/null)" = "$1" ]; }
# The bar is drawn when the strip along its bottom edge (above the panel) is
# its dark fill: mean luma 19 with the bar, 70 on the bare wallpaper. The
# status says "Downloading" before the surface maps and after it closes, so a
# shot is kept only when the bar is in it.
dl=$root/.cache/tmp/fedora-dl
rm -rf "$dl"; mkdir -p "$dl"
bar_drawn() { [ "$(magick "$1" -crop 440x16+420+716 +repage -colorspace Gray -format '%[fx:int(255*mean)]' info: 2>/dev/null || echo 255)" -lt 40 ]; }
saw_download=0; bar_shot=
for i in $(seq 1 120); do
  s=$(status)
  if jq -e '(.text // "") | test("^(Downloading|The download server)")' >/dev/null 2>&1 <<<"$s"; then
    saw_download=1
    "$vm" shot "$dl/dl-$i.png" 2>/dev/null && bar_drawn "$dl/dl-$i.png" && bar_shot=$dl/dl-$i.png
  fi
  [ "$(jq -r '.setup_step // empty' <<<"$s" 2>/dev/null)" = welcome ] && break
  sleep 1
done
check first_run_downloads_the_models test "$saw_download" = 1
check download_bar_is_drawn test -n "$bar_shot"
[ -n "$bar_shot" ] && cp "$bar_shot" "$out/fedora-02-model-download.png"
check setup_opens_after_the_download step_is welcome
sleep 3
shot fedora-03-setup-welcome.png
# KDE asks about the global shortcuts only after the setup (shell::start).
check no_shortcut_dialog_during_setup test -z "$(journal | grep -E 'hotkeys provider|hotkey id=')"

# Step 1, the language; step 2, the preset card (the screenshots' game is a story game).
ctl setting language English >/dev/null; ctl setting setup next >/dev/null
check preset_step_second wait_for 15 step_is preset
sleep 1.5; shot fedora-04-setup-preset.png
ctl setting preset visual-novel >/dev/null; sleep 1
ctl setting setup next >/dev/null
# Step 3, a console and its card (the sheet lists the fake one by its label).
check source_step_third wait_for 15 step_is source
ctl setting source console >/dev/null
ctl setting card /dev/video20 >/dev/null
sleep 1.5; shot fedora-05-setup-console.png
ctl setting setup next >/dev/null
# Step 4 (no permission step on the console path): who translates.
check engine_step_after_the_card wait_for 15 step_is engine
sleep 1.5; shot fedora-06-setup-engine-built-in-first.png
# Online AI, the key pasted into the field, Save: with the mouse and keyboard.
click 1168 293; sleep 2 # Online AI, the third of Built in, Local AI, Online AI
shot fedora-06b-setup-online-ai.png
check no_error_choosing_online_ai_without_a_key test "$(status | jq -r '.badge // "none"')" = none
click 1070 363; sleep 0.5
sed -n 's/^OPENROUTER_API_KEY=//p' "$env_file" | tr -d "\"'\r\n" | typed
sleep 0.5
click 1217 363
cfg=/home/tester/.var/app/$APP/config/iwannaread/config.toml
saved_key() { [ -n "$(g "busctl --user call org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.Secret.Service SearchItems 'a{ss}' 2 service iwannaread username openrouter | grep -o 'collection/[^\"]*'")" ]; }
check key_saved_in_the_kde_keyring wait_for 15 saved_key
check online_ai_through_openrouter_saved test "$(g "grep -c '^provider = \"openrouter\"' $cfg" | tail -n1)" = 1
sleep 1; shot fedora-07-setup-key-saved.png
ctl setting setup next >/dev/null
check names_step wait_for 15 step_is names
ctl setting glossary "$IWR_FIRST_START_GLOSSARY" >/dev/null
sleep 1; shot fedora-08-setup-names.png
ctl setting setup next >/dev/null
check phone_step wait_for 15 step_is phone
ctl setting phone on >/dev/null
sleep 2; shot fedora-09-setup-phone.png
ctl setting setup next >/dev/null
check done_step wait_for 15 step_is done
sleep 1; shot fedora-10-setup-done.png
click 1221 312 # Start
check setup_closes wait_for 10 step_is none

# ---- KDE asks about the shortcuts now, on a clear screen: nothing is
# captured or mirrored until it has an answer. Enter accepts its default (OK).
check shortcut_dialog_after_setup wait_for 20 eval "journal | grep -q 'hotkeys provider'"
sleep 3; shot fedora-11-shortcuts-dialog-after-setup.png
check no_mirror_over_the_dialog test "$(status | jq -c '.external // null')" = null
key ret
check shortcuts_bound wait_for 20 eval "journal | grep -q 'hotkey id=toggle-arrange how=Alt+Shift+A'"
check all_four_shortcuts_bound test "$(journal | grep -c 'hotkey id=\(toggle-arrange\|snapshot\|retranslate\|hold-peek\) how=Alt+Shift+')" = 4

# ---- translating the card with Claude (through OpenRouter)
check setup_started_the_card_with_claude wait_for 30 eval "journal | grep -q 'setup done capture=Card translator=\"openrouter\"'"
named() { status | jq -e --arg n "$IWR_FIRST_START_NAME" '[.blocks[]?.text] | index($n) != null' >/dev/null; }
check name_box_from_the_glossary wait_for 60 named
sleep 8
s=$(status)
check mirror_of_the_card test "$(jq -c '.external // [] | map(round)' <<<"$s")" = "[1920,1080]"
walls=$(jq --arg w "$IWR_FIRST_START_WORD" '[.blocks[]?.text | select(test($w; "i"))] | length' <<<"$s" 2>/dev/null)
check dialogue_translated test "${walls:-0}" -ge 1
check no_error_badge test "$(jq -r '.badge // "none"' <<<"$s")" = none
# Commentary instead of a translation (Claude did this with menu text
# before the prompt said what on-screen text is).
commentary=$(jq '[.blocks[]?.text | select(test("Japanese|translat|I.m sorry|Please send|narration"; "i"))] | length' <<<"$s" 2>/dev/null)
check no_commentary_in_translations test "${commentary:-none}" = 0
jq '{display, external, badge, blocks: [.blocks[]? | {text}]}' <<<"$s" >"$out/fedora-translations.json"
art_shot fedora-12-translating.png

# ---- the global shortcut, the tray, the phone through the firewall
key alt+shift+a; sleep 1.5
check shortcut_opens_arrange test "$(status | jq -r .mode)" = arrange
art_shot fedora-13-arrange-by-shortcut.png
key alt+shift+a; sleep 1.5
check shortcut_closes_arrange test "$(status | jq -r .mode)" = reading
check tray_item_on_the_panel eval "g \"busctl --user get-property org.kde.StatusNotifierWatcher /StatusNotifierWatcher org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems\" | grep -q 'StatusNotifierItem-2-1'"
url=$(status | jq -r '.phone_url // empty')
q=${url#*\?}
code=$(curl -s -o "$out/.phone.html" -w '%{http_code}' --max-time 8 "http://127.0.0.1:47616/?$q")
check phone_page_through_the_firewall test "$code" = 200
check phone_page_is_ours grep -q '<title>iwannaread' "$out/.phone.html"
rm -f "$out/.phone.html"

# ---- the next start: no setup, no dialogs, the saved key from the keyring
journal >"$out/fedora-journal-first-start.txt"
ctl quit >/dev/null; sleep 3
t0=$(g "date +%s" | tail -n1)
click 35 768; sleep 2; printf 'iwanna' | typed; sleep 2; key ret
check second_start_skips_the_setup wait_for 60 eval "[ \"\$(status | jq -r '.setup_step // \"none\"')\" = none ] && status | jq -e '.external' >/dev/null"
# The saved engine is Claude through OpenRouter (checked above); had its key
# not come from the keyring, the built-in engine would translate under a
# "needs an API key" badge, which stays until an engine runs.
check second_start_translates_with_the_saved_key wait_for 60 named
check second_start_no_fallback_badge test "$(status | jq -r '.badge // "none"')" = none
sleep 5; art_shot fedora-14-second-start.png


# ---- Local AI: the Flatpak carries llama-server, and the VM has no graphics
# card (virtio-gpu is Mesa's software renderer). With no usable card only Hy-MT3 1.8B
# runs, on the processor (ADR 0004, amended 2026-12-05), so any other model must be
# refused in plain words that name it. The sentence comes from the bundled
# llama-server's own --list-devices, so the app found it inside the sandbox and ran it.
# A file with the GGUF magic stands in for a model, named so that it is NOT Hy-MT3: the
# refusal comes first and the server never loads it (never a fake file on the processor;
# docs/phase2/local-ai.md "Part 3" and "No graphics card").
data=/home/tester/.var/app/$APP/data/iwannaread/local
g "mkdir -p $data && printf 'GGUF\\0\\0\\0\\0' >$data/stand-in.gguf"
ctl settings >/dev/null; sleep 1.5
ctl setting engine local-ai >/dev/null; ctl setting local-way managed >/dev/null
ctl setting local-model $data/stand-in.gguf >/dev/null
# The test tools' ctl (above) is older than the app and drops the status fields it does not know, so ask the Flatpak's own.
status_flatpak() { g "flatpak run --command=iwannaread $APP ctl status" | tail -n1; }
local_failed() { [ "$(status_flatpak | jq -r '.local_ai.phase // empty')" = failed ]; }
check local_ai_unavailable_without_a_card wait_for 60 local_failed
status_flatpak | jq '.local_ai' >"$out/fedora-local-ai-status.json"
check local_ai_says_no_graphics_card grep -q 'no graphics card' "$out/fedora-local-ai-status.json"
check local_ai_names_the_model_that_works grep -q 'only Hy-MT3 1.8B runs without one' "$out/fedora-local-ai-status.json"
check local_ai_is_not_on_the_processor test "$(jq -r '.on_processor' "$out/fedora-local-ai-status.json")" = false
check local_ai_does_not_offer_a_retry test "$(jq -r '.retry_helps' "$out/fedora-local-ai-status.json")" = false
g "for p in \$(pgrep -x llama-server); do echo \$p; done" >"$out/fedora-llama-server-pids.txt"
check no_llama_server_left_running test ! -s "$out/fedora-llama-server-pids.txt"
# The mirror shows the game's art: the full shot stays out of the repository, only the red notice is kept.
sleep 1; art_shot fedora-15-local-ai-unavailable.png
magick "$art/fedora-15-local-ai-unavailable.png" -crop 530x24+134+119 +repage "$out/fedora-15-local-ai-notice.png" 2>/dev/null

journal >"$out/fedora-journal-second-start.txt"
if grep -q "sk-or" "$out"/fedora-journal-*.txt; then
  echo "a key in the journal: refusing to keep it"; rm -f "$out"/fedora-journal-*.txt; fail=1
fi
{
  printf '{"checks":['
  (IFS=,; printf '%s' "${results[*]}")
  printf ']}\n'
} | jq . >"$out/fedora-results.json"
command -v oxipng >/dev/null && oxipng -o 3 --strip safe -q "$out"/*.png 2>/dev/null
echo "results: $out/fedora-results.json (fail=$fail)"
exit $fail
