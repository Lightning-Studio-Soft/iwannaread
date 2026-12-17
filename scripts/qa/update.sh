#!/usr/bin/env bash
# Release QA, the update gate (docs/phase2/release-qa.md): an older build
# writes settings, picks a user glossary and fills the translation memory;
# this build then starts on the same files and must keep all three.
#
#   nix develop -c scripts/qa/update.sh <display> <out-dir> <old-iwannaread> <new-iwannaread>
#
# Both binaries are Nix packages (bin/iwannaread); the older one is built from
# an earlier commit: nix build 'git+file://<repo>?rev=<sha>#iwannaread'.
# Nested sway, iwr-stimulus playing the VN script, OPUS-MT, the default
# translation memory ($XDG_DATA_HOME/iwannaread/tm.sqlite3).
set -uo pipefail
comp=sway
disp=${1:?display}; out=${2:?out dir}; old=${3:?old iwannaread}; new=${4:?new iwannaread}
# shellcheck source=../e2e/lib.sh
source "$(dirname "$0")/../e2e/lib.sh"
p=update
rm -f "$out/$p"-*
e2e_start
case "$XDG_RUNTIME_DIR" in /tmp/claude-1000/iwr-rt*) ;; *) echo "refusing: $XDG_RUNTIME_DIR" >&2; exit 2 ;; esac
export IWR_NO_HOTKEYS=1 IWR_NO_SETUP=1 IWR_NO_TRAY=1
export XDG_CONFIG_HOME=$state/config XDG_DATA_HOME=$state/data
mkdir -p "$XDG_CONFIG_HOME/iwannaread/glossaries" "$XDG_DATA_HOME"
main=$(cd "$root" && git rev-parse --path-format=absolute --git-common-dir)
export IWR_MODELS_DIR=${IWR_MODELS_DIR:-$(dirname "$main")/.cache/models}
rel=$root/target/release
cat >"$XDG_CONFIG_HOME/iwannaread/glossaries/qa-update.toml" <<'TOML'
name = "QA update"
[[term]]
jp = "本屋"
en = "QA-bookshop"
TOML
app_pid=
start_game() {
  "$rel/iwr-stimulus" --cjk-font --fullscreen --title "Stimulus VN" --script "$root/scripts/e2e/pipeline-vn.txt" \
    --log "$out/$p-$1-game.jsonl" >"$out/$p-$1-game.stderr" 2>&1 &
  game_pid=$!
  wait_for_event "$out/$p-$1-game.jsonl" line_shown 100 || echo "game did not start"
  sleep 1.5
}
stop_both() {
  [ -n "$app_pid" ] && { "$new" ctl quit >/dev/null 2>&1; for _ in $(seq 100); do kill -0 "$app_pid" 2>/dev/null || break; sleep 0.1; done; kill "$app_pid" 2>/dev/null; wait "$app_pid" 2>/dev/null; }
  app_pid=
  kill "$game_pid" 2>/dev/null; wait "$game_pid" 2>/dev/null
}
trap 'stop_both; e2e_cleanup' EXIT
ntrans() { grep -c '"event":"translation"' "$1" 2>/dev/null || true; }
wait_trans() { local i; for i in $(seq 600); do [ "$(ntrans "$1")" -ge "$2" ] && return 0; sleep 0.1; done; return 1; }
advance() { click 640 150; sleep 0.3; }
run_app() { # run_app <label> <binary>
  (cd "$XDG_RUNTIME_DIR" && exec env -u IWR_FONT_REGULAR -u IWR_FONT_BOLD -u LD_LIBRARY_PATH "$2" run --window "Stimulus VN" \
    --translator opus-mt --log "$out/$p-$1-pipeline.jsonl" --overlay-log "$out/$p-$1-overlay.jsonl") \
    >"$out/$p-$1-app.stdout" 2>"$out/$p-$1-app.stderr" &
  app_pid=$!
}

