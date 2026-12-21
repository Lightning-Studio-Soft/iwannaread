# The macOS package: iwannaread.app in a DMG

Mac users get iwannaread the way Windows users get the setup program and Linux users the Flatpak: download
`iwannaread-<version>-macos-arm64.dmg`, open it, drag iwannaread onto the Applications link, and start it from
Finder, Launchpad or Spotlight. Removing it is moving `iwannaread.app` to the Bin. The Mac App Store is ruled
out by the GPL (docs/decisions/0003). What the program does when Finder starts it: docs/phase4/app-macos.md
"A start from Finder, and the later .app".

```sh
scripts/packaging/mac.sh all out                           # on a Mac: build, iwannaread.app, the DMG
scripts/packaging/mac-test.sh out/iwannaread-*-macos-arm64.dmg evidence   # the checks below
scripts/packaging/mac.sh icon                              # with Nix, anywhere: regenerate the .icns
```

`.github/workflows/mac-package.yml` runs both on GitHub's `macos-26` runners: one builds, a fresh one (no
Rust, no ONNX Runtime) tests. It publishes nothing; the DMG and `SHA256SUMS` are the run's `mac-package`
artifact, and a release workflow can call it (`workflow_call`).

## What ships

| In `iwannaread.app/Contents` | What it is |
|---|---|
| `MacOS/iwannaread` | the app, the same program as in a terminal (`build`: release, `aarch64-apple-darwin`, `MACOSX_DEPLOYMENT_TARGET=14.0`); with no arguments it is `run` |
| `Frameworks/libonnxruntime.1.dylib` | ONNX Runtime 1.27.1 (Microsoft's NuGet package, sha256-checked by `scripts/ci/ort.sh`), under its install name, where the program's rpath `@executable_path/../Frameworks` (crates/app `build.rs`) finds it |
| `Resources/NotoSansCJK-{Regular,Bold}.ttc` | the overlay's font, Noto Sans CJK 2.004 (OFL-1.1), the AppImage's files and digests; read by `mac.rs` `bundled_font` |
| `Resources/iwannaread.icns` | the icon, `packaging/macos/iwannaread.icns`: the SVG of `packaging/icons` drawn at 16 to 1024 px by `mac.sh icon` (rsvg-convert, `packaging/macos/icns.py`) |
| `Resources/LICENSE`, `THIRD-PARTY-NOTICES`, `licenses/` | the GPL, every notice (now with the crates only macOS builds: `packaging/notices/about.toml` lists `aarch64-apple-darwin`), Noto's OFL, ONNX Runtime's LICENSE and ThirdPartyNotices |
| `Info.plist`, `PkgInfo` | `packaging/macos/Info.plist` with the version filled in |
| `_CodeSignature/` | the ad-hoc signature |

The DMG holds `iwannaread.app` and a link named `Applications` to `/Applications`, nothing else: HFS+, LZMA
compressed (`ULMO`, opened by every macOS the app supports).

`Info.plist`: `CFBundleIdentifier` `com.lightningstudiosoft.iwannaread`, `CFBundleExecutable` `iwannaread`,
`CFBundleShortVersionString` and `CFBundleVersion` from Cargo.toml (without a pre-release part),
`CFBundleIconFile`, `LSMinimumSystemVersion` 14.0, `LSUIElement` true (a menu-bar app: no Dock icon, no app
menu), `NSHighResolutionCapable`, `LSApplicationCategoryType` utilities, and `NSScreenCaptureUsageDescription`
(ScreenCaptureKit's purpose string: "iwannaread reads the text in the game or window you choose so it can
translate it."). Input Monitoring, which read on press needs, has no Info.plist key; hotkeys, the menu-bar item
and the overlay need no permission.

Not in the package: `llama-server` (the app downloads llama.cpp's pinned macOS build, `llama-b13007-bin-macos-arm64`,
the first time Local AI runs it, `crates/local-ai/src/runtime.rs`), and the models (the first run downloads them,
as on Linux and Windows). No console launcher either: unlike Windows, a Mac program is a terminal program and a
Finder app at once, so `/Applications/iwannaread.app/Contents/MacOS/iwannaread ctl status` works from a terminal
as it is.

### arm64 only

The DMG is for Apple silicon. ONNX Runtime's NuGet package, the one the app links on every platform, has only
`runtimes/osx-arm64`; an Intel or universal build would need an x86_64 ONNX Runtime from elsewhere (Microsoft's
GitHub release, or built from source) and a second Rust target, and no Intel Mac is there to test it.
llama.cpp's pinned macOS asset is arm64 too.

### Sizes

Known before the first runner build: `libonnxruntime.1.dylib` 38.5 MB, the fonts 39.5 MB, the notices 0.5 MB,
the icon 50 KB. The program's size, the installed total and the DMG's size: the first `mac-package` run's
`installed-size.txt`, `files.txt` and `dmg-size.txt` (not measured yet).

## Gatekeeper: what a person sees

The app is signed ad hoc (`codesign -s -`): Apple silicon runs no unsigned code, and an ad-hoc signature is
enough for that, but it names no developer and Apple has not notarised it. A DMG downloaded with a browser
carries the quarantine flag, and so does the app copied out of it. On macOS 15 and later (26 included), Apple's
own documentation ("Safely open apps on your Mac") describes this path:

1. The first open from Finder or Launchpad is refused: **"iwannaread" Not Opened**, "Apple could not verify
   'iwannaread' is free of malware that may harm your Mac or compromise your privacy.", with **Done** and
   **Move to Bin**. Choose Done. Control-click, Open no longer gets past this on macOS 15 and later.
2. Open **System Settings, Privacy & Security**, scroll to **Security**: "'iwannaread' was blocked to protect
   your Mac." Click **Open Anyway** and confirm with the Mac's password or Touch ID.
3. From then on it opens like any app. In a terminal, `xattr -dr com.apple.quarantine /Applications/iwannaread.app`
   does the same.

Started from the mounted DMG or from Downloads while still quarantined, macOS runs it from a random read-only
copy (App Translocation); dragging it to Applications first avoids that. `mac-test.sh` records
`spctl --assess` (Gatekeeper's verdict) in `spctl-assess.txt`; it does not click through the dialogs.

Privacy permissions are kept by the bundle's identity and signature. An ad-hoc signature changes with every
build, so after each update macOS asks again for Screen Recording (and Input Monitoring, when read on press uses
keys).

### What signing and notarising need

Lightning Studio LLC is in the Apple Developer Program and has a Developer ID Application certificate (the
studio's other Mac downloads are signed with it and notarised). For iwannaread a release would, on the Mac that
holds the certificate:

1. sign the library, then the app, with the hardened runtime and a timestamp:
   `codesign --force --options runtime --timestamp -s "Developer ID Application: Lightning Studio LLC (<team>)"`
   on `Contents/Frameworks/libonnxruntime.1.dylib`, then on `iwannaread.app`;
2. build the DMG and sign it the same way;
3. `xcrun notarytool submit <dmg> --wait` with the account's notary credentials (an App Store Connect API key
   or an app-specific password, stored with `notarytool store-credentials`), then `xcrun stapler staple <dmg>`.

Then the first open shows only "iwannaread is an app downloaded from the Internet. Are you sure you want to open
it?", and permissions survive updates. None of this is in the repository: CI holds no secrets, and signing stays
a step run by hand. Not tried yet: whether the hardened runtime needs an entitlement for ONNX Runtime or the
iced forks' GPU code.

## The checks

`scripts/packaging/mac-test.sh DMG OUT` writes `OUT/checks.txt`, one `PASS` or `FAIL` line per check and the
count, and each command's output beside it, the home folder written as `<home>`. In order:

- the DMG's name, `hdiutil verify`, it mounts (`-nobrowse`, no Finder window), holds only the app and the
  `Applications` link to `/Applications`, and detaches after the copy;
- the copy to a temporary Applications folder (`ditto`, as Finder copies);
- `Info.plist` lints and has each key above, the version matching Cargo.toml;
- every file in "What ships" is there and is a real file; `iconutil` reads the icon back to an iconset with
  every size up to 1024 px;
- both Mach-O files are arm64 only; `otool -L` lists nothing outside `@rpath`/`@executable_path`/`@loader_path`,
  `/usr/lib` and `/System/Library`; every `@rpath` library is in `Contents/Frameworks`; every `LC_RPATH` is
  relative; no `/nix/store`, `/opt/homebrew`, `/usr/local` or `/Users` path in any load command;
- `codesign --verify --strict --deep` passes; the signature is ad hoc, with the identifier
  `com.lightningstudiosoft.iwannaread`, the Info.plist bound and the resources sealed; the dylib's own signature
  verifies;
- from inside the copied bundle: `--version` prints the Cargo version, and dyld (`DYLD_PRINT_LIBRARIES`) loaded
  `libonnxruntime.1.dylib` from the bundle's `Contents/Frameworks` (the test runner has no other copy);
  `--credits` prints exactly `Resources/THIRD-PARTY-NOTICES`; `probe` finds the AppKit backend, implemented;
- the fonts: `iwannaread overlay` from the bundle opens its window (a test window for a few seconds) without
  the "falling back to system fonts" warning, and a copy with the fonts removed warns twice (so the pass is not
  a quiet log);
- removing the bundle leaves it gone; what the runs left in `~/Library` is listed in `left-in-home.txt`.

## Release steps

1. Run `mac-package` (on a pull request touching its paths, or dispatched on `main`) and read `checks.txt` in
   `mac-package-evidence`.
2. Download `mac-package`, check `SHA256SUMS`, and attach the DMG to the GitHub release with the Linux and
   Windows files (a maintainer's step; nothing here publishes).
3. Once signing is wanted: the steps in "What signing and notarising need", by hand on the Mac with the
   certificate, before attaching.

## Not checked

- No runner run yet: every check above is written but has not passed on `macos-26`.
- No build or test ran on a Mac outside GitHub's runners: the test Mac was locked.
- The Gatekeeper dialogs and the Open Anyway path are Apple's documented behaviour, not seen on a test
  machine: the tests click no system dialog.
- A start from Finder or Launchpad of the installed copy, its Screen Recording request and a translated line:
  the `finder` part of `scripts/mac/run-e2e.sh` covers a bundle started with `open`, not this DMG's.
- Intel Macs (no build, above), macOS 14 and 15 (the runner is 26), and Developer ID signing with the hardened
  runtime.
