#!/usr/bin/env bash
# L0: the unit tests under AddressSanitizer, with std rebuilt instrumented.
# Run inside `nix develop .#nightly`.
#
#   scripts/asan.sh [out=docs/verification/phase1/l0/asan.txt]
#
# Covers the pure crates and the one piece of product `unsafe` (iwr-capture's
# PipeWire buffer copy). The ONNX Runtime crates (vision, translate's OPUS-MT)
# are left out: their C++ libraries are not instrumented, so ASan would only
# report noise there. The fuzz targets (scripts/fuzz.sh) also run with ASan.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$root/docs/verification/phase1/l0/asan.txt}
mkdir -p "$(dirname "$out")"
cd "$root"
export RUSTFLAGS="-Zsanitizer=address"
export RUSTDOCFLAGS="-Zsanitizer=address"
export CARGO_TARGET_DIR=$root/target/asan
export ASAN_OPTIONS="detect_leaks=1:abort_on_error=1"
target=x86_64-unknown-linux-gnu
echo "# AddressSanitizer unit tests, $(date -Is), $(rustc --version)" >"$out"
fail=0
run() { # run <label> <cargo test args...>
  local label=$1; shift
  if cargo test -Zbuild-std --target "$target" "$@" >"$CARGO_TARGET_DIR.$label.log" 2>&1; then
    echo "$label: ok ($(grep -h 'test result' "$CARGO_TARGET_DIR.$label.log" \
      | awk '{p+=$4; f+=$6} END {print p " passed, " f " failed"}'))" | tee -a "$out"
  else
    echo "$label: FAILED (see $CARGO_TARGET_DIR.$label.log)" | tee -a "$out"
    grep -m3 -E "ERROR: AddressSanitizer|panicked|^error" "$CARGO_TARGET_DIR.$label.log" | tee -a "$out"
    fail=1
  fi
}
run core -p iwr-core
run surface -p iwr-surface --lib
run bus-control -p iwr-bus --lib
run store -p iwr-store --lib
run ui -p iwr-ui --lib
run capture-copy-buffer -p iwr-capture --lib copy_buffer
exit $fail
