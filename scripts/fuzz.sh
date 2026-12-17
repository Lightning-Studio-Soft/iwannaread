#!/usr/bin/env bash
# L0 fuzzing: every cargo-fuzz target in fuzz/ for a time budget, with
# AddressSanitizer (cargo-fuzz's default). Run inside `nix develop .#nightly`.
#
#   scripts/fuzz.sh [seconds-per-target=90] [out=docs/verification/phase1/l0/fuzz.txt]
#
# Seeds (fuzz/seeds/<target>) and every input that ever crashed
# (fuzz/regressions/<target>) start each run; the growing corpus lives in
# fuzz/target/corpus. A new crash is copied to fuzz/regressions/ and fails the run.
set -uo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
budget=${1:-90}
out=${2:-$root/docs/verification/phase1/l0/fuzz.txt}
cd "$root/fuzz"
mkdir -p "$(dirname "$out")"
echo "# cargo fuzz, ${budget}s per target, ASan on, $(date -Is), $(rustc --version), load $(cut -d' ' -f1-3 /proc/loadavg)" >"$out"
fail=0
for t in $(cargo fuzz list); do
  corpus=target/corpus/$t
  mkdir -p "$corpus" "seeds/$t" "regressions/$t"
  # Every past crash must still pass.
  for r in regressions/"$t"/*; do
    [ -f "$r" ] || continue
    if ! cargo fuzz run "$t" -O "$r" >"target/$t-regression.log" 2>&1; then
      echo "$t: REGRESSION $(basename "$r") crashes again" | tee -a "$out"; fail=1
    fi
  done
  log=target/$t.log
  cargo fuzz run "$t" -O "$corpus" "seeds/$t" "regressions/$t" -- \
    -max_total_time="$budget" -rss_limit_mb=4096 -print_final_stats=1 >"$log" 2>&1
  rc=$?
  runs=$(grep -m1 "stat::number_of_executed_units" "$log" | awk '{print $2}')
  cov=$(grep -E "^#[0-9]+" "$log" | tail -1 | grep -o "cov: [0-9]*")
  crashes=$(ls artifacts/"$t" 2>/dev/null)
  if [ -n "$crashes" ]; then
    cp artifacts/"$t"/* "regressions/$t/"; fail=1
  fi
  echo "$t: exit $rc, ${runs:-?} runs, ${cov:-cov ?}, new crashes: ${crashes:-none}" | tee -a "$out"
done
exit $fail
