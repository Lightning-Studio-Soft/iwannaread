#!/usr/bin/env bash
# Sets a release's date everywhere it is written, as the tagging step
# (docs/phase2/packaging.md "Release steps"):
#
#   scripts/packaging/release-date.sh 0.1.0 2026-12-20
#   scripts/packaging/release-date.sh --check 0.1.0    # every date set and the same?
#
# - packaging/com.lightningstudiosoft.iwannaread.metainfo.xml: the <release>'s
#   date (AppStream needs one, so it holds a stand-in until then, marked
#   RELEASE_DATE);
# - CHANGELOG.md: "## VERSION (RELEASE_DATE)" becomes "## VERSION (DATE)";
# - packaging/deb/changelog: the trailer's date (RFC 5322, at 12:00 UTC).
# It removes the RELEASE_DATE marker from the metainfo, so --check fails
# while it is there.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
meta=$root/packaging/com.lightningstudiosoft.iwannaread.metainfo.xml
log=$root/CHANGELOG.md
deb=$root/packaging/deb/changelog

if [ "${1:-}" = --check ]; then
  v=${2:?version}
  ok=1
  grep -q 'RELEASE_DATE' "$meta" && { echo "metainfo: the date is still the stand-in (RELEASE_DATE)"; ok=0; }
  grep -q "^## $v (RELEASE_DATE)" "$log" && { echo "CHANGELOG.md: $v has no date"; ok=0; }
  m=$(sed -n "s/.*<release version=\"$v\" date=\"\([0-9-]*\)\".*/\1/p" "$meta")
  c=$(sed -n "s/^## $v (\([0-9-]*\))$/\1/p" "$log")
  [ -n "$m" ] && [ "$m" = "$c" ] || { echo "dates differ: metainfo '$m', CHANGELOG.md '$c'"; ok=0; }
  [ "$ok" = 1 ] && echo "$v: $m everywhere"
  [ "$ok" = 1 ]
  exit
fi

v=${1:?version}
d=${2:?date YYYY-MM-DD}
[[ $d =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "date must be YYYY-MM-DD" >&2; exit 2; }
rfc=$(date -u -d "$d 12:00" '+%a, %d %b %Y %H:%M:%S +0000')

grep -q "<release version=\"$v\"" "$meta" || { echo "metainfo has no <release version=\"$v\">" >&2; exit 1; }
# The date, then the marker comment (the comment's lines start with
# "<!-- RELEASE_DATE" and end at the first "-->"; a range alone would run to the
# end of the file when that is on the same line).
sed -i -e "s/<release version=\"$v\" date=\"[0-9-]*\"/<release version=\"$v\" date=\"$d\"/" \
  -e '/<!-- RELEASE_DATE.*-->/d' -e '/<!-- RELEASE_DATE/,/-->/d' "$meta"
sed -i "s/^## $v (RELEASE_DATE)$/## $v ($d)/" "$log"
sed -i -E "0,/^ -- (.*)  .*\$/s// -- \\1  $rfc/" "$deb"
echo "set $v to $d:"
git -C "$root" diff --stat -- "$meta" "$log" "$deb"
