#!/bin/bash
# Build spike S6 (AppKit) on the Mac: the Rust overlay and the Swift harness.
#   bash scripts/build.sh                 # keeps an existing runner bundle
#   bash scripts/build.sh --force-runner  # rebuilds it (its TCC grants are then lost)
#
# The runner keeps its TCC grants only while its code signature is unchanged:
# it is ad-hoc signed, so TCC pins it by cdhash. Rebuild it only when needed.
set -euo pipefail
cd "$(dirname "$0")/.."
source "$HOME/.cargo/env" 2>/dev/null || true

cargo build --release 2>&1 | tail -3
mkdir -p build

plist() { # name exe id extra-keys
    cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>$1</string>
  <key>CFBundleExecutable</key><string>$2</string>
  <key>CFBundleIdentifier</key><string>$3</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  $4
</dict></plist>
EOF
}

bundle() { # name exe id extra-keys source(.swift or binary)
    local app="build/$1.app"
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS"
    if [[ $5 == *.swift ]]; then
        swiftc -O -o "$app/Contents/MacOS/$2" "$5"
    else
        cp "$5" "$app/Contents/MacOS/$2"
    fi
    plist "$1" "$2" "$3" "$4" > "$app/Contents/Info.plist"
    codesign --force -s - "$app" 2>&1
    echo "built $app"
}

if [[ ! -d "build/IWR S6 Runner.app" || ${1:-} == --force-runner ]]; then
    bundle "IWR S6 Runner" runner local.iwannaread.s6.runner \
        "<key>LSUIElement</key><true/>" harness/Runner.swift
else
    echo "keeping build/IWR S6 Runner.app (TCC grants are tied to its signature)"
fi
bundle "IWR S6 Target" target local.iwannaread.s6.target "" harness/Target.swift
# The overlay as an LSUIElement bundle, to check what launching through
# LaunchServices does to the frontmost app.
bundle "IWR S6 Overlay" s6-overlay local.iwannaread.s6.overlay \
    "<key>LSUIElement</key><true/>" target/release/s6-overlay
codesign -dv --verbose=2 "build/IWR S6 Runner.app" 2>&1 | grep -E "Identifier|CDHash|Signature" || true
