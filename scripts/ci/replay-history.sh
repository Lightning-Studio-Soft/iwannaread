#!/usr/bin/env bash
# What the classifier would have decided for each of the last N commits of a branch, and the
# runner minutes that costs against the old workflow (docs/phase2/ci.md, "Estimates").
#
#   scripts/ci/replay-history.sh [<ref> [<n>]]    # default: HEAD, 60
#
# One TSV row per commit (first parent): sha, files changed, the jobs it runs, minute-equivalents
# before and after, the subject. Then a summary. It reads the recorded workspace graph
# (scripts/ci/testdata/metadata.json), so it runs anywhere with bash, git and jq; the
# platform-cfg check reads the files of the current checkout, so for a commit that deleted or
# rewrote a file it uses today's version of it: an approximation, the only one.
#
# The cost model is in minute-equivalents (a Windows minute counts 2, a macOS minute 10; every job
# is rounded up to whole minutes). Override a constant with the environment variable of the same
# name. "Before" is the old ci.yml, every job on every run, as measured on 2026-12-06 (cold
# caches). "After" assumes warm caches, which no CI run has shown yet: see ci.md.
set -euo pipefail

ref=${1:-HEAD}
n=${2:-60}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(git rev-parse --show-toplevel)

# Before: one run of the old workflow (measured, 2026-12-06, cold).
BEFORE=${BEFORE:-313}                  # linux 21 + notices 4 + quality 24 + windows 42*2 + macos 18*10
# After: the fixed costs of the jobs of the new one.
CHANGES=${CHANGES:-1}
GATE=${GATE:-1}
LINUX_SETUP=${LINUX_SETUP:-3}          # checkout, Nix install, dev shell from cache.nixos.org, cache restore
LINUX_NOTICES=${LINUX_NOTICES:-1.5}
LINUX_DENY=${LINUX_DENY:-0.5}
LINUX_LICENCES=${LINUX_LICENCES:-0.5}
LINT_TEST_FULL=${LINT_TEST_FULL:-12}   # clippy + tests of the whole workspace with the dependencies cached
WINE=${WINE:-10}
CROSS=${CROSS:-3}
WIN_NATIVE=${WIN_NATIVE:-34}           # 17 minutes at 2x
MAC_NATIVE=${MAC_NATIVE:-80}           # 8 minutes at 10x
QUALITY_SETUP=${QUALITY_SETUP:-3}
Q_CER=${Q_CER:-11}                     # models 1 + synthetic set 2 + CER gates 8
Q_MINI=${Q_MINI:-12}
Q_MT=${Q_MT:-3}

total_pkgs=$(jq '.packages | length' "$here/testdata/metadata.json")

# <classifier output> -> "<jobs>\t<minute-equivalents after>"
cost_of() {
    local out=$1 jobs="changes ci" after=$((CHANGES + GATE)) cost q npk
    get() { sed -n "s/^$1=//p" <<< "$out"; }
    if [ "$(get linux)" = true ]; then
        npk=$(wc -w <<< "$(get packages)")
        cost=$LINUX_SETUP
        [ "$(get notices)" = true ] && cost=$(echo "$cost + $LINUX_NOTICES" | bc)
        [ "$(get deny)" = true ] && cost=$(echo "$cost + $LINUX_DENY" | bc)
        [ "$(get licences)" = true ] && cost=$(echo "$cost + $LINUX_LICENCES" | bc)
        if [ "$(get rust)" = true ]; then cost=$(echo "$cost + $LINT_TEST_FULL * $npk / $total_pkgs" | bc -l); fi
        [ "$(get wine)" = true ] && cost=$(echo "$cost + $WINE" | bc)
        [ "$(get cross)" = true ] && cost=$(echo "$cost + $CROSS" | bc)
        after=$(echo "$after + $cost" | bc -l)
        jobs="$jobs linux"
    fi
    if [ "$(get native)" = true ]; then
        after=$(echo "$after + $WIN_NATIVE + $MAC_NATIVE" | bc)
        jobs="$jobs native"
    fi
    if [ "$(get quality)" = true ]; then
        q=$QUALITY_SETUP
        [ "$(get q_cer)" = true ] && q=$(echo "$q + $Q_CER" | bc)
        [ "$(get q_mini)" = true ] && q=$(echo "$q + $Q_MINI" | bc)
        [ "$(get q_mt)" = true ] && q=$(echo "$q + $Q_MT" | bc)
        after=$(echo "$after + $q" | bc)
        jobs="$jobs quality"
    fi
    if [ "$(get packaging)" = true ] && [ "$(get linux)" != true ]; then jobs="$jobs packaging-checks"; fi
    printf '%s\t%.0f' "$jobs" "$after"
}

# A merge-queue run checks everything.
full=$(CI_ROOT=$root CI_METADATA=$here/testdata/metadata.json "$here/changes.sh" --all < /dev/null 2> /dev/null)
queue=$(cost_of "$full" | cut -f2)

printf 'sha\tfiles\tjobs\tbefore\tpr_run\tpr_run_and_queue\tsubject\n'
git log --first-parent --format='%h' -n "$n" "$ref" | while read -r c; do
    paths=$(git diff --no-renames --name-only "$c^" "$c" 2> /dev/null || true)
    [ -n "$paths" ] || continue
    out=$(CI_ROOT=$root CI_METADATA=$here/testdata/metadata.json "$here/changes.sh" <<< "$paths" 2> /dev/null)
    res=$(cost_of "$out")
    after=${res##*$'\t'}
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$c" "$(wc -l <<< "$paths")" "${res%$'\t'*}" "$BEFORE" "$after" "$((after + queue))" "$(git log -1 --format=%s "$c" | cut -c1-70)"
done | tee /dev/stderr | awk -F'\t' 'NR>1 { b+=$4; a+=$5; q+=$6; n++ } END { printf "commits\t%d\tbefore(one run each)\t%d\tbefore(push+pull_request runs)\t%d\tafter(pr run)\t%d\tafter(pr run + queue run)\t%d\n", n, b, 2*b, a, q }'
