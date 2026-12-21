#!/usr/bin/env bash
# Which of CI's checks a change needs, from the paths it changes (docs/phase2/ci.md).
#
#   git diff --no-renames --name-only <base> <head> | scripts/ci/changes.sh
#   scripts/ci/changes.sh --all < /dev/null          # everything (merge queue, main, nightly, by hand)
#   scripts/ci/changes.sh --unlisted < paths         # print the paths no rule names (changes_test.sh)
#
# Prints one `key=value` line per decision, for $GITHUB_OUTPUT, and says on stderr, per path,
# what it needs. The table below decides; the first rule a path matches wins. A path no rule
# names, no input, a workspace the script cannot read, and a path under crates/ or tools/ that
# is no workspace member all run everything: the script fails open, never closed.
#
# Environment: CI_ROOT (the checkout; default: the git top level) and CI_METADATA (a file with
# `cargo metadata --no-deps` output, for tests; default: cargo is run in CI_ROOT).
set -euo pipefail

root=${CI_ROOT:-$(git rev-parse --show-toplevel)}

# The packages each platform job builds (docs/phase2/ci.md, "What runs where"). They are the
# lists the old workflow named by hand.
native_pkgs="iwr-core iwr-capture iwr-vision iwr-translate iwr-bus iwr-surface iwr-ui iwannaread iwr-store iwr-models"
wine_test_pkgs="iwr-core iwr-capture iwr-vision iwr-translate iwr-bus iwr-surface iwr-store iwr-models"
wine_exe_pkgs="iwr-ui iwannaread"
cross_pkgs="iwr-core iwr-capture iwr-translate iwr-bus iwr-surface iwr-ui"

# <ERE over the repo-relative path>   <tags, or - for nothing>
#   full         everything: all packages, every check, native and quality included
#   crate        the workspace member that owns the path (and so its reverse dependencies)
#   pkg:<name>   that member, for a file a test reads from outside its crate
#   deny licences notices packaging   the check of that name
#   q-cer q-mini q-mt                 the quality job's OCR CER gates, mini games OCR, MT eval
#   -            nothing here (packaging/windows and scripts/packaging/windows* have their own
#                workflow, windows-package.yml; packaging/macos and scripts/packaging/mac* have
#                mac-package.yml; each names its paths itself)
#   docs         nothing runs; only here so a reader sees the path was thought about
rules='
^\.github/(workflows|actions)/                          full
^\.github/                                              -
^scripts/github/                                        -
^scripts/publish/                                       -
^scripts/ci/                                            full
^(Cargo\.toml|Cargo\.lock|flake\.nix|flake\.lock|clippy\.toml)$   full
^(rust-toolchain(\.toml)?|rustfmt\.toml|\.rustfmt\.toml)$   full
^\.cargo/                                               full
^third_party/                                           full
^deny\.toml$                                            deny
^models\.toml$                                          pkg:iwr-models licences notices q-cer q-mini
^(LICENSE|THIRD-PARTY-NOTICES)$                         pkg:iwannaread notices
^tools/synth-ocr/                                       q-cer
^tools/mt-eval/                                         q-mt
^(crates|tools)/[^/]+/.*\.md$                           docs
^crates/local-ai/src/runtime\.rs$                      pkg:iwr-local-ai packaging
^crates/cli/windows/                                    pkg:iwannaread-cli pkg:iwannaread
^(crates|tools)/                                        crate
^eval/ocr/                                              pkg:iwr-vision q-cer
^eval/mt/                                               pkg:iwr-translate pkg:iwr-local-ai q-mt
^docs/verification/phase0/ocr/samples/                  pkg:iwr-vision q-cer
^docs/                                                  docs
^packaging/notices/                                     notices packaging
^packaging/windows/                                     -
^packaging/macos/                                       -
^packaging/                                             packaging
^scripts/notices\.sh$                                   notices
^scripts/packaging/(flatpak-sources-check|llama-pin)\.sh$   packaging
^scripts/packaging/                                     -
^scripts/eval/                                          q-cer q-mini q-mt
^scripts/canary/dev-models\.tsv$                        q-cer q-mini
^scripts/canary/                                        -
^scripts/nested/dbus-session\.conf$                     pkg:iwr-bus
^scripts/(e2e|nested|gnome|x11|vm|mac|windows|power|qa|remote|replay|evidence|secrets)/   -
^scripts/(asan|fuzz|rt)\.sh$                            -
^(patches|fuzz|spikes|agent-notes|reports|research_notes)/   -
^(README|AGENTS|CLAUDE|CHANGELOG|CONTRIBUTING|ROADMAP|SECURITY)\.md$   docs
^\.gitignore$                                           -
^\.gitattributes$                                       full
'

