#!/usr/bin/env bash
# Build, bundle and install the iwannaread Flatpak, entirely in scratch
# Flatpak installations under .cache/packaging (the user's own installation is
# never read or written). Run from the repo root inside `nix develop .#flatpak`.
#
#   scripts/packaging/flatpak.sh deps       # SDK, Platform, rust-stable, llvm22 → build installation
#   scripts/packaging/flatpak.sh sources    # regenerate packaging/flatpak/cargo-sources.json from Cargo.lock
#   scripts/packaging/flatpak.sh build      # flatpak-builder → .cache/packaging/repo
#   scripts/packaging/flatpak.sh bundle     # repo → .cache/packaging/iwannaread.flatpak
#   scripts/packaging/flatpak.sh install    # bundle → the test installation (fetches the runtime from Flathub)
#   scripts/packaging/flatpak.sh lint       # appstreamcli validate, desktop-file-validate
#   scripts/packaging/flatpak.sh flathub-tree [local]   # the Flathub repository's files → .cache/packaging/flathub
#   scripts/packaging/flatpak.sh flathub-build          # build that tree from this checkout's HEAD → .cache/packaging/repo-flathub
#   scripts/packaging/flatpak.sh flathub-lint           # flatpak-builder-lint (manifest, repo, appstream) and the validators
#
# Environment: IWR_FP_BUILD_USER, IWR_FP_TEST_USER override the two scratch
# installations; IWR_FP_JOBS caps the build's parallelism (default 16).
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=/dev/null
source "$root/scripts/rt.sh"
app=com.lightningstudiosoft.iwannaread
manifest=$root/packaging/flatpak/$app.yml
cache=$root/.cache/packaging
build_user=${IWR_FP_BUILD_USER:-$cache/flatpak-build-user}
test_user=${IWR_FP_TEST_USER:-$cache/flatpak-test-user}
mkdir -p "$cache" "$root/.cache/tmp"

# Isolation: no session bus, no system bus, a private runtime dir, scratch
# installations and scratch temp space (/tmp is a small shared tmpfs).
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-no-system-bus
export TMPDIR=$root/.cache/tmp
# Git clones (the generator's, flatpak-builder's) and caches stay in .cache,
# and ignore the user's git config: its LFS filter needs a git-lfs binary that
# is not installed, and cargo (libgit2) never runs LFS either.
export XDG_CACHE_HOME=$cache/xdg-cache GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
rt=$(iwr_rt_dir "${IWR_FP_RT:-249}") || exit 1
[ -d "$rt" ] || mkdir -m 700 "$rt"
export XDG_RUNTIME_DIR=$rt

flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
in_build() { FLATPAK_USER_DIR=$build_user "$@"; }
in_test() { FLATPAK_USER_DIR=$test_user "$@"; }
# The listing's screenshots at the release tag (packaging/screenshots), and the
# local port flathub-build serves them on.
shots_url=https://raw.githubusercontent.com/Lightning-Studio-Soft/iwannaread/v0.1.0/packaging/screenshots/
port=${IWR_FP_SHOTS_PORT:-47681}

case ${1:?deps|sources|build|bundle|install|lint} in
deps)
  mkdir -p "$build_user"
  in_build flatpak --user remote-add --if-not-exists flathub "$flathub"
  in_build flatpak --user install -y --noninteractive flathub \
    org.freedesktop.Sdk//26.08 org.freedesktop.Platform//26.08 \
    org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Sdk.Extension.llvm22//26.08
  # flathub-lint runs Flathub's own linter from this app.
  in_build flatpak --user install -y --noninteractive flathub org.flatpak.Builder
  in_build flatpak --user list --columns=application,version,branch,active
  ;;
sources)
  # flatpak-builder-tools' cargo generator at a pinned commit, run with a
  # Python that has its two dependencies.
  gen_rev=${IWR_FP_GEN_REV:?set IWR_FP_GEN_REV to a flatpak-builder-tools commit}
  gen=$cache/flatpak-cargo-generator-$gen_rev.py
  [ -s "$gen" ] || curl -fsSL -o "$gen" \
    "https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/$gen_rev/cargo/flatpak-cargo-generator.py"
  # The nixpkgs revision pinned in flake.lock (as tools/mt-eval does).
  rev=$(sed -n '/"nixpkgs": {/,/"rev"/s/.*"rev": "\([0-9a-f]*\)".*/\1/p' "$root/flake.lock" | head -1)
  py=$(nix build --builders "" --no-link --print-out-paths --impure --expr \
    "(builtins.getFlake \"github:NixOS/nixpkgs/$rev\").legacyPackages.x86_64-linux.python3.withPackages (p: [ p.aiohttp p.tomlkit ])")
  "$py/bin/python3" -I -B "$gen" "$root/Cargo.lock" -o "$root/packaging/flatpak/cargo-sources.json"
  ls -l "$root/packaging/flatpak/cargo-sources.json"
  ;;
build)
  jobs=${IWR_FP_JOBS:-16}
  in_build flatpak-builder --user --force-clean --disable-rofiles-fuse --jobs="$jobs" \
    --state-dir="$cache/fb-state" --repo="$cache/repo" --default-branch=stable \
    "$cache/fb-build" "$manifest"
  ;;
