#!/usr/bin/env bash
# Copy the working tree (tracked and new, unignored files) to ~/iwannaread-test
# on the Windows PC and run scripts/windows/cargo.ps1 there; the log comes back
# to .cache/windows/win-<step>.log. From the repo root:
#
#   IWR_WIN_HOST=user@host scripts/windows/sync.sh build
#   IWR_WIN_HOST=user@host scripts/windows/sync.sh test --workspace
#   IWR_WIN_HOST=user@host scripts/windows/sync.sh test -p iwr-store --test keyring_windows -- --ignored
#
# agent-notes/machines.md "Windows test machine" says what may run there.
set -uo pipefail
host=${IWR_WIN_HOST:?set IWR_WIN_HOST=user@host (agent-notes/machines.md "Windows test machine")}
step=${1:?usage: sync.sh build|test|run [cargo args]}
shift
repo=$(cd "$(dirname "$0")/../.." && pwd)
quiet() { grep -v 'post-quantum\|store now\|upgraded' >&2; }
# The PC is a desktop someone uses: refuse to build or test when it is short
# of memory (IWR_WIN_MIN_FREE_MB, default 8192). On 2026-12-04 a run started
# with 2.9 GB free because the number was printed but not checked.
min_mb=${IWR_WIN_MIN_FREE_MB:-8192}
free_mb=$(ssh -o BatchMode=yes "$host" 'powershell -NoProfile -Command "[int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory/1024)"' 2> >(quiet) | tr -dc '0-9')
if [ -z "$free_mb" ] || [ "$free_mb" -lt "$min_mb" ]; then
  echo "the Windows PC has ${free_mb:-unknown} MB free (< $min_mb): not starting; try later" >&2
  exit 75
fi
echo "Windows PC: $free_mb MB free"
ssh -o BatchMode=yes "$host" 'if not exist iwannaread-test mkdir iwannaread-test' 2> >(quiet) >/dev/null
# Replace the old tree, keeping only the build output and .cache: extracting over
# it left files another branch had added, and they broke the next build.
# PowerShell's code goes base64-encoded (UTF-16LE): cmd's quoting would eat its quotes.
# shellcheck disable=SC2016 # PowerShell's $ names, not the shell's
clean='$ErrorActionPreference = "Stop"; Get-ChildItem -Force -LiteralPath iwannaread-test | Where-Object { $_.Name -notin @("target", ".cache") } | Remove-Item -Recurse -Force'
ssh -o BatchMode=yes "$host" "powershell -NoProfile -NonInteractive -EncodedCommand $(printf '%s' "$clean" | iconv -t UTF-16LE | base64 -w0)" 2>/dev/null >/dev/null ||
  { echo "could not clear the old tree on the Windows PC" >&2; exit 1; }
git -C "$repo" ls-files -z -co --exclude-standard | tar -C "$repo" --null -T - -cf - |
  ssh -o BatchMode=yes "$host" 'tar -xf - -C iwannaread-test' 2> >(quiet)
ssh -o BatchMode=yes "$host" "powershell -NoProfile -ExecutionPolicy Bypass -File iwannaread-test\\scripts\\windows\\cargo.ps1 -step $step -rest \"$*\"" 2> >(quiet) | tr -d '\r'
rc=${PIPESTATUS[0]}
mkdir -p "$repo/.cache/windows"
scp -q "$host:iwannaread-test/.cache/win-$step.log" "$repo/.cache/windows/" 2> >(quiet)
echo "log: .cache/windows/win-$step.log"
exit "$rc"
