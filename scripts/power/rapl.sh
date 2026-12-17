#!/usr/bin/env bash
# Package energy (RAPL) per translated line and at idle, to run by hand:
# reading the counter needs root on this machine (docs/phase2/quality.md
# "Power"): /sys/class/powercap/intel-rapl:0/energy_uj is mode 0400 root
# (AMD and Intel alike since CVE-2020-8694), and perf's power/energy-pkg/ is
# a CPU-wide event, which perf_event_paranoid=2 refuses without CAP_PERFMON.
# The script reads the counter through `sudo cat` (one password prompt) and
# changes nothing on the system.
#
#   scripts/power/rapl.sh idle SECONDS               # machine baseline: average W
#   scripts/power/rapl.sh around OUT -- COMMAND...   # energy while COMMAND runs
#   scripts/power/rapl.sh lines OUT DISPLAY          # the novel through `iwannaread run` (scripts/e2e/latency.sh): J per translated line
#   scripts/power/rapl.sh app-idle OUT DISPLAY SECONDS   # `iwannaread run` on a still game: W above the baseline
#
# Run on a quiet machine (the counter is the whole package: every other
# process's energy is in it). Each mode prints and appends a JSON line to
# OUT/power.jsonl with the load average. IWR_RAPL_FILE overrides the counter
# file (tests); IWR_RAPL_SUDO=0 reads it without sudo.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
file=${IWR_RAPL_FILE:-/sys/class/powercap/intel-rapl:0/energy_uj}
max_file=$(dirname "$file")/max_energy_range_uj
read_uj() {
  if [ "${IWR_RAPL_SUDO:-1}" = 1 ] && [ ! -r "$file" ]; then sudo cat "$file"; else cat "$file"; fi
}
max_uj() {
  if [ -r "$max_file" ]; then cat "$max_file"
  elif [ "${IWR_RAPL_SUDO:-1}" = 1 ] && [ -e "$max_file" ]; then sudo cat "$max_file"
  else echo 0; fi
}
now_ns() { date +%s%N; }
# measure LABEL COMMAND...: run COMMAND between two counter reads; sets J, S, W.
measure() {
  local label=$1; shift
  local e0 t0 e1 t1 wrap la0
  wrap=$(max_uj); la0=$(cut -d' ' -f1-3 /proc/loadavg)
  e0=$(read_uj); t0=$(now_ns)
  "$@" || echo "command exit $?" >&2
  e1=$(read_uj); t1=$(now_ns)
  # The counter wraps at max_energy_range_uj.
  if [ "$e1" -lt "$e0" ] && [ "$wrap" -gt 0 ]; then e1=$((e1 + wrap)); fi
  J=$(awk -v a="$e0" -v b="$e1" 'BEGIN { printf "%.3f", (b - a) / 1e6 }')
  S=$(awk -v a="$t0" -v b="$t1" 'BEGIN { printf "%.3f", (b - a) / 1e9 }')
  W=$(awk -v j="$J" -v s="$S" 'BEGIN { printf "%.3f", (s > 0 ? j / s : 0) }')
  LINE=$(printf '{"mode":"%s","joules":%s,"seconds":%s,"watts":%s,"loadavg_before":"%s","loadavg_after":"%s","date":"%s"}' \
    "$label" "$J" "$S" "$W" "$la0" "$(cut -d' ' -f1-3 /proc/loadavg)" "$(date -Iseconds)")
}
mode=${1:?idle, around, lines or app-idle}; shift
case $mode in
  idle)
    secs=${1:?seconds}
    measure idle sleep "$secs"
    echo "$LINE" ;;
  around)
    out=${1:?out dir}; shift; [ "${1:-}" = -- ] && shift
    mkdir -p "$out"
    measure around "$@"
    echo "$LINE" | tee -a "$out/power.jsonl" ;;
  lines)
    out=${1:?out dir}; disp=${2:?display}
    mkdir -p "$out"
    measure lines bash "$root/scripts/e2e/latency.sh" "$disp" "$out" novel-subtitle
    # Lines translated: the pipeline log's `translation` events (subtitle mode, one per line).
    n=$(grep -c '"event":"translation"' "$out"/novel-subtitle-pipeline.jsonl 2>/dev/null || true)
    per=$(awk -v j="$J" -v n="$n" 'BEGIN { printf "%.3f", (n > 0 ? j / n : 0) }')
    echo "${LINE%\}},\"lines\":$n,\"joules_per_line_gross\":$per}" | tee -a "$out/power.jsonl"
    echo "Net per line: (joules - baseline_watts * seconds) / lines, with the baseline from 'idle'." ;;
  app-idle)
    out=${1:?out dir}; disp=${2:?display}; secs=${3:?seconds}
    mkdir -p "$out"
    # The novel held on its first screen (IWR_E2E_HOLD_MS) well past the
    # window: after 40 s of start-up and the first read, the app captures and
    # gates frames with nothing new to read while SECONDS are measured.
    IWR_E2E_HOLD_MS=$(( (secs + 60) * 1000 )) bash "$root/scripts/e2e/latency.sh" "$disp" "$out" novel-subtitle >"$out/app-idle-run.log" 2>&1 &
    run=$!
    sleep 40
    measure app-idle sleep "$secs"
    echo "$LINE" | tee -a "$out/power.jsonl"
    wait "$run" || true ;;
  *) echo "unknown mode $mode" >&2; exit 2 ;;
esac
