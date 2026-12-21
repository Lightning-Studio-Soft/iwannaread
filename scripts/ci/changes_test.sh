#!/usr/bin/env bash
# Tests scripts/ci/changes.sh with fake changed-path lists against a recorded workspace
# (scripts/ci/testdata/metadata.json: `cargo metadata --no-deps` with the paths made relative).
#
#   scripts/ci/changes_test.sh          # needs bash and jq only
#   scripts/ci/changes_test.sh --live   # also: every tracked file has a rule, against the real workspace (needs cargo)
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
script=$here/changes.sh
export CI_METADATA=$here/testdata/metadata.json

# A fake checkout, so the platform-cfg check reads files that exist.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export CI_ROOT=$tmp
mkdir -p "$tmp/crates/surface/src" "$tmp/crates/vision/src" "$tmp/crates/translate/src" "$tmp/crates/ui/src"
printf '#[cfg(windows)]\nfn win() {}\n' > "$tmp/crates/surface/src/lib.rs"
printf 'pub fn plain() {}\n' > "$tmp/crates/vision/src/lib.rs"
printf 'pub fn plain() {}\n' > "$tmp/crates/translate/src/lib.rs"
printf '#[cfg(target_os = "macos")]\nfn mac() {}\n' > "$tmp/crates/ui/src/lib.rs"
mkdir -p "$tmp/crates/app/src"
printf '#[cfg(windows)]\n#[test]\nfn windows_asks_nothing() {}\n' > "$tmp/crates/app/src/settings.rs"

fail=0
checks=0

# run <label> <paths, one per line> -> prints the output
run() { printf '%s\n' "$2" | "$script" 2> /dev/null; }

# expect <label> <paths> <key=value>...: every key=value line must be in the output
expect() {
    local label=$1 paths=$2 out line
    shift 2
    out=$(run "$label" "$paths") || { echo "FAIL $label: the script failed"; fail=1; return; }
    for line in "$@"; do
        checks=$((checks + 1))
        if ! grep -qxF -- "$line" <<< "$out"; then
            echo "FAIL $label: wanted '$line', got:"
            grep -F "${line%%=*}=" <<< "$out" | sed 's/^/    /' || true
            fail=1
        fi
    done
}

# Docs only: nothing heavy.
expect "README" "README.md" full=false rust=false linux=false native=false quality=false packaging=false
expect "docs and media" $'docs/phase2/ci.md\ndocs/media/a.png\ndocs/verification/phase2/x/01.png' rust=false linux=false native=false quality=false
expect "agent notes and github templates" $'agent-notes/testing.md\n.github/PULL_REQUEST_TEMPLATE.md\nCONTRIBUTING.md' rust=false linux=false native=false
expect "a crate's own markdown" "crates/vision/README.md" rust=false linux=false
expect "specs and scripts the PR CI never runs" $'scripts/e2e/all.sh\nspikes/ttft/src/main.rs\nfuzz/Cargo.toml\nscripts/vm/x.sh' rust=false linux=false native=false

# One crate: it and its reverse dependencies, not the workspace.
expect "a leaf crate" "crates/store/src/lib.rs" full=false workspace=false packages="iwannaread iwr-pipeline iwr-pipeline-report iwr-store" \
    pkg_args="-p iwannaread -p iwr-pipeline -p iwr-pipeline-report -p iwr-store" linux=true native=false quality=false wine=true
expect "the core crate" "crates/core/src/lib.rs" full=false workspace=false rust=true cross=true
expect "the models crate has no dependents but the binary" "crates/models/src/lib.rs" \
    packages="iwannaread iwr-local-ai iwr-models iwr-pipeline iwr-pipeline-report" q_cer=true q_mini=true q_mt=false
expect "a tool nobody depends on" "tools/wl-input/src/main.rs" packages=iwr-wl-input pkg_args="-p iwr-wl-input" wine=false cross=false
expect "the binary" "crates/app/src/main.rs" packages=iwannaread pkg_args="-p iwannaread"
expect "a test golden" "crates/ui/tests/golden/a.png" packages="iwannaread iwr-ui" q_mini=true
expect "two crates join" $'crates/bus/src/lib.rs\ncrates/remote/src/lib.rs' full=false \
    packages="iwannaread iwr-bus iwr-minigames iwr-pipeline iwr-pipeline-report iwr-remote iwr-stimulus"

# Files a test reads from outside its crate.
expect "models.toml" "models.toml" full=false licences=true notices=true q_cer=true packages="iwannaread iwr-local-ai iwr-models iwr-pipeline iwr-pipeline-report"
expect "the OCR set" "eval/ocr/cases.tsv" packages="iwannaread iwr-minigames iwr-pipeline iwr-pipeline-report iwr-stimulus iwr-vision" q_cer=true q_mt=false
expect "the MT eval data" "eval/mt/gates.json" q_mt=true q_cer=false packages="iwannaread iwr-local-ai iwr-pipeline iwr-pipeline-report iwr-translate"
expect "OCR samples under docs/verification" "docs/verification/phase0/ocr/samples/a.png" q_cer=true rust=true
expect "other evidence" "docs/verification/phase2/ci/01.png" rust=false quality=false
expect "the D-Bus test config" "scripts/nested/dbus-session.conf" packages="iwannaread iwr-bus iwr-minigames iwr-pipeline iwr-pipeline-report iwr-stimulus"
expect "the licence text" "LICENSE" packages=iwannaread notices=true
expect "the notices" "THIRD-PARTY-NOTICES" packages=iwannaread notices=true deny=false

