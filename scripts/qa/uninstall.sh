#!/usr/bin/env bash
# Release QA, install and uninstall (docs/phase2/release-qa.md), for the two
# packages this machine can install without a VM:
# - the Flatpak bundle: `flatpak install --user` into a scratch installation,
#   a first run creates its data, `flatpak uninstall --user` removes the app
#   and keeps ~/.var/app/<id> (Flatpak's rule), `--delete-data` removes it;
# - the Nix package: `nix profile install` into a scratch profile puts the
#   binary, the desktop file and the icon in it; `nix profile remove` takes
#   them out, and the user's data (~/.config/iwannaread,
#   ~/.local/share/iwannaread) is left as docs/guide/uninstall.md says.
# Ends by reinstalling the bundle (scripts/packaging/flatpak.sh install), so
# the matrix can run again.
#
#   nix develop .#flatpak -c scripts/qa/uninstall.sh <out-dir>
set -uo pipefail
outdir=${1:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
mkdir -p "$outdir"; out=$(cd "$outdir" && pwd)
p=uninstall
rm -f "$out/$p"-*
appid=com.lightningstudiosoft.iwannaread
fp_user=$root/.cache/packaging/flatpak-test-user
bundle=$root/.cache/packaging/iwannaread.flatpak
scratch=$root/.cache/qa/uninstall; rm -rf "$scratch"; mkdir -p "$scratch/home"
rt=$(iwr_rt_dir 315) || exit 1; rm -rf "$rt"; mkdir -p "$rt"; chmod 700 "$rt"
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS XDG_SESSION_ID XDG_SEAT XDG_VTNR
export XDG_RUNTIME_DIR=$rt DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
fail=0; results=()
check() { local n=$1; shift; if "$@"; then results+=("{\"check\":\"$n\",\"pass\":true}"); echo "PASS $n"
  else results+=("{\"check\":\"$n\",\"pass\":false}"); echo "FAIL $n"; fail=1; fi; }
fp() { HOME=$scratch/home FLATPAK_USER_DIR=$fp_user dbus-run-session -- flatpak "$@"; }
data=$scratch/home/.var/app/$appid
{
  echo "== installed before"; fp --user list --app
  # The first run: Flatpak makes the app's data directory; the app's own
  # files go under it (settings, models, translation memory).
  fp run --user --command=sh "$appid" -c 'mkdir -p "$XDG_CONFIG_HOME/iwannaread" && echo kept >"$XDG_CONFIG_HOME/iwannaread/config.toml" && echo "$XDG_CONFIG_HOME"'
  echo "== data after a run"; find "$data" -maxdepth 4 | sed "s|$scratch/home|~|"
  echo "== flatpak uninstall --user (data kept)"; fp --user uninstall -y "$appid"
  echo "== installed after"; fp --user list --app
  echo "== data after uninstall"; find "$data" -maxdepth 4 | sed "s|$scratch/home|~|"
} >"$out/$p-flatpak.txt" 2>&1
check flatpak_app_removed bash -c "! HOME='$scratch/home' FLATPAK_USER_DIR='$fp_user' flatpak --user info $appid >/dev/null 2>&1"
check flatpak_data_kept_without_delete_data test -f "$data/config/iwannaread/config.toml"
{
  echo "== reinstall from the bundle"; fp --user install -y --noninteractive "$bundle"
  echo "== flatpak uninstall --user --delete-data"; fp --user uninstall -y --delete-data "$appid"
  echo "== data after --delete-data"; ls -la "$data" 2>&1 | sed "s|$scratch/home|~|"
} >>"$out/$p-flatpak.txt" 2>&1
check flatpak_delete_data_removes_it test ! -e "$data"
{ echo "== reinstall for the next runs"; fp --user install -y --noninteractive "$bundle"; fp --user list --app; } >>"$out/$p-flatpak.txt" 2>&1
check flatpak_reinstalled bash -c "HOME='$scratch/home' FLATPAK_USER_DIR='$fp_user' flatpak --user info $appid >/dev/null 2>&1"

# ---- the Nix package in a scratch profile
prof=$scratch/profile
pkg=$(readlink -f "$root/.cache/packaging/nix-result")
{
  echo "== nix profile install $pkg"; nix profile install --profile "$prof" "$pkg"
  echo "== profile contents"; find -L "$prof/" -maxdepth 4 \( -path '*/bin/*' -o -name '*.desktop' -o -path '*icons*' -name '*.png' -o -path '*icons*' -name '*.svg' \) | sed "s|$prof|<profile>|"
  echo "== nix profile remove"; nix profile remove --profile "$prof" --all
  echo "== profile contents after"; find -L "$prof/" -maxdepth 4 -type f 2>/dev/null | sed "s|$prof|<profile>|"
} >"$out/$p-nix.txt" 2>&1
check nix_profile_had_the_binary grep -q '<profile>/bin/iwannaread' "$out/$p-nix.txt"
check nix_profile_had_the_desktop_file grep -q "$appid.desktop" "$out/$p-nix.txt"
check nix_profile_removed_everything bash -c "[ -z \"\$(sed -n '/== profile contents after/,\$p' '$out/$p-nix.txt' | grep '<profile>/bin/iwannaread')\" ]"
{ echo "{\"kind\":\"uninstall\",\"pass\":$([ $fail = 0 ] && echo true || echo false),\"checks\":["; (IFS=,; echo "${results[*]}"); echo "]}"; } | jq . >"$out/$p-results.json"
echo "results: $out/$p-results.json (fail=$fail)"
exit "$fail"
