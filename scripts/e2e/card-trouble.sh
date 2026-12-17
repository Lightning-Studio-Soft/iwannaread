#!/usr/bin/env bash
# End-to-end test of the capture card's trouble, as the overlay shows it: the
# pipeline says why the card cannot be read (`card_trouble`), the overlay
# shows it as a badge and, when USB power saving may be the cause, opens
# Settings at once with the explanation and a "Fix" button. Run inside
# `nix develop` after `cargo build --workspace`.
#
#   scripts/e2e/card-trouble.sh <display-number> <out-dir>      (headless sway)
#
# The fix runs `pkexec iwannaread-usb-power-fix 5-2`. Here a fake pkexec
# stands in, first as a closed password prompt (exit 126), then as a granted
# one, so no real password prompt can ever open from a test. The real fix,
# through a password prompt, is checked in the Fedora VM and on the real-card PC
# (docs/phase2/capture-card.md "Real hardware").
set -uo pipefail

comp=sway; disp=${1:?display}; out=${2:?out dir}
# shellcheck source=lib.sh
source "$(dirname "$0")/lib.sh"
export IWR_NO_HOTKEYS=1 IWR_NO_TRAY=1
e2e_start

fake=$state/fake-bin; mkdir -p "$fake"
cat >"$fake/pkexec" <<EOF
#!/bin/sh
echo "\$*" >>"$out/pkexec-calls.txt"
[ -e "$state/slow" ] && sleep 3   # a person typing the password
if [ -e "$state/grant" ]; then echo "controller 0000:0c:00.4: active; card 5-2: active"; exit 0; fi
echo "Request dismissed" >&2; exit 126
EOF
chmod +x "$fake/pkexec"
export PATH=$fake:$PATH

"$bin/iwannaread" overlay --log "$out/overlay.jsonl" >"$out/overlay.stderr" 2>&1 &
for _ in $(seq 100); do ctl status >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1
ctl external 1920 1080 >/dev/null

# 1. A busy card with no power-saving suspect: a badge, Settings stays shut.
ctl json '{"cmd":"card_trouble","message":"Another app is using the capture card. Close it; translating starts again by itself."}' >/dev/null
s=$(status)
check busy_card_shows_a_badge test "$(jq -r '.card_trouble // "" | startswith("Another app")' <<<"$s")" = true
check busy_card_offers_no_fix test "$(jq -r '.card_fix // "none"' <<<"$s")" = none
check busy_card_leaves_settings_shut test "$(jq -r .settings_open <<<"$s")" = false
shot 01-busy-badge.png

# 2. Stopped by USB power saving: Settings opens at once, with the fix.
msg='USB power saving has stopped the capture card: its USB controller (0000:0c:00.4) cannot wake it. Press Fix in Settings to wake it and keep it awake (it asks for your password), or unplug the card and plug it back in.'
ctl json "$(jq -cn --arg m "$msg" '{cmd:"card_trouble",message:$m,usb_power:"5-2"}')" >/dev/null
for _ in $(seq 50); do [ "$(jq -r .settings_open <<<"$(ctl status)")" = true ] && break; sleep 0.1; done
sleep 1
s=$(status)
check power_saving_opens_settings test "$(jq -r .settings_open <<<"$s")" = true
check power_saving_offers_the_fix test "$(jq -r .card_fix <<<"$s")" = 5-2
shot 02-settings-with-fix.png

fix() { # press Fix; wait for its outcome
  ctl setting card fix >/dev/null
  for _ in $(seq 100); do
    st=$(jq -r '.card_fix_status // ""' <<<"$(ctl status)")
    case $st in "" | Waiting*) sleep 0.1 ;; *) break ;; esac
  done
}

# 3. While the prompt is open the overlay gets out of its way (it opened
#    under the mirror on the real-card PC's monitor), then comes back with the answer.
touch "$state/slow"
ctl setting card fix >/dev/null
sleep 1
s=$(status)
check prompt_open_closes_settings test "$(jq -r .settings_open <<<"$s")" = false
check prompt_open_takes_no_clicks test "$(jq '.input_region | length' <<<"$s")" -eq 0
shot 03a-out-of-the-way.png
bar=$(jq -c '.panel' <<<"$s")
bx=$(jq '.x + .width / 2 | floor' <<<"$bar"); by=$(jq '.y + .height / 2 | floor' <<<"$bar")
check prompt_open_draws_nothing near "$(luma "$out/03a-out-of-the-way.png" "$bx" "$by")" "$(luma "$out/03a-out-of-the-way.png" 5 5)" 12
for _ in $(seq 100); do
  case $(jq -r '.card_fix_status // ""' <<<"$(ctl status)") in "" | Waiting*) sleep 0.1 ;; *) break ;; esac
done
rm -f "$state/slow"
s=$(status)
check settings_come_back_with_the_answer test "$(jq -r .settings_open <<<"$s")" = true

# 4. That prompt was closed: not fixed, and it says why.
check closed_prompt_is_not_fixed test "$(jq -r .card_fix_status <<<"$s")" = "Not fixed: the password prompt was closed."
check fix_runs_the_helper_for_that_device grep -q "iwannaread-usb-power-fix 5-2$" "$out/pkexec-calls.txt"
shot 03-prompt-closed.png

# 5. Granted: fixed. (The card then works again, below.)
touch "$state/grant"
fix
s=$(status)
check granted_prompt_fixes test "$(jq -r '.card_fix_status | startswith("Fixed: the card is kept awake")' <<<"$s")" = true
check fix_is_logged test "$(count "$out/overlay.jsonl" card_fixed)" -eq 2
shot 04-fixed.png

# 6. The card works again: the trouble and its badge go.
ctl json '{"cmd":"card_trouble","message":""}' >/dev/null
s=$(status)
check trouble_clears test "$(jq -r '.card_trouble // "none"' <<<"$s")" = none
check fix_offer_clears test "$(jq -r '.card_fix // "none"' <<<"$s")" = none
shot 05-cleared.png

e2e_finish
