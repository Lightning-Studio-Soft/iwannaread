#!/usr/bin/env bash
# Model-hash canary: resolve every pinned model file and check it is still
# what we pinned. Reads `models.toml` ([[model]] repo/revision/files) and
# TSV manifests (`repo<TAB>revision<TAB>file<TAB>size<TAB>sha256`, the format
# of `.cache/models/MANIFEST.tsv` and `scripts/canary/dev-models.tsv`).
#
#   scripts/canary/models.sh [--full] [--max-bytes N] [--endpoint URL] [--out FILE] FILE...
#
# Default (cheap, every run): one HEAD per file, redirects followed, against
# `<endpoint>/<repo>/resolve/<revision>/<file>`. Checks:
#   - the final answer is 200;
#   - the size: Hugging Face's `X-Linked-Size` (LFS files) or the final
#     `Content-Length` equals the pinned size;
#   - the hash, where Hugging Face states it for free: an LFS file's
#     `X-Linked-Etag` is its SHA-256 and must equal the pinned one.
#     Non-LFS files (configs, vocabularies) get their hash checked by --full.
# --full (weekly): also downloads every file up to --max-bytes (default
# 2 GiB; larger ones keep the HEAD checks) into a scratch directory and
# compares its SHA-256, then deletes it.
#
# No secrets, no tokens: public Hugging Face repositories only. Exit status 1
# when any check fails, 2 on usage errors. Report lines:
#   ok|FAIL <tab> repo <tab> revision <tab> file <tab> detail
set -euo pipefail

endpoint=https://huggingface.co
full=0
max_bytes=$((2 << 30))
out=
files=()
while [ $# -gt 0 ]; do
  case $1 in
    --full) full=1 ;;
    --max-bytes) max_bytes=$2; shift ;;
    --endpoint) endpoint=${2%/}; shift ;;
    --out) out=$2; shift ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) files+=("$1") ;;
  esac
  shift
done
[ ${#files[@]} -gt 0 ] || { echo "usage: $0 [--full] [--max-bytes N] [--endpoint URL] [--out FILE] FILE..." >&2; exit 2; }

# Every input as `repo rev path size sha256` lines.
entries() {
  local f
  for f in "${files[@]}"; do
    case $f in
      *.toml)
        awk '
          /^\[\[model\]\]/ { repo = ""; rev = "" }
          /^repo *=/ { match($0, /"[^"]*"/); repo = substr($0, RSTART + 1, RLENGTH - 2) }
          /^revision *=/ { match($0, /"[^"]*"/); rev = substr($0, RSTART + 1, RLENGTH - 2) }
          /\{ *path *=/ {
            p = $0; sub(/.*path *= *"/, "", p); sub(/".*/, "", p)
            s = $0; sub(/.*size *= */, "", s); sub(/[^0-9].*/, "", s)
            h = $0; sub(/.*sha256 *= *"/, "", h); sub(/".*/, "", h)
            print repo "\t" rev "\t" p "\t" s "\t" h
          }' "$f" ;;
      *) awk -F'\t' 'NF >= 5 && $1 !~ /^#/ { print $1 "\t" $2 "\t" $3 "\t" $4 "\t" $5 }' "$f" ;;
    esac
  done | sort -u
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/iwr-canary.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
report=$scratch/report.tsv
: > "$report"
fails=0
n=0
while IFS=$'\t' read -r repo rev path size sha; do
  n=$((n + 1))
  url="$endpoint/$repo/resolve/$rev/$path"
  say() { printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$repo" "$rev" "$path" "$2" | tee -a "$report"; }
  if ! headers=$(curl -sS -I -L --max-redirs 5 --retry 3 --retry-delay 2 --max-time 60 "$url" 2>&1); then
    say FAIL "HEAD failed: $(printf '%s' "$headers" | tail -1)"; fails=$((fails + 1)); continue
  fi
  headers=$(printf '%s' "$headers" | tr -d '\r')
  status=$(printf '%s\n' "$headers" | awk '/^HTTP\//{s=$2} END{print s}')
  linked_size=$(printf '%s\n' "$headers" | awk -F': *' 'tolower($1)=="x-linked-size"{v=$2} END{print v}')
  linked_etag=$(printf '%s\n' "$headers" | awk -F': *' 'tolower($1)=="x-linked-etag"{v=$2} END{print v}' | tr -d '"' | sed 's/^W\///')
  length=$(printf '%s\n' "$headers" | awk -F': *' 'tolower($1)=="content-length"{v=$2} END{print v}')
  got_size=${linked_size:-$length}
  problems=()
  [ "$status" = 200 ] || problems+=("status $status")
  [ "$got_size" = "$size" ] || problems+=("size $got_size, pinned $size")
  how="size"
  # A 64-hex X-Linked-Etag is an LFS SHA-256; a 40-hex one is a git blob SHA-1 (not comparable).
  if [ ${#linked_etag} -eq 64 ]; then
    if [ "$linked_etag" = "$sha" ]; then how="size+sha256(lfs)"; else problems+=("lfs sha256 $linked_etag, pinned $sha"); fi
  fi
  if [ "$full" = 1 ] && [ ${#problems[@]} -eq 0 ]; then
    if [ "$size" -le "$max_bytes" ]; then
      tmp=$scratch/blob
      if curl -sS -L --retry 3 --retry-delay 2 --max-time 3600 -o "$tmp" "$url"; then
        got=$(sha256sum "$tmp" | cut -d' ' -f1)
        if [ "$got" = "$sha" ]; then how="$how+sha256(download)"; else problems+=("downloaded sha256 $got, pinned $sha"); fi
      else
        problems+=("download failed")
      fi
      rm -f "$tmp"
    else
      how="$how (over --max-bytes, not downloaded)"
    fi
  fi
  if [ ${#problems[@]} -eq 0 ]; then say ok "$how"; else say FAIL "${problems[*]}"; fails=$((fails + 1)); fi
done < <(entries)

echo "# $n files, $fails failed ($(date -u +%FT%TZ), endpoint $endpoint, full=$full)" | tee -a "$report"
[ -z "$out" ] || cp "$report" "$out"
[ "$fails" -eq 0 ]
