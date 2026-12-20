#!/usr/bin/env bash
# End-to-end test: a first setup that is quit before its end comes back at the
# next start; a finished one does not (agent-notes/app.md "First-run setup").
# Run inside `nix develop` after `cargo build -p iwannaread`.
#
#   scripts/e2e/setup-resume.sh <display-number> <out-dir>      (headless sway)
#
# Starts `iwannaread run` four times on one empty config dir:
#   1. no settings: the setup opens; one choice (a preset) is made; quit.
#   2. the setup opens again (step "welcome"); it is finished, the window click
#      is skipped with a right click; quit.
#   3. the setup stays shut (no `setup_step`, `settings_open` false, no `settings_open` event).
# The assertions read the app's own `ctl status` and event logs, and the saved
# `config.toml`. Nothing is captured before the setup ends (no game is run);
# the pipeline's own failures after it are not what this test is about.
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1 IWR_NO_MODEL_DOWNLOAD=1
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$root/.cache/models}
e2e_start
unset IWR_NO_SETUP
cat /proc/loadavg >"$out/loadavg-start.txt"
cfg=$XDG_CONFIG_HOME/iwannaread/config.toml
rm -f "$cfg"

wait_until() { local n=$1 i; shift; for i in $(seq "$n"); do "$@" && return 0; sleep 0.1; done; return 1; }
step_is() { [ "$(ctl status 2>/dev/null | jq -r '.setup_step // "none"')" = "$1" ]; }
logged() { local n; n=$(grep -c "\"event\":\"$2\"" "$1" 2>/dev/null); [ "${n:-0}" -ge "${3:-1}" ]; }
alive() { kill -0 "$app" 2>/dev/null; }
# start_app <n>: one run of the app with its own overlay log.
start_app() {
  "$bin/iwannaread" run --log "$out/run$1-pipeline.jsonl" --overlay-log "$out/run$1-overlay.jsonl" \
    >"$out/run$1-app.stderr" 2>&1 &
  app=$!
  wait_until 300 ctl status >/dev/null 2>&1
}
quit_app() {
  ctl quit >/dev/null 2>&1
  wait_until 100 test ! -d "/proc/$app"
  kill "$app" 2>/dev/null
  wait "$app" 2>/dev/null
  rm -f "$IWR_CONTROL_SOCKET"
}

# Run 1: the first start, one choice, quit.
start_app 1
wait_until 300 step_is welcome
check first_start_opens_the_setup step_is welcome
ctl setting setup next >/dev/null
wait_until 30 step_is preset
ctl setting preset game >/dev/null
wait_until 50 test -s "$cfg"
check a_choice_saves_the_settings test -s "$cfg"
check the_file_says_the_setup_is_not_over grep -qx 'setup_complete = false' "$cfg"
cp "$cfg" "$out/config-after-one-choice.toml"
quit_app

# Run 2: the setup is back; finish it.
start_app 2
wait_until 300 step_is welcome
check quit_setup_opens_again_at_the_next_start step_is welcome
shot 02-second-start.png
check the_reopened_sheet_logs_settings_open logged "$out/run2-overlay.jsonl" settings_open
check the_choice_made_before_is_kept grep -q 'preset = "game"' "$cfg"
for _ in 1 2 3 4 5 6 7 8; do
  step_is "done" && break
  ctl setting setup next >/dev/null
  sleep 0.4
done
wait_until 30 step_is "done"
ctl setting setup finish >/dev/null
# The PC path's window click: skip it (right click). Where the backend does not
# ask, the setup is already over.
if wait_until 50 step_is window; then
  sleep 0.5
  rclick 640 400
fi
wait_until 100 logged "$out/run2-overlay.jsonl" setup_complete
check finishing_the_setup_ends_it logged "$out/run2-overlay.jsonl" setup_complete
check the_file_no_longer_says_unfinished test "$(grep -c setup_complete "$cfg")" = 0
cp "$cfg" "$out/config-after-setup.toml"
quit_app

# Run 3: the setup stays shut.
start_app 3
# The sheet logs `settings_open` when it opens (runs 1 and 2 do within a
# second); give it 4 s to show up, which it must not.
wait_until 40 logged "$out/run3-overlay.jsonl" settings_open
check finished_setup_does_not_open_again test "$(ctl status | jq -r '.setup_step // "none"')" = none
check no_settings_sheet_on_the_next_start test "$(ctl status | jq -r '.settings_open')" = false
check the_next_start_logs_no_sheet test "$(grep -c '"event":"settings_open"' "$out/run3-overlay.jsonl")" = 0
quit_app
cat /proc/loadavg >"$out/loadavg-end.txt"
e2e_finish
