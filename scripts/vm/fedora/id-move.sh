#!/usr/bin/env bash
# The app id rename on Fedora KDE (docs/decisions/0005, docs/phase2/packaging.md
# "The app id"): the real-card PC has the bundle of the old id installed. This plays what
# a user does: first start of the old Flatpak (settings, a glossary, a key in
# the keyring, the downloaded models), then install the new-id bundle, start
# it, and show that all of it is there with no new download; then remove the
# old app.
#
#   nix develop -c scripts/vm/fedora/id-move.sh OUT     # jq from the dev shell
#
# The VM must be logged in (run.sh login). Needs, as real files in this checkout
# (the guest sees it at /repo over 9p; symlinks do not resolve):
#   .cache/packaging/old-id.flatpak   a bundle of the old id (an older build)
#   .cache/packaging/iwannaread.flatpak   the new one (scripts/packaging/flatpak.sh bundle)
# The key is a dummy; no real secret is typed or printed.
set -uo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
out=$(realpath -m "${1:?out dir}")
vm=$root/scripts/vm/fedora/run.sh
OLD=io.github.ericky14.iwannaread
NEW=com.lightningstudiosoft.iwannaread
mkdir -p "$out"
rm -f "$out"/*.png "$out"/*.json "$out"/*.txt
for f in .cache/packaging/old-id.flatpak .cache/packaging/iwannaread.flatpak; do
  [ -f "$root/$f" ] && [ ! -L "$root/$f" ] || { echo "missing $f in the checkout (see the header)" >&2; exit 2; }
done
g() { "$vm" ssh "$@" 2>/dev/null; }
shot() { "$vm" shot "$out/$1" 2>/dev/null; }
results=(); fail=0
check() { # check <name> <command...>
  local name=$1; shift
  if "$@"; then results+=("{\"check\":\"$name\",\"pass\":true}"); echo "PASS $name"
  else results+=("{\"check\":\"$name\",\"pass\":false}"); echo "FAIL $name"; fail=1; fi
}
wait_for() { local n=$1; shift; for _ in $(seq "$n"); do "$@" && return 0; sleep 1; done; return 1; }
ctl() { local id=$1; shift; g "flatpak run --command=iwannaread $id ctl $*"; }
status() { ctl "$1" status | tail -n1; }
# What the app keeps, as "path size" lines, and hashes of the small files.
listing() { g "cd ~/.var/app/$1 2>/dev/null && find config/iwannaread data/iwannaread -type f -printf '%P %s\n' | sed 's#^[a-z]*/iwannaread/##' | sort"; }
hashes() { g "cd ~/.var/app/$1 2>/dev/null && find config/iwannaread data/iwannaread -type f -size -200k | sed 's#^#./#' | sort | xargs sha256sum | sed 's# ./[a-z]*/iwannaread/# #'"; }
keys_in_keyring() { g "secret-tool search --all service iwannaread 2>&1 | grep -c '^label = '"; }

# ---- a clean slate: neither app, no data, KDE has never seen either shortcut set, no key
g "flatpak kill $OLD; flatpak kill $NEW; flatpak uninstall --user -y --noninteractive --delete-data $OLD $NEW; rm -rf ~/.var/app/$OLD ~/.var/app/$NEW; secret-tool clear service iwannaread" >/dev/null
g "for a in snapshot toggle-arrange retranslate hold-peek pick-area; do for i in $OLD $NEW; do busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel unregister ss \$i \$a; done; done" >/dev/null
g "cat /etc/fedora-release; rpm -q flatpak plasma-workspace; flatpak --version" >"$out/fedora-facts.txt"
check the_vm_answers grep -q "Fedora release 44" "$out/fedora-facts.txt"
check no_key_before test "$(keys_in_keyring | tail -n1)" = 0

