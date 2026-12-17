#!/usr/bin/env bash
# Blocks private data from entering the public repo. By hand or as a
# pre-commit hook:
#   scripts/publish/privacy_check.sh            the staged files
#   scripts/publish/privacy_check.sh --all      every file git would commit
#   scripts/publish/privacy_check.sh --dir D    every file under D (no git needed)
#
# What it refuses:
#   - private-by-nature paths: .env files, keys, databases, captures
#     (*.mkv, *.raw, *.yuv), .cache/, private/ and secrets/ folders
#   - any line of the denylist found in a text file, or in an image's or
#     video's metadata (exiftool, when installed). The denylist is gitignored:
#     PRIVACY_DENYLIST, default .privacy-denylist at the repo root; one
#     Perl regex per line, matched without case; lines starting with # are
#     comments. Keep in it names, handles, home folders, hosts, addresses.
#   - API keys and private keys (Anthropic, OpenRouter, OpenAI, DeepL,
#     Hugging Face, GitHub, AWS, PEM)
#   - videos outside docs/media
#
# Allowed on purpose: the app's old Flatpak id in the code and metadata
# that move existing installs' data (docs/decisions/0005), and the
# maintainer's handle in .github/CODEOWNERS.
set -euo pipefail
mode=${1:-}
abs() { [[ -n "$1" && -e "$1" ]] && realpath "$1" || echo "$1"; }
denylist=$(abs "${PRIVACY_DENYLIST:-}")

if [[ "$mode" == "--dir" ]]; then
  cd "${2:?--dir needs a directory}"
  mapfile -t files < <(find . -path ./.git -prune -o -type f -print | sed 's#^\./##' | sort)
else
  cd "$(git rev-parse --show-toplevel)"
  if [[ "$mode" == "--all" ]]; then
    mapfile -t files < <(git ls-files --cached --others --exclude-standard)
  else
    mapfile -t files < <(git diff --cached --name-only --diff-filter=ACMR)
  fi
fi
denylist=${denylist:-.privacy-denylist}
if [[ ! -f "$denylist" && "$mode" != "--dir" ]]; then
  main=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
  [[ -f "$main/.privacy-denylist" ]] && denylist=$main/.privacy-denylist
fi
[[ ${#files[@]} -eq 0 ]] && exit 0
if [[ ! -f "$denylist" ]]; then
  [[ "${ALLOW_NO_DENYLIST:-}" == 1 ]] || { echo "privacy check: no denylist ($denylist); set PRIVACY_DENYLIST or ALLOW_NO_DENYLIST=1" >&2; exit 2; }
  echo "privacy check: WARNING: no denylist, checking keys and paths only" >&2
fi

fail=0
complain() { echo "privacy check: $*" >&2; fail=1; }
pattern=""
if [[ -f "$denylist" ]]; then
  pattern=$(grep -v -e '^#' -e '^[[:space:]]*$' "$denylist" | paste -sd'|' -)
fi
# Strings allowed in exactly these files (removed before the denylist match).
allowed_in() {
  case "$1" in
    crates/app/src/id_move.rs|scripts/vm/fedora/id-move.sh|packaging/*.metainfo.xml|packaging/*.desktop|packaging/flathub/*)
      sed -E 's/io\.github\.[Ee]ricky14\.iwannaread//g' "$1";;
    .github/CODEOWNERS|scripts/publish/privacy_check.sh) sed -E 's/@Ericky14\b//g' "$1";;
    *) cat "$1";;
  esac
}
has_exif=0; command -v exiftool >/dev/null && has_exif=1

for f in "${files[@]}"; do
  [[ -f "$f" ]] || continue
  case "$f" in
    scripts/secrets/*.sh) ;;  # the scratch-keyring test harness, not a secret
    .env|*/.env|*.env|.env.*|*.pem|*.key|*.p12|*.pk8|*.db|*.sqlite|*.mkv|*.raw|*.yuv|.cache/*|*/private/*|private/*|*/secrets/*|secrets/*)
      complain "$f is private by nature (env, keys, databases, raw captures, .cache, private/)"; continue;;
  esac
  case "${f,,}" in
    *.mp4|*.webm|*.mov) [[ "$f" == docs/media/* ]] || complain "$f: videos belong only in docs/media";;
  esac
  if grep -Iq . "$f" 2>/dev/null; then
    if [[ -n "$pattern" ]] && grep -qPi -- "$pattern" <(allowed_in "$f"); then
      complain "$f contains a denylisted value (not shown; grep it with the denylist)"
    fi
    case "$f" in
      third_party/*/tests/*|third_party/*/test/*) ;;
      *)
        if grep -qzE -- '-----BEGIN ((EC|RSA|OPENSSH|DSA|ENCRYPTED) )?PRIVATE KEY-----[A-Za-z0-9+/=[:space:]\\n]{40,}' "$f" \
           || grep -qE 'AKIA[0-9A-Z]{16}|sk-ant-[A-Za-z0-9_-]{20,}|sk-or-v1-[0-9a-f]{32,}|sk-(proj-)?[A-Za-z0-9]{32,}|hf_[A-Za-z0-9]{30,}|gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{40,}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}:fx' "$f"; then
          complain "$f looks like it contains a key or credential"
        fi;;
    esac
  elif [[ $has_exif == 1 && -n "$pattern" ]]; then
    case "${f,,}" in
      *.png|*.jpg|*.jpeg|*.webp|*.gif|*.mp4|*.webm|*.svg|*.pdf)
        if grep -qPi -- "$pattern" <(exiftool -q -a -G1 -s -x 'System:all' "$f" 2>/dev/null); then
          complain "$f: its metadata contains a denylisted value"
        fi;;
    esac
  fi
done

if [[ $fail -ne 0 ]]; then
  echo "privacy check failed: fix the files above." >&2
  exit 1
fi
echo "privacy check: ${#files[@]} file(s) OK"
