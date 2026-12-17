#!/usr/bin/env bash
# Download files of a Hugging Face repository pinned to its current commit, check each
# SHA-256 against the LFS oid the API reports, and record one line per file in
# .cache/models/MANIFEST.tsv (repo, revision, file, size, sha256).
#
# Usage (repo root): spikes/ttft/scripts/hf-fetch.sh OWNER/REPO FILE...
# Files go to .cache/models/OWNER__REPO/. Plain files (README.md, LICENSE) have no LFS
# oid: their hash is computed after download. Set REV=<full commit> to pin one.
# Remove a loser: spikes/ttft/scripts/hf-fetch.sh --remove OWNER/REPO FILE... (deletes the
# file and appends a "removed DATE" column to its MANIFEST line).
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
models=.cache/models
manifest=$models/MANIFEST.tsv
if [ "${1:-}" = "--remove" ]; then
  shift; repo=$1; shift
  for f in "$@"; do
    rm -f "$models/${repo//\//__}/$f"
    awk -F'\t' -v OFS='\t' -v r="$repo" -v f="$f" -v d="$(date +%F)" \
      '$1==r && $3==f && NF==5 { $6="removed " d } { print }' "$manifest" > "$manifest.tmp" && mv "$manifest.tmp" "$manifest"
  done
  exit 0
fi
repo=$1; shift
dir=$models/${repo//\//__}
mkdir -p "$dir"
info=$(curl -sf "https://huggingface.co/api/models/$repo${REV:+/revision/$REV}?blobs=true")
rev=$(jq -r .sha <<<"$info")
for f in "$@"; do
  oid=$(jq -r --arg f "$f" '.siblings[] | select(.rfilename==$f) | .lfs.sha256 // empty' <<<"$info")
  curl -sfL -C - --retry 5 -o "$dir/$f.part" "https://huggingface.co/$repo/resolve/$rev/$f" || {
    # -C - on a finished .part answers 416: treat a complete file as done
    [ -s "$dir/$f.part" ] || { echo "download of $f failed" >&2; exit 1; }
  }
  sum=$(sha256sum "$dir/$f.part" | cut -d' ' -f1)
  if [ -n "$oid" ] && [ "$sum" != "$oid" ]; then echo "SHA-256 mismatch for $f: $sum vs LFS $oid" >&2; exit 1; fi
  mv "$dir/$f.part" "$dir/$f"
  size=$(stat -c %s "$dir/$f")
  printf '%s\t%s\t%s\t%s\t%s\n' "$repo" "$rev" "$f" "$size" "$sum" >> "$manifest"
  echo "ok $repo@$rev $f $size $sum${oid:+ (LFS oid matches)}"
done
