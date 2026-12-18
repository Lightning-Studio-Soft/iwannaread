#!/usr/bin/env bash
# Regenerate the Phase 1 store/models evidence in docs/verification/phase1/store-models.
# Run from the repo root on the host (it calls `nix develop` itself):
#   scripts/evidence/store-models.sh [all|checks|tests|faults|licences|live|keyring|wine]
# `live` downloads from huggingface.co; `keyring` starts a private bus and a
# scratch gnome-keyring (scripts/secrets/isolated-keyring.sh).
set -uo pipefail

ROOT=$(git rev-parse --show-toplevel)
OUT=$ROOT/docs/verification/phase1/store-models
# shellcheck source=/dev/null
source "$ROOT/scripts/rt.sh"
SCRATCH=$(iwr_rt_base) || exit 1
SCRATCH=$SCRATCH/iwr-evidence-store-models
mkdir -p "$OUT"
cd "$ROOT" || exit 1
what=${1:-all}

header() { # file title
  {
    echo "# $2"
    echo "# date: $(date -Is)  commit: $(git rev-parse --short HEAD)$(git diff --quiet HEAD -- crates models.toml || echo ' (+ uncommitted changes)')"
    echo "# host: $(uname -srm)  loadavg: $(cut -d' ' -f1-3 /proc/loadavg)"
  } >"$1"
}

run() { # file command...
  local f=$1; shift
  { echo; echo "\$ $*"; } >>"$f"
  "$@" >>"$f" 2>&1
  local rc=$?
  echo "(exit $rc)" >>"$f"
  # Cargo's "Git tree is dirty" notice is noise in the evidence.
  sed -i '/^warning: Git tree .* is dirty$/d' "$f"
  return $rc
}

if [[ $what == all || $what == checks ]]; then
  f=$OUT/checks-linux.txt
  header "$f" "fmt, clippy, workspace tests, cargo-deny (Linux, nix develop)"
  run "$f" nix develop -c cargo fmt --all -- --check
  run "$f" nix develop -c cargo clippy --workspace --all-targets -- -D warnings
  run "$f" nix develop -c cargo test --workspace
  run "$f" nix develop -c cargo deny check
fi

if [[ $what == all || $what == tests ]]; then
  f=$OUT/tests-linux.txt
  header "$f" "iwr-store and iwr-models tests with output (Linux)"
  run "$f" nix develop -c cargo test -p iwr-store -p iwr-models -- --nocapture --test-threads=1
fi

if [[ $what == all || $what == faults ]]; then
  f=$OUT/models-fault-injection.txt
  header "$f" "downloader fault injection against a local HTTP server"
  run "$f" nix develop -c cargo test -p iwr-models --test fault_injection -- --nocapture --test-threads=1
fi

if [[ $what == all || $what == licences ]]; then
  f=$OUT/models-licences.txt
  header "$f" "licence gate: the repo manifest passes, an NC fixture fails"
  run "$f" nix develop -c cargo run -q -p iwr-models -- check-licences
  run "$f" nix develop -c cargo run -q -p iwr-models -- --manifest crates/models/tests/fixtures/nc-default.toml check-licences
fi

if [[ $what == all || $what == live ]]; then
  rm -rf "$SCRATCH"; mkdir -p "$SCRATCH"
  f=$OUT/models-live-fetch.txt
  header "$f" "live: fetch PP-OCRv6 tiny det from huggingface.co, verify, resume against the CDN"
  run "$f" nix develop -c env IWR_MODELS_DIR="$SCRATCH/models" cargo run -q -p iwr-models -- fetch ppocrv6-tiny-det
  run "$f" nix develop -c env IWR_MODELS_DIR="$SCRATCH/models" cargo run -q -p iwr-models -- verify ppocrv6-tiny-det
  { echo; echo "# independent check with coreutils sha256sum, against models.toml"; } >>"$f"
  (cd "$SCRATCH/models/ppocrv6-tiny-det/2ba1506c0380b8f0b03dd142459aac66d4421f6c" &&
    sha256sum inference.onnx inference.yml && stat -c '%n %s bytes' inference.onnx inference.yml) >>"$f" 2>&1
  grep -A3 'id = "ppocrv6-tiny-det"' models.toml >/dev/null &&
    grep -E 'inference\.(onnx|yml).*1780590|inference\.yml", size = 883' models.toml | sed 's/^/models.toml: /' >>"$f"
  run "$f" nix develop -c env IWR_MODELS_DIR="$SCRATCH/models" cargo run -q -p iwr-models -- fetch ppocrv6-tiny-det
  run "$f" nix develop -c env IWR_LIVE_NET=1 cargo test -p iwr-models --test live_hf -- --ignored --nocapture
  rm -rf "$SCRATCH"

  f=$OUT/models-check-remote.txt
  header "$f" "live: models.toml against the Hugging Face API at every pinned revision"
  run "$f" nix develop -c cargo run -q -p iwr-models -- check-remote
fi

if [[ $what == all || $what == keyring ]]; then
  nix develop -c scripts/secrets/isolated-keyring.sh 171 "$OUT/keyring-isolated.txt" >/dev/null
  echo "keyring: exit $?"
fi

if [[ $what == all || $what == wine ]]; then
  f=$OUT/tests-windows-wine.txt
  header "$f" "iwr-store and iwr-models tests as Windows (x86_64-pc-windows-gnu) binaries under Wine"
  run "$f" nix develop .#windows -c cargo test --no-fail-fast --target x86_64-pc-windows-gnu -p iwr-store -p iwr-models
fi
echo "evidence in $OUT"