# ---- the older build: settings, glossary, translation memory
start_game old
run_app old "$old"
wait_trans "$out/$p-old-pipeline.jsonl" 1 || echo "old: no first translation"
"$old" ctl setting theme sakura >/dev/null 2>&1
"$old" ctl setting opacity 0.6 >/dev/null 2>&1
"$old" ctl setting glossary qa-update >/dev/null 2>&1
sleep 2
for i in 1 2 3; do n=$(ntrans "$out/$p-old-pipeline.jsonl"); advance; wait_trans "$out/$p-old-pipeline.jsonl" $((n + 1)); sleep 0.5; done
shot "$p-01-old-build.png"
"$old" ctl status >"$out/$p-old-status.json" 2>&1
stop_both
cp "$XDG_CONFIG_HOME/iwannaread/config.toml" "$out/$p-old-config.toml" 2>/dev/null
tm=$XDG_DATA_HOME/iwannaread/tm.sqlite3
sq() { nix shell nixpkgs#sqlite -c sqlite3 "$tm" "$@" 2>&1; }
{ echo "== tables"; sq .tables; echo "== rows"; for t in $(sq .tables); do echo "$t $(sq "select count(*) from $t")"; done; } >"$out/$p-old-tm.txt"
check old_build_wrote_settings grep -q sakura "$out/$p-old-config.toml"
# Builds before 2026-10-17 have no glossaries: then only the settings and the
# translation memory can be carried over (the report says which).
old_has_glossary=0; grep -q 'qa-update' "$out/$p-old-config.toml" && old_has_glossary=1
check old_build_filled_the_tm test -s "$tm"

# ---- this build on the same files
start_game new
run_app new "$new"
wait_trans "$out/$p-new-pipeline.jsonl" 1 || echo "new: no first translation"
for i in 1 2 3; do n=$(ntrans "$out/$p-new-pipeline.jsonl"); advance; wait_trans "$out/$p-new-pipeline.jsonl" $((n + 1)); sleep 0.5; done
sleep 1; move 1275 6
shot "$p-02-new-build.png"
"$new" ctl status >"$out/$p-new-status.json" 2>&1
stop_both
cp "$XDG_CONFIG_HOME/iwannaread/config.toml" "$out/$p-new-config.toml" 2>/dev/null
{ echo "== rows"; for t in $(sq .tables); do echo "$t $(sq "select count(*) from $t")"; done; } >"$out/$p-new-tm.txt"
diff "$out/$p-old-config.toml" "$out/$p-new-config.toml" >"$out/$p-config.diff" 2>&1
check new_build_kept_the_theme grep -q sakura "$out/$p-new-config.toml"
check new_build_kept_the_opacity grep -qE '^background_opacity *= *0\.6' "$out/$p-new-config.toml"
check user_glossary_file_untouched grep -q 'QA-bookshop' "$XDG_CONFIG_HOME/iwannaread/glossaries/qa-update.toml"
if [ "$old_has_glossary" = 1 ]; then
  check new_build_kept_the_glossary grep -q 'qa-update' "$out/$p-new-config.toml"
  check new_build_loaded_the_glossary jq -e -s 'map(select(.event == "glossary"))[0].terms >= 1' "$out/$p-new-pipeline.jsonl"
  check glossary_term_used jq -e -s 'map(select(.event == "translation") | .text) | any(test("QA-bookshop"))' "$out/$p-new-pipeline.jsonl"
else
  echo "the older build has no glossaries: glossary carry-over not applicable" >"$out/$p-glossary-not-applicable.txt"
fi
check new_build_reads_the_old_tm jq -e -s 'map(select(.event == "translation" and .tm_hit == true)) | length >= 1' "$out/$p-new-pipeline.jsonl"
jq -s 'map(select(.event == "translation") | {generation, translator, tm_hit, text})' "$out/$p-new-pipeline.jsonl" >"$out/$p-new-translations.json" 2>/dev/null
{ echo "{\"kind\":\"update\",\"old\":\"$(readlink -f "$old")\",\"new\":\"$(readlink -f "$new")\",\"pass\":$([ "$fail" = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
command -v oxipng >/dev/null && oxipng -o 3 --strip safe -q "$out/$p"-*.png 2>/dev/null
mv -f "$out/wl-input.log" "$out/$p-wl-input.log" 2>/dev/null
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
