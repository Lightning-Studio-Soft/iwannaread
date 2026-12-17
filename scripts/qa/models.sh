#!/usr/bin/env bash
# Release QA, the models gate (docs/phase2/release-qa.md): the first-run
# download from Hugging Face, interrupted and resumed, SHA-256 verified.
#
#   nix develop -c scripts/qa/models.sh <out-dir> [iwannaread]
#
# 1. `iwannaread download-models` into an empty directory, killed (SIGKILL)
#    once a .partial file holds 4 MB or more;
# 2. `iwr-models fetch` (the same downloader, which prints its requests) must
#    resume that file with an HTTP Range request;
# 3. `iwannaread download-models` again: everything installed, nothing fetched;
# 4. `iwr-models verify` re-hashes every file against models.toml.
# Network: about 134 MB from huggingface.co. No display is used: the
# session variables are cleared so nothing can reach the live desktop.
set -uo pipefail
outdir=${1:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
app=${2:-$root/.cache/packaging/nix-result/bin/iwannaread}
mkdir -p "$outdir"; out=$(cd "$outdir" && pwd)
p=models
rm -f "$out/$p"-*
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS XDG_SESSION_ID
dir=$root/.cache/qa/models-dl; rm -rf "$dir"; mkdir -p "$dir"
ids=(ppocrv6-tiny-det ppocrv6-small-rec opus-mt-ja-en)
fail=0; results=()
check() { local n=$1; shift; if "$@"; then results+=("{\"check\":\"$n\",\"pass\":true}"); echo "PASS $n"
  else results+=("{\"check\":\"$n\",\"pass\":false}"); echo "FAIL $n"; fail=1; fi; }
"$app" download-models --models "$dir" >"$out/$p-1-interrupted.log" 2>&1 &
pid=$!
partial=
for _ in $(seq 1200); do
  partial=$(find "$dir" -name '*.partial' -size +4M 2>/dev/null | head -n1)
  [ -n "$partial" ] && break
  kill -0 "$pid" 2>/dev/null || break
  sleep 0.05
done
kill -9 "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
pkill -9 -P "$pid" 2>/dev/null
sleep 0.5
{ echo "killed with SIGKILL; partial files left:"; find "$dir" -name '*.partial' -printf '%s %P\n'; } >>"$out/$p-1-interrupted.log"
check interrupted_with_a_partial_file test -n "$partial"
"$root/target/release/iwr-models" fetch "${ids[@]}" --dir "$dir" >"$out/$p-2-resume.log" 2>&1
check resume_finished test $? -eq 0
check resumed_with_range grep -q 'resuming with Range: bytes=[1-9]' "$out/$p-2-resume.log"
"$app" download-models --models "$dir" >"$out/$p-3-again.log" 2>&1
check second_run_succeeds test $? -eq 0
check second_run_downloads_nothing bash -c "! grep -qE '[0-9.]+ [KM]i?B of' '$out/$p-3-again.log'"
"$root/target/release/iwr-models" verify "${ids[@]}" --dir "$dir" >"$out/$p-4-verify.log" 2>&1
check every_file_verifies test $? -eq 0
check no_partial_left test -z "$(find "$dir" -name '*.partial')"
{ echo "{\"kind\":\"models\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
