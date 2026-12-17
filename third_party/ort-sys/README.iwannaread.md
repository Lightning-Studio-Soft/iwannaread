# ort-sys 2.0.0-rc.13, patched for Cargo 1.100

A copy of `ort-sys` 2.0.0-rc.13 from crates.io (MIT OR Apache-2.0, `LICENSE-MIT`, `LICENSE-APACHE`), wired in through `[patch.crates-io]` in the root `Cargo.toml`. One change: `patches/ort-sys/0001-copy-dylibs-build-dir-layout.patch`.

**Why.** `oar-ocr-core` 0.10 turns on ort's `copy-dylibs` feature, whose build script symlinks ONNX Runtime into the target directory. rc.13 finds that directory as `OUT_DIR`'s third ancestor. Cargo 1.100 moved build scripts' output to `target/<profile>/build/ort-sys/<hash>/out`, so the third ancestor became `target/<profile>/build`, its `examples/` and `deps/` do not exist, and the build script panicked (`build/dynamic_link.rs:45`, ENOENT). Every build with Cargo 1.100 failed: the AUR package on Arch, and this workspace once its toolchain moves.

**The change** is two pieces of ort-sys 2.0.0-rc.15, backported: its `vars::target_dir` logic, which recognises both layouts, and its check that skips a link directory that does not exist (Cargo 1.100 makes no `deps/` there, and `examples/` only for examples).

**Why not upgrade.** rc.15 has the fix, but `oar-ocr-core` 0.10 pins `ort = "=2.0.0-rc.13"`; the upgrade is oar-ocr 0.11 with ort rc.15, which changes the OCR stack's code and needs the CER gates re-run. Drop this copy when the workspace moves to ort rc.15 or later (keep `api-27` for ONNX Runtime 1.27, AGENTS.md "Dev environment").

**Checked** (2026-12-04): `iwr-vision` and the app build with Cargo 1.100.0 (rust-overlay) and with the dev shell's 1.99; under 1.100 the unpatched crate panics as above. docs/phase2/packaging.md "ort-sys and Cargo 1.100".
