#!/usr/bin/env bash
# Makes the public repository: one commit, no earlier history, of a reviewed
# tree (a folder, not a git ref: the public tree differs from the private
# history), then checks it with privacy_check.sh. Nothing is pushed.
#
#   PUBLIC_AUTHOR='Name <id+login@users.noreply.github.com>' \
#   PRIVACY_DENYLIST=<denylist> scripts/publish/publish_fresh.sh <tree> <empty out dir>
#
# Env: PUBLIC_AUTHOR (required), COMMIT_MESSAGE (default "Initial open-source
# release"), PRIVACY_DENYLIST / ALLOW_NO_DENYLIST (forwarded).
set -euo pipefail
die() { echo "publish-fresh: $*" >&2; exit 2; }
for c in git rsync; do command -v "$c" >/dev/null || die "missing $c"; done
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
src=$(cd "${1:?usage: publish_fresh.sh <tree> <empty out dir>}" && pwd)
out=${2:?usage: publish_fresh.sh <tree> <empty out dir>}
mkdir -p "$out"; out=$(cd "$out" && pwd)
case "$out" in /tmp | /tmp/*) die "use a folder on disk, not /tmp (small shared tmpfs)";; esac
[[ -z "$(ls -A "$out")" ]] || die "$out is not empty"
author="${PUBLIC_AUTHOR:?set PUBLIC_AUTHOR to Name <email>}"
name=${author% <*}; email=${author#*<}; email=${email%>}
msg=${COMMIT_MESSAGE:-Initial open-source release}

"$here/privacy_check.sh" --dir "$src"
rsync -a --exclude=/.git --exclude=/target --exclude=/.cache "$src"/ "$out"/
git -C "$out" init -q -b main
git -C "$out" config user.name "$name"
git -C "$out" config user.email "$email"
git -C "$out" add -A
GIT_AUTHOR_NAME="$name" GIT_AUTHOR_EMAIL="$email" GIT_COMMITTER_NAME="$name" GIT_COMMITTER_EMAIL="$email" \
  git -C "$out" commit -q -F - <<<"$msg"
# What git committed (honours .gitignore), checked again.
(cd "$out" && "$here/privacy_check.sh" --all)
echo "publish-fresh: $(git -C "$out" rev-list --count HEAD) commit, $(git -C "$out" ls-files | wc -l) files, by $(git -C "$out" log -1 --format='%an <%ae>')"
echo "publish-fresh: ready in $out (nothing was pushed)"
