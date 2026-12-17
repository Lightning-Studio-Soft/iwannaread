#!/usr/bin/env bash
# Build the native test tools the packaging tests drive (the fake game, the
# input injector, the pipeline analyser, the model verifier, KWin screenshots)
# and copy them where the harness scripts look: target/{debug,release} and
# spikes/capture/portal-persist/target/release. Run inside `nix develop`.
#
# CARGO_TARGET_DIR may point elsewhere (a shared target dir); the copies make
# the harness's fixed paths work, and KWin matches fake-input grants by the
# executable's real path, so they must be copies, not symlinks.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tgt=${CARGO_TARGET_DIR:-$root/target}
cd "$root"
cargo build --release -p iwr-stimulus -p iwr-pipeline-report -p iwr-models
cargo build -p iwr-wl-input
mkdir -p target/release target/debug
if [ "$tgt" != "$root/target" ]; then
  cp -f "$tgt/release/iwr-stimulus" "$tgt/release/iwr-pipeline-report" "$tgt/release/iwr-models" target/release/
  cp -f "$tgt/debug/iwr-wl-input" target/debug/
fi
pp=spikes/capture/portal-persist
(cd "$pp" && CARGO_TARGET_DIR=$tgt/portal-persist cargo build --release --bin iwr-kwin-shot)
mkdir -p "$pp/target/release"
cp -f "$tgt/portal-persist/release/iwr-kwin-shot" "$pp/target/release/"
ls -l target/release/iwr-stimulus target/release/iwr-pipeline-report target/release/iwr-models \
  target/debug/iwr-wl-input "$pp/target/release/iwr-kwin-shot"
