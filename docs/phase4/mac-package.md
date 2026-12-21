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

From `mac-package` run 50703579316 (commit 6d1eb488; the build job's listing, in
[`runner-50703579316-checks.txt`](../verification/phase4/mac-package/runner-50703579316-checks.txt)):

| | Bytes | |
|---|---:|---|
| `iwannaread-0.1.0-macos-arm64.dmg` | 42,933,921 | 42.9 MB to download |
| `iwannaread.app`, installed | | 112.0 MB (`du`) |
| `MacOS/iwannaread` | 38,593,904 | the program |
| `Frameworks/libonnxruntime.1.dylib` | 38,296,448 | Microsoft's 38,535,248-byte file with its signature replaced by the ad-hoc one |
| `Resources/NotoSansCJK-{Regular,Bold}.ttc` | 39,535,544 | the two fonts |
| `Resources/THIRD-PARTY-NOTICES` | 566,820 | |
| `Resources/licenses/onnxruntime/ThirdPartyNotices.txt` | 331,175 | |
| `Resources/iwannaread.icns` | 50,511 | |

LZMA packs the 112 MB into 43 MB; the Windows setup program is 36.4 MB for comparable files.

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
copy (App Translocation); dragging it to Applications first avoids that.

These steps and their wording are Apple's documented text, **not seen on a machine**: the runner's DMG came as a
workflow artifact, which carries no quarantine flag, and the tests click no system dialog. What was seen is
Gatekeeper's verdict: `spctl --assess --type execute` on the copied app says `rejected` (run 50703579316), the
answer for an app that is neither notarised nor signed with a Developer ID.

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
count, and each command's output beside it, the home folder written as `<home>`. Run 50703579316 (commit
6d1eb488) passed all **50, 0 failed**, on a fresh `macos-26` runner with no Rust and no ONNX Runtime; its lines
are [`runner-50703579316-checks.txt`](../verification/phase4/mac-package/runner-50703579316-checks.txt). The same
50 passed on a real Mac too (2026-12-21, macOS 26.6, Apple M5, tree 4a6e85cd): `mac.sh all` built the DMG there
(43,031,519 bytes; 112.1 MB installed) and `mac-test.sh` ran with no `DYLD_*`, font or ORT variables set, on a
developer's Mac that has Rust and ONNX Runtime elsewhere. dyld still loaded ONNX Runtime from the bundle,
the overlay's window opened on the Mac's screen (1710 by 1107) with no font warning, and `spctl` said `rejected`
([`real-mac-checks.txt`](../verification/phase4/mac-package/real-mac-checks.txt)). That Mac already had an
`~/Library/Application Support/iwannaread` from earlier runs, so it does not show whether the test left one. In
order, with what the runner's run saw:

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

What the run showed for each: the DMG verified, mounted with only `Applications` and `iwannaread.app`, and
detached; every Info.plist key held the value above; `iconutil` gave back every size to `icon_512x512@2x`;
`otool -L` named nothing outside the bundle and the system, the program's rpaths were `@executable_path` and
`@executable_path/../Frameworks`, the library's `@loader_path`; the signature was ad hoc with the bundle's
identifier, `satisfies its Designated Requirement`; `--version` printed `iwannaread 0.1.0` and dyld loaded
`<tmp>/Applications/iwannaread.app/Contents/Frameworks/libonnxruntime.1.dylib`; `--credits` printed 566,820
bytes, the bundle's file; the overlay's window opened (an `appkit window opened` line, 1024 by 768 on the
runner's screen) with no font warning, and the copy without fonts warned twice; nothing was left in
`~/Library/Application Support`, `Logs` or `Caches`.

What the run did not do, though a person's install does: the DMG was downloaded by the workflow, not a browser
(no quarantine flag, so no Gatekeeper dialog and no App Translocation); the app was copied with `ditto`, not
dragged in Finder; it was started from a shell, never through Finder or Launchpad, and `run` (capture and
translation) was not started, so no Screen Recording request was made.

## Release steps

1. Run `mac-package` (on a pull request touching its paths, or dispatched on `main`) and read `checks.txt` in
   `mac-package-evidence`.
2. Download `mac-package`, check `SHA256SUMS`, and attach the DMG to the GitHub release with the Linux and
   Windows files (a maintainer's step; nothing here publishes).
3. Once signing is wanted: the steps in "What signing and notarising need", by hand on the Mac with the
   certificate, before attaching.

## Not checked

- The Gatekeeper dialogs and the Open Anyway path are Apple's documented text, not seen on a machine (above);
  only `spctl`'s `rejected` was.
- No screenshots: neither the DMG's Finder window (the test mounts it with `-nobrowse`) nor the app was captured.
- A start from Finder or Launchpad of the installed copy, its Screen Recording request and a translated line:
  the `finder` part of `scripts/mac/run-e2e.sh` covers a bundle started with `open`, not this DMG's.
- Intel Macs (no build, above), macOS 14 and 15 (the runner is 26), and Developer ID signing with the hardened
  runtime.