# ---- 1. the old app, as installed: the bundle, then its first start
g "mkdir -p ~/Downloads && cp /repo/.cache/packaging/old-id.flatpak ~/Downloads/ && flatpak install --user -y --noninteractive ~/Downloads/old-id.flatpak && flatpak info --user $OLD" >"$out/01-install-old.txt"
check old_app_installed grep -q "^ *ID: $OLD" "$out/01-install-old.txt"
g "setsid -f flatpak run $OLD run </dev/null >/tmp/old-run.log 2>&1"
step_is() { [ "$(status "$1" | jq -r '.setup_step // "none"' 2>/dev/null)" = "$2" ]; }
check old_first_start_downloads_and_opens_the_setup wait_for 240 step_is $OLD welcome
shot 02-old-first-start-setup.png
# What a user chooses in the setup, through ctl (the sheet's own messages).
ctl $OLD setting language English >/dev/null
ctl $OLD setting preset visual-novel >/dev/null
ctl $OLD setting glossary my-game >/dev/null
ctl $OLD setting setup finish >/dev/null
sleep 2
# A user glossary (a file in the config folder), and an API key in the keyring,
# as on the real-card PC (secret-tool through stdin; a dummy value).
g "mkdir -p ~/.var/app/$OLD/config/iwannaread/glossaries && printf 'name = \"My game\"\n[[term]]\njp = \"試験\"\nen = \"the trial run\"\n' > ~/.var/app/$OLD/config/iwannaread/glossaries/my-game.toml"
printf 'dummy-key-for-the-id-move-test' | g "secret-tool store --label='iwannaread API key (openrouter)' service iwannaread username openrouter"
check key_stored_in_the_keyring test "$(keys_in_keyring | tail -n1)" = 1
sleep 1
ctl $OLD quit >/dev/null; sleep 3
g "flatpak kill $OLD" >/dev/null 2>&1
listing $OLD >"$out/03-old-files.txt"
hashes $OLD >"$out/03-old-hashes.txt"
g "cat ~/.var/app/$OLD/config/iwannaread/config.toml" >"$out/03-old-config.toml"
check old_has_settings grep -q 'English\|en' "$out/03-old-config.toml"
check old_has_the_glossary grep -q 'glossaries/my-game.toml' "$out/03-old-files.txt"
check old_has_the_models grep -q 'opus-mt-ja-en' "$out/03-old-files.txt"
check old_has_three_model_folders test "$(g "ls ~/.var/app/$OLD/data/iwannaread/models | wc -l" | tail -n1)" = 3

# ---- 2. the new bundle, installed beside it, as a user will: first start of the new id
g "cp /repo/.cache/packaging/iwannaread.flatpak ~/Downloads/new-id.flatpak && flatpak install --user -y --noninteractive ~/Downloads/new-id.flatpak && flatpak info --user $NEW && flatpak list --user --columns=application,branch,origin | grep iwannaread" >"$out/04-install-new.txt"
check new_app_installed grep -q "^ *ID: $NEW" "$out/04-install-new.txt"
check both_installed test "$(grep -c '^com.lightningstudiosoft.iwannaread\|^io.github.ericky14.iwannaread' "$out/04-install-new.txt")" = 2
g "ls ~/.var/app/$NEW 2>&1 | head -3" >"$out/04-new-dir-before.txt"
g "setsid -f flatpak run $NEW run </dev/null >/tmp/new-run.log 2>&1"
alive() { status $NEW | jq -e '.reply == "status"' >/dev/null 2>&1; }
check new_app_starts wait_for 90 alive
sleep 3
shot 05-new-first-start.png
status $NEW | jq . >"$out/05-new-status.json"
check no_setup_again_the_settings_came_over test "$(jq -r '.setup_step // "none"' "$out/05-new-status.json")" = none
g "sed 's/\x1b\[[0-9;]*m//g' /tmp/new-run.log | grep -i 'old app id\|download\|moved'" >"$out/05-new-log-lines.txt"
check the_move_is_logged grep -q 'moved config; moved data' "$out/05-new-log-lines.txt"
check no_download_on_the_new_start test "$(grep -ci 'downloading' "$out/05-new-log-lines.txt")" = 0
listing $NEW >"$out/06-new-files.txt"
hashes $NEW >"$out/06-new-hashes.txt"
# Every line of $1 is in $2: the new app may add files (the translation memory).
subset() { [ -z "$(comm -23 <(sort "$1") <(sort "$2"))" ]; }
check every_old_file_is_there_with_its_size subset "$out/03-old-files.txt" "$out/06-new-files.txt"
check every_old_file_has_the_same_hash subset "$out/03-old-hashes.txt" "$out/06-new-hashes.txt"
check the_models_are_still_in_the_new_data test "$(g "ls ~/.var/app/$NEW/data/iwannaread/models | wc -l" | tail -n1)" = 3
g "ls -A ~/.var/app/$OLD/config/iwannaread ~/.var/app/$OLD/data/iwannaread 2>&1" >"$out/06-old-folders-after.txt"
check the_old_folders_are_gone grep -q 'No such file' "$out/06-old-folders-after.txt"
g "ls -A ~/.var/app/$NEW/data" >"$out/06-marker.txt"
check the_marker_is_written grep -q 'moved-from-old-app-id' "$out/06-marker.txt"
check the_key_is_still_in_the_keyring test "$(keys_in_keyring | tail -n1)" = 1
# The app reads that key: an OpenRouter run does not stop with "no API key".
ctl $NEW quit >/dev/null; sleep 3; g "flatpak kill $NEW" >/dev/null 2>&1
run_or() { g "setsid -f sh -c 'flatpak run $NEW run --translator openrouter </dev/null >/tmp/or-run.log 2>&1' </dev/null >/dev/null 2>&1"; sleep 25; g "flatpak kill $NEW; sed 's/\x1b\[[0-9;]*m//g' /tmp/or-run.log | grep -v MESA | tail -n 12"; }
run_or >"$out/07-new-run-openrouter.txt"
check the_app_finds_the_key test "$(grep -c 'no API key' "$out/07-new-run-openrouter.txt")" = 0
# The control: with the key gone, the same run does stop with "no API key".
g "secret-tool clear service iwannaread" >/dev/null
run_or >"$out/07-control-without-the-key.txt"
check without_the_key_the_run_says_so grep -q 'no API key' "$out/07-control-without-the-key.txt"
g "flatpak kill $NEW" >/dev/null 2>&1