# Quality only for vision, models and OCR data.
expect "translate is MT only" "crates/translate/src/lib.rs" q_mt=true q_cer=false q_mini=false native=false
expect "vision is OCR" "crates/vision/src/lib.rs" q_cer=true q_mini=true native=false
expect "the quality scripts" "scripts/eval/ocr-set.sh" q_cer=true rust=false linux=false
expect "synthetic OCR tool" "tools/synth-ocr/src/main.rs" q_cer=true rust=false
expect "mt-eval" "tools/mt-eval/src/main.rs" q_mt=true q_cer=false rust=false

# Packaging.
expect "packaging" "packaging/flatpak/com.example.yml" packaging=true rust=false linux=false notices=false native=false
expect "llama pin script" "scripts/packaging/llama-pin.sh" packaging=true rust=false
expect "the runtime pin in local-ai" "crates/local-ai/src/runtime.rs" packaging=true rust=true
expect "packaging scripts we do not run" "scripts/packaging/appimage.sh" packaging=false rust=false
expect "the Windows installer (windows-package.yml tests it)" $'packaging/windows/iwannaread.nsi\nscripts/packaging/windows.sh' \
    packaging=false rust=false linux=false full=false
expect "the programs' icon and version, linked into the app too" "crates/cli/windows/resources.rs" \
    packages="iwannaread iwannaread-cli" rust=true full=false
expect "a Windows-only test in the app runs natively (ci.yml's setup capture tests)" "crates/app/src/settings.rs" \
    native=true rust=true
expect "the macOS package" "packaging/macos/Info.plist" packaging=false rust=false linux=false notices=false
expect "the macOS package script" "scripts/packaging/mac.sh" packaging=false rust=false
expect "notice texts" "packaging/notices/x.txt" notices=true linux=true rust=false
expect "cargo-deny config" "deny.toml" deny=true linux=true rust=false full=false

# Anything that can change what every crate builds runs everything.
for p in Cargo.toml Cargo.lock flake.nix flake.lock clippy.toml rust-toolchain.toml .cargo/config.toml third_party/layershellev/src/lib.rs \
    .github/workflows/ci.yml scripts/ci/changes.sh; do
    expect "$p" "$p" full=true workspace=true native=true quality=true deny=true packaging=true licences=true notices=true linux=true wine=true cross=true
done

# Something nothing names, and something under crates/ that is no member: everything.
expect "an unknown top-level file" "mystery.bin" full=true
expect "a path under crates/ that is no member" "crates/none/src/lib.rs" full=true
expect "a mix: one unknown path wins" $'README.md\nmystery.bin' full=true
expect "no input" "" full=true

# Platform code: native on a pull request.
expect "a platform cfg in a native crate" "crates/surface/src/lib.rs" native=true full=false
expect "a macOS cfg in the UI" "crates/ui/src/lib.rs" native=true full=false
expect "no platform code in vision" "crates/vision/src/lib.rs" native=false
expect "a crate manifest" "crates/translate/Cargo.toml" native=true full=false
expect "a path named for a platform" "crates/capture/src/windows/mod.rs" native=true

# The Wine and cross-check lists follow the affected set.
expect "wine for vision, no cross (its tokenizer compiles C)" "crates/vision/src/lib.rs" wine=true cross=false wine_exe=true \
    "wine_test_args=-p iwr-vision" "cross_args="
expect "wine and cross for core" "crates/core/src/lib.rs" wine=true cross=true "cross_args=-p iwr-core -p iwr-capture -p iwr-translate -p iwr-bus -p iwr-surface -p iwr-ui"
expect "no wine for a tool" "tools/hdmi-sim/src/main.rs" wine=false cross=false

# --all (merge queue, main, nightly, by hand) with no input.
out=$("$script" --all < /dev/null 2> /dev/null)
for line in full=true workspace=true native=true quality=true wine=true cross=true linux=true; do
    checks=$((checks + 1))
    grep -qxF -- "$line" <<< "$out" || { echo "FAIL --all: wanted $line"; fail=1; }
done

# A workspace that cannot be read fails open.
out=$(printf 'README.md\n' | CI_METADATA=/nonexistent "$script" 2> /dev/null) || true
checks=$((checks + 1))
grep -qxF full=true <<< "$out" || { echo "FAIL unreadable workspace: not full"; fail=1; }

# CRLF input and blank lines.
out=$(printf 'README.md\r\n\r\n' | "$script" 2> /dev/null)
checks=$((checks + 1))
grep -qxF full=false <<< "$out" || { echo "FAIL crlf: README.md is not docs"; fail=1; }

if [ "${1:-}" = --live ]; then
    # Every tracked file has a rule (an unlisted file runs everything: a rule should name it).
    unset CI_METADATA CI_ROOT
    cd "$here/../.."
    un=$(git ls-files | "$script" --unlisted)
    checks=$((checks + 1))
    if [ -n "$un" ]; then
        echo "FAIL live: files no rule names:"
        head -20 <<< "$un" | sed 's/^/    /'
        fail=1
    fi
fi

if [ "$fail" = 0 ]; then
    echo "changes_test.sh: $checks checks passed"
else
    echo "changes_test.sh: FAILED"
    exit 1
fi