# Quality sub-checks a changed package brings with it (its own files, not its reverse
# dependencies: the merge queue runs the whole job, so a distant effect is caught before landing).
quality_of_pkg() {
    case "$1" in
        iwr-vision | iwr-models) echo "q-cer q-mini" ;;
        iwr-minigames | iwr-ui) echo "q-mini" ;;
        iwr-translate | iwr-local-ai) echo "q-mt" ;;
    esac
}

mode=paths
case "${1:-}" in
    --all) mode=all ;;
    --unlisted) mode=unlisted ;;
    "") ;;
    *) echo "usage: scripts/ci/changes.sh [--all | --unlisted] < paths" >&2; exit 2 ;;
esac

# The tag line of the path in $1, or "unlisted".
tags_of() {
    local re wants
    while read -r re wants; do
        [ -n "$re" ] || continue
        if [[ "$1" =~ $re ]]; then
            echo "$wants"
            return
        fi
    done <<< "$rules"
    echo unlisted
}

# --- the workspace: member directories and the reverse dependency edges -----------------------

meta=""
load_meta() {
    if [ -n "${CI_METADATA:-}" ]; then
        meta=$(cat "$CI_METADATA")
    else
        meta=$(cd "$root" && cargo metadata --format-version 1 --no-deps --offline 2> /dev/null) || meta=""
    fi
    [ -n "$meta" ] && jq -e '.packages | length > 0' <<< "$meta" > /dev/null 2>&1
}

declare -A dir_pkg=() rdeps=()
all_pkgs=""
setup_workspace() {
    local wsroot dir name dep
    wsroot=$(jq -r '.workspace_root' <<< "$meta")
    while IFS=$'\t' read -r dir name; do
        dir="${dir#"$wsroot"/}"
        dir="${dir%/Cargo.toml}"
        dir_pkg["$dir"]=$name
        all_pkgs="$all_pkgs $name"
    done < <(jq -r '.packages[] | [.manifest_path, .name] | @tsv' <<< "$meta")
    # Every dependency kind counts: a dev-dependency's tests break with it too.
    while IFS=$'\t' read -r dep name; do
        [ -n "$dep" ] && rdeps["$dep"]="${rdeps[$dep]:-} $name"
    done < <(jq -r '[.packages[] | .name as $n | .dependencies[] | select(.path != null) | [.name, $n]] | unique | .[] | @tsv' <<< "$meta")
}

# The member that owns a repo-relative path (the longest member directory that prefixes it).
owner_of() {
    local p="$1" best="" d
    for d in "${!dir_pkg[@]}"; do
        case "$p" in "$d"/*) [ "${#d}" -gt "${#best}" ] && best=$d ;; esac
    done
    [ -n "$best" ] && echo "${dir_pkg[$best]}"
    return 0
}

in_list() { case " $2 " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# --- read the paths -------------------------------------------------------------------------------

paths=0
full=false
flags=" "
changed_pkgs=" "
platform_hit=false
platform_re='cfg(_attr)?\(.*(windows|target_os|target_family|target_env|unix|macos|target_vendor)'

add_flag() { case "$flags" in *" $1 "*) ;; *) flags="$flags$1 " ;; esac; }

if [ "$mode" != all ]; then
    if [ "$mode" = paths ] && ! load_meta; then
        echo "the workspace could not be read (cargo metadata), so everything runs" >&2
        full=true
        mode=all
    elif [ "$mode" = paths ]; then
        setup_workspace
    elif ! load_meta; then
        echo "the workspace could not be read (cargo metadata)" >&2
        exit 2
    else
        setup_workspace
    fi
fi

if [ "$mode" != all ]; then
    while IFS= read -r path || [ -n "$path" ]; do
        path="${path%$'\r'}"
        [ -n "$path" ] || continue
        paths=$((paths + 1))
        wants=$(tags_of "$path")
        if [ "$wants" = crate ]; then
            owner=$(owner_of "$path")
            [ -n "$owner" ] || wants=unlisted
        fi
        if [ "$mode" = unlisted ]; then
            [ "$wants" = unlisted ] && echo "$path"
            continue
        fi
        if [ "$wants" = unlisted ]; then
            echo "$path: no rule in scripts/ci/changes.sh names it, so everything runs" >&2
            wants=full
        fi
        shown=$wants
        for tag in $wants; do
            case "$tag" in
                full) full=true ;;
                crate)
                    case "$changed_pkgs" in *" $owner "*) ;; *) changed_pkgs="$changed_pkgs$owner " ;; esac
                    for q in $(quality_of_pkg "$owner"); do add_flag "$q"; done
                    # Code the Windows and macOS jobs build differently: a platform cfg in the
                    # changed file, a manifest (dependencies by target), or a build script.
                    if in_list "$owner" "$native_pkgs"; then
                        case "$path" in
                            */Cargo.toml | */build.rs) platform_hit=true ;;
                            *.rs) [ -f "$root/$path" ] && grep -qE "$platform_re" "$root/$path" && platform_hit=true ;;
                        esac
                        case "$path" in *windows* | *win32* | *macos* | *appkit* | *darwin*) platform_hit=true ;; esac
                    fi
                    shown="$owner" ;;
                pkg:*)
                    p="${tag#pkg:}"
                    case "$changed_pkgs" in *" $p "*) ;; *) changed_pkgs="$changed_pkgs$p " ;; esac
                    for q in $(quality_of_pkg "$p"); do add_flag "$q"; done ;;
                -) ;;
                *) add_flag "$tag" ;;
            esac
        done
        [ "$paths" -le 40 ] && echo "$path: ${shown/#-/nothing}" >&2
    done
    [ "$mode" = unlisted ] && exit 0
    [ "$paths" -gt 40 ] && echo "... and $((paths - 40)) more paths" >&2
    if [ "$paths" = 0 ] && [ "$full" = false ]; then
        echo "no changed paths read, so everything runs" >&2
        full=true
    fi