# ---- 3. KDE and the tray on the switch
g "grep -n 'iwannaread' ~/.config/kglobalshortcutsrc" >"$out/08-kglobalshortcutsrc.txt"
g "setsid -f flatpak run $NEW run </dev/null >/tmp/new-run2.log 2>&1"
check new_app_starts_again wait_for 90 alive
sleep 8
shot 09-new-second-start.png
g "busctl --user list | grep -i 'StatusNotifierItem'; sed 's/\x1b\[[0-9;]*m//g' /tmp/new-run2.log | grep -i 'hotkey\|tray\|portal' | head -12" >"$out/09-tray-and-hotkeys.txt"
g "grep -n 'iwannaread' ~/.config/kglobalshortcutsrc" >"$out/09-kglobalshortcutsrc-after.txt"

# ---- 4. remove the old app: nothing is lost
g "flatpak uninstall --user -y --noninteractive --delete-data $OLD; flatpak list --user --columns=application | grep iwannaread; ls ~/.var/app | grep iwannaread" >"$out/10-uninstall-old.txt"
check old_app_is_gone test "$(grep -c "^$OLD" "$out/10-uninstall-old.txt")" = 0
ctl $NEW quit >/dev/null; sleep 3; g "flatpak kill $NEW" >/dev/null 2>&1
g "setsid -f flatpak run $NEW run </dev/null >/tmp/new-run3.log 2>&1"
check new_app_runs_without_the_old_one wait_for 90 alive
status $NEW | jq . >"$out/11-new-status-after-uninstall.json"
check still_no_setup test "$(jq -r '.setup_step // "none"' "$out/11-new-status-after-uninstall.json")" = none
listing $NEW >"$out/11-new-files-after-uninstall.txt"
check files_still_there_after_uninstall subset "$out/03-old-files.txt" "$out/11-new-files-after-uninstall.txt"
check no_download_after_uninstall test "$(g "sed 's/\x1b\[[0-9;]*m//g' /tmp/new-run3.log | grep -ci downloading" | tail -n1)" = 0
shot 12-new-after-uninstall.png
ctl $NEW quit >/dev/null; sleep 2; g "flatpak kill $NEW" >/dev/null 2>&1

printf '[%s]\n' "$(IFS=,; echo "${results[*]}")" | jq . >"$out/results.json"
echo "failed: $fail"
exit $fail