bundle)
  in_build flatpak build-bundle "$cache/repo" "$cache/iwannaread.flatpak" "$app" stable \
    --runtime-repo="$flathub"
  ls -l "$cache/iwannaread.flatpak"
  ;;
install)
  mkdir -p "$test_user"
  in_test flatpak --user install -y --noninteractive --bundle "$cache/iwannaread.flatpak"
  in_test flatpak --user list --columns=application,version,branch,origin
  in_test flatpak --user info --show-permissions "$app"
  ;;
lint)
  desktop-file-validate "$root/packaging/$app.desktop"
  appstreamcli validate --no-net --explain "$root/packaging/$app.metainfo.xml"
  ;;
flathub-tree)
  # The flathub/com.lightningstudiosoft.iwannaread repository's files, in
  # .cache/packaging/flathub: the git-source manifest, flathub.json,
  # cargo-sources.json and the ONNX Runtime module. `flathub-tree local`
  # points the git source at this checkout's HEAD (committed work only) and
  # serves the screenshots from 127.0.0.1:$port, for a local build.
  t=$cache/flathub
  rm -rf "$t" && mkdir -p "$t"
  cp "$root/packaging/flathub/$app.yml" "$root/packaging/flathub/flathub.json" "$t/"
  cp "$root/packaging/flatpak/cargo-sources.json" "$t/"
  cp "$root/packaging/flatpak/onnxruntime-webgpu.yml" "$root/packaging/flatpak/llama-cpp.yml" "$t/"
  if [ "${2:-}" = local ]; then
    head=$(git -C "$root" rev-parse HEAD)
    sed -i -e "s|url: https://github.com/Lightning-Studio-Soft/iwannaread.git|url: file://$root|" \
      -e '/^        tag: v/d' -e "s|commit: RELEASE_COMMIT|commit: $head|" "$t/$app.yml"
    # Test only: the screenshots' release URLs do not exist before the tag
    # is pushed, so the installed metainfo names a local server instead.
    printf '      - sed -i "s|%s|%s|" /app/share/metainfo/%s.metainfo.xml\n' \
      "$shots_url" "http://127.0.0.1:$port/" "$app" >>"$t/$app.yml"
    echo "local: git source file://$root at $head"
  fi
  ls -l "$t"
  ;;
flathub-build)
  # Build the local flathub-tree as Flathub's builder does: mirrored
  # screenshots, the AppStream compose, a repo to lint.
  "$0" flathub-tree local
  python=$(command -v python3)
  "$python" -m http.server --bind 127.0.0.1 --directory "$root/packaging/screenshots" "$port" >"$cache/shots-server.log" 2>&1 &
  srv=$!
  trap 'kill $srv 2>/dev/null' EXIT
  sleep 1
  rm -rf "$cache/repo-flathub"
  # --compose-url-policy=full as Flathub builds: the mirrored screenshot and
  # icon URLs are written whole, which the linter checks.
  # IWR_FP_EXTRA: more flatpak-builder flags (--disable-cache after changing
  # these flags: a cached build skips the compose).
  # shellcheck disable=SC2086
  in_build flatpak-builder --user --compose-url-policy=full ${IWR_FP_EXTRA:-} --force-clean --disable-rofiles-fuse --jobs="${IWR_FP_JOBS:-16}" \
    --state-dir="$cache/fb-state" --repo="$cache/repo-flathub" --default-branch=stable \
    --mirror-screenshots-url=https://dl.flathub.org/media \
    "$cache/fb-build-flathub" "$cache/flathub/$app.yml"
  ;;
flathub-lint)
  # Flathub's own linter (org.flatpak.Builder from Flathub, in the build
  # installation): the manifest, the built repo, and the metainfo.
  # flatpak run writes ~/.var/app/<id>: give it a scratch home.
  mkdir -p "$cache/lint-home"
  lint() { HOME=$cache/lint-home FLATPAK_USER_DIR=$build_user flatpak run --command=flatpak-builder-lint org.flatpak.Builder "$@"; }
  rc=0
  echo "== manifest"; lint manifest "$cache/flathub/$app.yml" || rc=1
  echo "== repo"; lint repo "$cache/repo-flathub" || rc=1
  echo "== appstream"; lint appstream "$root/packaging/$app.metainfo.xml" || rc=1
  echo "== appstreamcli validate"; appstreamcli validate --no-net --explain "$root/packaging/$app.metainfo.xml" || rc=1
  echo "== desktop-file-validate"; desktop-file-validate "$root/packaging/$app.desktop" || rc=1
  # The licence is an owner decision (ROADMAP "Open decisions"): the
  # placeholder must be gone before anything is submitted.
  if grep -q 'LicenseRef-pending-owner-decision' "$root/packaging/$app.metainfo.xml"; then
    echo "NOT READY TO SUBMIT: <project_license> is still the placeholder (the app licence is undecided)"
  fi
  # The release date is a stand-in until the tagging step sets it
  # (docs/phase2/packaging.md "Release steps"); not an error before then.
  if grep -q 'RELEASE_DATE' "$root/packaging/$app.metainfo.xml"; then
    echo "NOT READY TO SUBMIT: the <release> date is the stand-in (scripts/packaging/release-date.sh)"
  fi
  exit $rc
  ;;
*)
  echo "usage: $0 deps|sources|build|bundle|install|lint" >&2
  exit 2
  ;;
esac
