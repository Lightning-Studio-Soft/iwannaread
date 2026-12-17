#!/usr/bin/env bash
# Applies the repository's merge settings and its two rulesets (ruleset-main.json, ruleset-tags.json).
#   scripts/github/apply-rules.sh <owner/repo>
# Run it once, right after the repository goes public (docs/phase2/packaging.md "Release steps"). It needs
# an admin's `gh` login. GitHub refuses rulesets and merge queues on a private repository under the Free
# plan, so it only works on the public repo.
#
# What it sets:
#   - merges: squash only (title = the PR title, message = the PR body), branches deleted on merge;
#   - main: a pull request is required (squash only), no force push, no deletion, a merge queue
#     (an approved PR is added to the queue instead of merged directly); repository admins can bypass
#     only through a pull request;
#   - tags v*: no deletion, no moving.
# The required status check is `ci`, the gate job of .github/workflows/ci.yml (docs/phase2/ci.md): green when every
# job under it passed or was skipped on purpose, and it reports on merge_group too, so the merge queue can use it.
# It waits until CI can run: the jobs don't start yet (the organisation's Actions billing needs fixing by an org
# admin), and a required check that never reports would block every merge. So this script leaves the
# `required_status_checks` rule of ruleset-main.json out unless you run it with REQUIRE_CI=1, once a `ci` run has
# reported on a pull request:   REQUIRE_CI=1 scripts/github/apply-rules.sh <owner/repo>
# Running it again updates the rulesets by name instead of adding copies.
set -euo pipefail
repo="${1:?usage: apply-rules.sh <owner/repo>}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

gh api -X PATCH "repos/$repo" \
  -F allow_squash_merge=true -F allow_merge_commit=false -F allow_rebase_merge=false \
  -f squash_merge_commit_title=PR_TITLE -f squash_merge_commit_message=PR_BODY \
  -F delete_branch_on_merge=true -F allow_update_branch=true >/dev/null
echo "merge settings applied to $repo"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
for file in ruleset-main.json ruleset-tags.json; do
  name="$(grep -m1 '"name"' "$here/$file" | sed 's/.*: *"\(.*\)".*/\1/')"
  # Until CI can run, apply the ruleset without its required check (see above).
  if [ "${REQUIRE_CI:-0}" = 1 ]; then
    cp "$here/$file" "$tmp"
  else
    jq '.rules |= map(select(.type != "required_status_checks"))' "$here/$file" > "$tmp"
  fi
  id="$(gh api "repos/$repo/rulesets" --jq ".[] | select(.name == \"$name\") | .id")"
  if [ -n "$id" ]; then
    gh api -X PUT "repos/$repo/rulesets/$id" --input "$tmp" >/dev/null
    echo "ruleset '$name' updated ($id)"
  else
    gh api -X POST "repos/$repo/rulesets" --input "$tmp" >/dev/null
    echo "ruleset '$name' created"
  fi
done
