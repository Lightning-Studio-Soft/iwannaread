#!/usr/bin/env bash
# Native macOS cargo runs, on the Mac (agent-notes/machines.md "Mac test machine").
# scripts/mac/sync.sh copies the committed tree to ~/iwannaread-phase0/current
# and starts this there, detached:
#
#   bash scripts/mac/cargo.sh build              every workspace target
#   bash scripts/mac/cargo.sh test [ARGS]        cargo test --no-fail-fast ARGS (models required)
#   bash scripts/mac/cargo.sh run ARGS           cargo ARGS
#
# Output goes to .cache/mac-<step>.log, ending "exit N". Nothing here opens a
# window or captures the screen: the Mac is a person's desktop, and its visual
# checks are the headless iced_test renders. Cargo runs at low priority with 6
# jobs and 4 test threads (10 jobs pushed the load to 190 and the Mac stopped
# answering), with `caffeinate -i -w` holding the Mac awake while it runs. ONNX Runtime
# comes from Microsoft's NuGet package, 1.27.1 as in the dev shell (osx-arm64
# dylib), checked against the same sha256 as on Windows. Its install name is
# @rpath/libonnxruntime.1.dylib, so that name is linked to the file. cargo is
# started straight from this script: macOS strips DYLD_* whenever a system
# binary (caffeinate, nice, env) is launched, so it must not sit in between.
set -uo pipefail
step=${1:-build}
shift || true
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
export PATH=$HOME/.cargo/bin:$PATH
mkdir -p .cache
log=.cache/mac-$step.log
: >"$log"
ort=$repo/.cache/ort
lib=$ort/pkg/runtimes/osx-arm64/native
if [ ! -f "$lib/libonnxruntime.dylib" ]; then
  mkdir -p "$ort/pkg"
  pkg=$ort/microsoft.ml.onnxruntime.1.27.1.nupkg
  curl -sSL -o "$pkg" https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.27.1/microsoft.ml.onnxruntime.1.27.1.nupkg
  sha=$(shasum -a 256 "$pkg" | cut -d' ' -f1)
  if [ "$sha" != 9359e46eba4482ded00e678c98f22b68f51bb411d7934f5516d64050edfa3383 ]; then
    echo "ONNX Runtime package sha256 mismatch: $sha" >>"$log"
    echo "exit 1" >>"$log"
    exit 1
  fi
  (cd "$ort/pkg" && unzip -q -o "$pkg")
fi
export ORT_LIB_LOCATION=$lib ORT_PREFER_DYNAMIC_LINK=1
ln -sf libonnxruntime.dylib "$lib/libonnxruntime.1.dylib"
export DYLD_LIBRARY_PATH=$lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}
export IWR_FONT_REGULAR=$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Regular.ttc
export IWR_FONT_BOLD=$HOME/iwannaread-phase0/.fonts/NotoSansCJK-Bold.ttc
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} RUST_TEST_THREADS=${RUST_TEST_THREADS:-4}
renice -n 10 -p $$ >/dev/null
caffeinate -i -w $$ &
run() { cargo "$@"; }
case $step in
build) run build --workspace --all-targets --keep-going >>"$log" 2>&1 ;;
test) IWR_REQUIRE_MODELS=1 run test --no-fail-fast "$@" >>"$log" 2>&1 ;;
*) run "$@" >>"$log" 2>&1 ;;
esac
rc=$?
echo "exit $rc" >>"$log"
echo "exit $rc"
