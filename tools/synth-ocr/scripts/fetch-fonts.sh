#!/usr/bin/env bash
# Fetch the fonts synth-ocr renders with into .cache/fonts/. Run from the repo root:
#   nix develop -c tools/synth-ocr/scripts/fetch-fonts.sh
# Every font is OFL-1.1 or Apache-2.0 (redistributable). The licence text is
# downloaded next to each font. Google Fonts files are pinned to one commit of
# github.com/google/fonts; Noto CJK comes from the flake-pinned nixpkgs.
set -euo pipefail
ROOT=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
DEST="$ROOT/.cache/fonts"
mkdir -p "$DEST/google"
GF_REV=2eb0b48d5f760f62e286216f0859a8c540dbc1bd

# Noto Sans/Serif CJK (OFL-1.1) from nixpkgs, as GC-rooted symlinks.
nix build --inputs-from "$ROOT" nixpkgs#noto-fonts-cjk-sans -o "$DEST/nix-noto-cjk-sans"
nix build --inputs-from "$ROOT" nixpkgs#noto-fonts-cjk-serif -o "$DEST/nix-noto-cjk-serif"
curl -fsSL -o "$DEST/nix-noto-cjk-sans-LICENSE.txt" https://raw.githubusercontent.com/notofonts/noto-cjk/main/Sans/LICENSE
curl -fsSL -o "$DEST/nix-noto-cjk-serif-LICENSE.txt" https://raw.githubusercontent.com/notofonts/noto-cjk/main/Serif/LICENSE

# path-in-google/fonts  licence-file  sha256 (filled after first verified fetch)
FILES=(
  "ofl/dotgothic16/DotGothic16-Regular.ttf"
  "ofl/dotgothic16/OFL.txt"
  "apache/kosugimaru/KosugiMaru-Regular.ttf"
  "apache/kosugimaru/LICENSE.txt"
  "ofl/mplusrounded1c/MPLUSRounded1c-Regular.ttf"
  "ofl/mplusrounded1c/MPLUSRounded1c-Bold.ttf"
  "ofl/mplusrounded1c/METADATA.pb"  # this dir has no OFL.txt; METADATA.pb says license: "OFL"
  "ofl/zenmarugothic/ZenMaruGothic-Medium.ttf"
  "ofl/zenmarugothic/ZenMaruGothic-Bold.ttf"
  "ofl/zenmarugothic/OFL.txt"
  "ofl/kleeone/KleeOne-SemiBold.ttf"
  "ofl/kleeone/OFL.txt"
  "ofl/nanumgothic/NanumGothic-Regular.ttf"
  "ofl/nanumgothic/NanumGothic-Bold.ttf"
  "ofl/nanumgothic/OFL.txt"
  "ofl/nanummyeongjo/NanumMyeongjo-Regular.ttf"
  "ofl/nanummyeongjo/OFL.txt"
  "ofl/dohyeon/DoHyeon-Regular.ttf"
  "ofl/dohyeon/OFL.txt"
  "ofl/lato/Lato-Regular.ttf"
  "ofl/lato/Lato-Bold.ttf"
  "ofl/lato/OFL.txt"
)
manifest="$DEST/MANIFEST.tsv"
: > "$manifest.partial"
for f in "${FILES[@]}"; do
  out="$DEST/google/$f"
  mkdir -p "$(dirname "$out")"
  if [[ ! -s "$out" ]]; then
    curl -fsSL --retry 3 -o "$out.partial" "https://raw.githubusercontent.com/google/fonts/$GF_REV/$f"
    mv "$out.partial" "$out"
  fi
  printf 'google/fonts@%s\t%s\t%s\t%s\n' "$GF_REV" "$f" "$(stat -c %s "$out")" "$(sha256sum "$out" | cut -d' ' -f1)" >> "$manifest.partial"
done
for f in "$DEST"/nix-noto-cjk-*/share/fonts/opentype/noto-cjk/*.ttc; do
  printf 'nixpkgs\t%s\t%s\t%s\n' "$(readlink -f "$f")" "$(stat -L -c %s "$f")" "$(sha256sum "$f" | cut -d' ' -f1)" >> "$manifest.partial"
done
mv "$manifest.partial" "$manifest"
cat "$manifest"
