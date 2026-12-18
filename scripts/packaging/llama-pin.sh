#!/usr/bin/env bash
# The llama.cpp release the packages ship (packaging/llama-cpp.toml).
#
#   scripts/packaging/llama-pin.sh get KEY    # print one value (tag, number, commit, source_sha256, …)
#   scripts/packaging/llama-pin.sh check      # fail when a manifest names another release
#
# The Windows and macOS runtime is fetched by crates/local-ai/src/runtime.rs, which `check` compares too.
# The Nix package reads the file itself (packaging/nix/llama-server.nix) and
# native-build.sh reads it with `get`; the Flatpak manifest cannot, so `check`
# compares its literals. The AUR package uses Arch's own llama-cpp.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
toml=$root/packaging/llama-cpp.toml
get() { sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$toml" | head -1; }

case ${1:?get KEY|check} in
get) v=$(get "${2:?key}"); [ -n "$v" ] || { echo "llama-pin: no $2 in $toml" >&2; exit 1; }; echo "$v" ;;
check)
  fail=0
  need() { # need FILE LITERAL: the file names it
    grep -qF -- "$2" "$root/$1" || { echo "llama-pin: $1 does not name $2" >&2; fail=1; }
  }
  commit=$(get commit); number=$(get number); tag=$(get tag)
  [ "$(get source_sha256)" ] && [ "$(get vulkan_x64_sha256)" ] && [ "$(get source_nix_hash)" ] || { echo "llama-pin: empty hash in $toml" >&2; fail=1; }
  # Windows and macOS: the app fetches these itself, and crates/local-ai/src/runtime.rs names the same file and hash.
  for k in windows_vulkan_x64 macos_arm64; do
    [ "$(get ${k}_asset)" ] && [ "$(get ${k}_sha256)" ] || { echo "llama-pin: no ${k}_asset or ${k}_sha256 in $toml" >&2; fail=1; continue; }
    case $(get ${k}_asset) in *"-b$number-"*) ;; *) echo "llama-pin: ${k}_asset is not release $tag" >&2; fail=1 ;; esac
    need crates/local-ai/src/runtime.rs "\"$(get ${k}_asset)\""
    need crates/local-ai/src/runtime.rs "\"$(get ${k}_sha256)\""
  done
  need crates/local-ai/src/runtime.rs "pub const TAG: &str = \"$tag\";"
  # Linux with no packaged server: the Ubuntu Vulkan tarball the .deb carries.
  need crates/local-ai/src/runtime.rs "\"$(get vulkan_x64_sha256)\""
  need crates/local-ai/src/runtime.rs "\"llama-$tag-bin-ubuntu-vulkan-x64.tar.gz\""
  [ "${commit:0:7}" ] || fail=1
  [ "$tag" = "b$number" ] || { echo "llama-pin: tag $tag is not b$number" >&2; fail=1; }
  for f in packaging/flatpak/llama-cpp.yml; do
    need $f "tar.gz/$commit"
    need $f "sha256: $(get source_sha256)"
    need $f "LLAMA_BUILD_NUMBER: '$number'"
    need $f "LLAMA_BUILD_COMMIT: ${commit:0:7}"
    need $f "refs/tags/$(get spirv_headers_tag).tar.gz"
    need $f "sha256: $(get spirv_headers_sha256)"
  done
  need scripts/packaging/native-build.sh 'llama-pin.sh'
  # No other release is named: a literal b<5 digits> that is not the pin.
  other=$(grep -rnE --include=*.yml --include=*.nix --include=*.sh --include=PKGBUILD --include=*.toml '(llama-|/)b[0-9]{5}([^0-9]|$)' \
    "$root/packaging" "$root/scripts/packaging" 2>/dev/null | grep -v "/b$number\\b\|llama-b$number\\b\|llama-pin.sh" || true)
  [ -z "$other" ] || { echo "llama-pin: another llama.cpp release is named:" >&2; echo "$other" >&2; fail=1; }
  [ "$fail" = 0 ] && echo "llama-pin: ok ($tag, $commit)"
  exit "$fail"
  ;;
*) echo "usage: $0 get KEY|check" >&2; exit 2 ;;
esac
