#!/usr/bin/env bash
# packaging/flatpak/cargo-sources.json must list every crates.io package in
# Cargo.lock: flatpak-builder builds offline, so a crate missing there fails
# the Flatpak build ("no matching package named `criterion` found", found by
# the release QA on 2026-12-04, docs/phase2/release-qa.md). Git dependencies
# are checked by their repository URL.
#
#   nix develop -c scripts/packaging/flatpak-sources-check.sh
#
# Fix a failure by regenerating the file (agent-notes/packaging.md
# "Flatpak builds").
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
lock=$root/Cargo.lock
src=$root/packaging/flatpak/cargo-sources.json
have=$(jq -r '.[] | .dest // empty' "$src" | sed -n 's|^cargo/vendor/||p' | sort -u)
missing=0
# crates.io packages: name-version must be vendored.
while read -r nv; do
  grep -qxF "$nv" <<<"$have" || { echo "missing from cargo-sources.json: $nv"; missing=1; }
done < <(awk '/^\[\[package\]\]/ {n=""; v=""; s=""} /^name = / {n=$3} /^version = / {v=$3}
  /^source = "registry\+/ {gsub(/"/, "", n); gsub(/"/, "", v); print n "-" v}' "$lock" | sort -u)
# Git packages: every repository must be fetched.
urls=$(jq -r '.[] | select(.type == "git") | .url | sub("\\.git$"; "")' "$src" | sort -u)
while read -r url; do
  grep -qxF "$url" <<<"$urls" || { echo "git repository missing from cargo-sources.json: $url"; missing=1; }
done < <(sed -n 's|^source = "git+\([^?#]*\).*|\1|p' "$lock" | sed 's|\.git$||' | sort -u)
if [ "$missing" = 1 ]; then
  echo "cargo-sources.json is stale: regenerate it (agent-notes/packaging.md \"Flatpak builds\")" >&2
  exit 1
fi
echo "cargo-sources.json covers Cargo.lock"