else
    full=true
fi

# --- decisions ------------------------------------------------------------------------------------

has() { case "$flags" in *" $1 "*) echo true ;; *) echo false ;; esac; }

affected=""
workspace=false
if [ "$full" = true ]; then
    workspace=true
    if [ "$mode" != all ]; then affected=$(tr ' ' '\n' <<< "$all_pkgs" | sed '/^$/d' | sort -u | paste -sd' '); fi
else
    # The changed packages and everything that depends on them, any depth.
    declare -A seen=()
    read -ra queue <<< "$changed_pkgs"
    while [ "${#queue[@]}" -gt 0 ]; do
        cur="${queue[0]}"
        queue=("${queue[@]:1}")
        [ -n "${seen[$cur]:-}" ] && continue
        seen["$cur"]=1
        for r in ${rdeps[$cur]:-}; do [ -z "${seen[$r]:-}" ] && queue+=("$r"); done
    done
    affected=$(printf '%s\n' "${!seen[@]}" | sort | tr '\n' ' ')
    affected=$(sed 's/^ *//; s/ *$//' <<< "$affected")
    # Every member affected is the whole workspace: say so (one command, workspace feature unification).
    if [ -n "$affected" ] && [ "$(wc -w <<< "$affected")" -ge "$(wc -w <<< "$all_pkgs")" ]; then workspace=true; fi
fi

pargs=""
if [ "$workspace" = true ]; then
    pargs="--workspace"
else
    for p in $affected; do pargs="$pargs -p $p"; done
    pargs="${pargs# }"
fi

# The members of a list that the change affects.
meet() {
    local out="" p
    for p in $1; do
        if [ "$full" = true ] || in_list "$p" "$affected"; then out="$out $p"; fi
    done
    echo "${out# }"
}
args_of() { local o="" p; for p in $1; do o="$o -p $p"; done; echo "${o# }"; }

rust=false
{ [ "$workspace" = true ] || [ -n "$affected" ]; } && rust=true

wine_pkgs=$(meet "$wine_test_pkgs")
wine_exe=$(meet "$wine_exe_pkgs")
cross_sel=$(meet "$cross_pkgs")
wine=false
{ [ -n "$wine_pkgs" ] || [ -n "$wine_exe" ]; } && wine=true
cross=false
[ -n "$cross_sel" ] && cross=true

native=false
if [ "$full" = true ] || [ "$platform_hit" = true ]; then native=true; fi

deny=$(has deny)
licences=$(has licences)
notices=$(has notices)
packaging=$(has packaging)
q_cer=$(has q-cer)
q_mini=$(has q-mini)
q_mt=$(has q-mt)
if [ "$full" = true ]; then
    deny=true licences=true notices=true packaging=true q_cer=true q_mini=true q_mt=true
fi
quality=false
{ [ "$q_cer" = true ] || [ "$q_mini" = true ] || [ "$q_mt" = true ]; } && quality=true
# The Linux job holds every check that needs the Nix shell.
linux=false
for c in "$rust" "$deny" "$licences" "$notices"; do [ "$c" = true ] && linux=true; done
# cargo-deny reads Cargo.lock and the manifests: any Rust change that touches a manifest is
# `full` above, so a source-only change never needs it.

cat << EOF
full=$full
rust=$rust
workspace=$workspace
packages=${affected# }
pkg_args=$pargs
deny=$deny
licences=$licences
notices=$notices
packaging=$packaging
wine=$wine
wine_test_args=$(args_of "$wine_pkgs")
wine_exe=$([ -n "$wine_exe" ] && echo true || echo false)
cross=$cross
cross_args=$(args_of "$cross_sel")
native=$native
quality=$quality
q_cer=$q_cer
q_mini=$q_mini
q_mt=$q_mt
linux=$linux
EOF
