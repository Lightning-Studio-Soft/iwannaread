#!/usr/bin/env bash
# THIRD-PARTY-NOTICES: every third-party licence the packages must carry.
#
#   nix develop -c scripts/notices.sh           # regenerate THIRD-PARTY-NOTICES
#   nix develop -c scripts/notices.sh --check   # fail if it is out of date (CI)
#
# Parts: packaging/notices/header.txt (ONNX Runtime) and llama-cpp.txt (llama.cpp), the models from
# models.toml, packaging/notices/fonts.txt (Noto Sans CJK, OFL-1.1), and the
# Rust crates of the `iwannaread` binary from Cargo.lock through cargo-about
# (packaging/notices/about.toml, about.hbs). The binary embeds the file
# (`iwannaread --credits`, crates/app/src/about.rs) and every package installs
# it (docs/phase2/packaging.md "Third-party notices").
#
# Regenerate after any Cargo.lock, models.toml or packaging/notices change.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out="$root/THIRD-PARTY-NOTICES"
check=0
[ "${1:-}" = --check ] && check=1

tmp=$(mktemp -d "${TMPDIR:-/tmp}/iwr-notices.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

models() {
  cat <<'EOF'
================================================================================
PART 2. MODELS
================================================================================

No model is in any package. On first use, `iwannaread run` downloads the
PP-OCRv6 detector and recogniser and OPUS-MT ja-en from Hugging Face at the
pinned revisions below and checks every file's SHA-256 (models.toml);
`iwannaread download-models --all` fetches every model marked "default" below.
The app never downloads the optional ones. Each model is under the licence its
publisher gives; the Apache-2.0 text is in Part 4.

OPUS-MT, Helsinki-NLP (Tiedemann and Thottingal, 2020): the OPUS-MT project
releases its models under CC-BY-4.0, and Helsinki-NLP/opus-mt-ja-en says
Apache-2.0.

EOF
  # One block per [[model]]: id, repo, revision, licence, default download.
  awk '
    function flush() {
      if (id != "") {
        printf "- %s (%s)\n    https://huggingface.co/%s, revision %s\n    Licence: %s\n", \
          id, (dl == "true" ? "default" : "optional"), repo, rev, lic
      }
      id = repo = rev = lic = dl = ""
    }
    /^\[\[model\]\]/ { flush(); inmodel = 1; next }
    /^\[/ { flush(); inmodel = 0; next }
    inmodel && /^(id|repo|revision|license|default_download) *=/ {
      key = $1; val = $0
      sub(/^[^=]*= */, "", val); gsub(/"/, "", val)
      if (key == "id") id = val
      else if (key == "repo") repo = val
      else if (key == "revision") rev = val
      else if (key == "license") lic = val
      else if (key == "default_download") dl = val
    }
    END { flush() }
  ' "$root/models.toml"
  echo
}

{
  cat "$root/packaging/notices/header.txt"
  echo
  cat "$root/packaging/notices/llama-cpp.txt"
  echo
  models
  cat "$root/packaging/notices/fonts.txt"
  echo
} >"$tmp/notices"

# --locked: the list must come from Cargo.lock as committed (crates are
# downloaded when missing, as on a fresh CI runner).
(cd "$root" && cargo about generate --locked \
  -c packaging/notices/about.toml \
  -m crates/app/Cargo.toml \
  packaging/notices/about.hbs) >>"$tmp/notices" 2>"$tmp/about.log" || {
  cat "$tmp/about.log" >&2
  exit 1
}

if [ "$check" = 1 ]; then
  if ! diff -q "$out" "$tmp/notices" >/dev/null; then
    diff -u "$out" "$tmp/notices" | head -40 >&2
    echo "THIRD-PARTY-NOTICES is out of date: run nix develop -c scripts/notices.sh" >&2
    exit 1
  fi
  echo "THIRD-PARTY-NOTICES is current"
else
  cp "$tmp/notices" "$out"
  echo "wrote $out ($(wc -c <"$out") bytes)"
fi
