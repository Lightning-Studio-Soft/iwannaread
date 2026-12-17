#!/usr/bin/env bash
# A/B: base (167c38a2) and new, alternating, novel-area and novel-default, taskset -c 0-3.
# Usage: ab.sh <rounds> <outroot> [parts...]
cd /home/user/dev/iwannaread-wt/followups
rounds=$1; root=$2; shift 2
parts=("$@"); [ ${#parts[@]} -eq 0 ] && parts=(novel-area novel-default)
export TMPDIR=$PWD/.cache/tmp IWR_E2E_WRAP="taskset -c 0-3"
mkdir -p "$root"
for r in $(seq "$rounds"); do
  for part in "${parts[@]}"; do
    for v in base new; do
      out=$root/$v$r; mkdir -p "$out"
      if [ "$v" = base ]; then prof=../.cache/base-bin; else prof=../.cache/new-bin; fi
      echo "$(date +%T) $v$r $part load $(cut -d' ' -f1-3 /proc/loadavg)" | tee -a "$root/runs.txt"
      IWR_E2E_PROFILE=$prof nix develop -c scripts/e2e/minigames.sh "$part" 305 "$out" > "$out/$part.out" 2>&1
      echo "  rc=$? $(grep -h 'lines read' "$out/$part.out" | tail -1)" | tee -a "$root/runs.txt"
      echo "  end load $(cut -d' ' -f1-3 /proc/loadavg)" >> "$root/runs.txt"
    done
  done
done
echo DONE >> "$root/runs.txt"
