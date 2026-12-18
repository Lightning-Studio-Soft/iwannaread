# Phase 3: the Win32 overlay backend

Status: **built, not yet verified on a Windows desktop.** The code is in place and every build gate passes. The evidence runs on real Windows (docs/surface-api.md "Phase 3") have not been done yet, so no Phase 3 behaviour is claimed here.

## What is built

- `third_party/iced_layershell/src/win32/` is a `Backend::Win32` host inside iced_layershell, like the X11 one (ADR 0001). It is patch 0006 (`patches/exwlshelleventloop/0006-win32-backend-and-wayland-gated-to-linux.patch`), described in `third_party/layershellev/README.iwannaread.md` "The sixth patch".
  - `mod.rs`: the loop. It is a Win32 message pump (`MsgWaitForMultipleObjectsEx`) with iced_runtime's `UserInterface`, and it handles layer-shell actions, input windows, stacking, outputs and DPI.
  - `sys.rs`: window classes and procedures, monitors, the foreground hook, z-order queries and display affinity.
  - `gpu.rs`: wgpu on DX12 with a DirectComposition swap chain and premultiplied alpha.
- Both vendored crates build off Linux: their Wayland and X11 parts are gated to Linux.
- `iwr_surface::Win32` is implemented. Its `check` refuses only `keyboard: OnDemand` on an overlay surface. Its capture exclusion follows the Windows build (`crates/surface/src/win32_version.rs`).
- `iwannaread overlay` runs on the detected backend on every OS. On Windows that is Win32. On macOS it refuses with "the appkit surface backend is not built yet (Phase 4)" and exits with code 3. `run` stays Linux-only. The parts it uses still build everywhere, so `run` only has to be ungated later.

## Checked

| Check | Command | Result |
|---|---|---|
| Linux gates | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo deny check` | pass |
| Windows cross build | `nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | pass |
| Windows clippy | `clippy -p iwannaread -p iwr-surface -p iced_layershell --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| macOS type check | `cargo check --target aarch64-apple-darwin -p iced_layershell -p iwr-surface` | pass |
| MSVC type check | `cargo check --target x86_64-pc-windows-msvc -p iwr-ui -p iwr-surface -p iced_layershell` | pass |
| Native Windows build | `scripts/windows/sync.sh run "build -j 8 -p iwannaread -p iwr-surface"` on the Windows test PC | pass |

The full `scripts/windows/sync.sh build` on the PC stopped in two test files that are not in this tree: `crates/pipeline/tests/tier0_native.rs` and `crates/local-ai/tests/native_engine.rs`. They are left over in the PC's copy from an earlier sync, because the copy adds and overwrites files but never deletes them. The app, the fork crates and iwr-surface compiled in that run too.

## Not checked yet

- Every runtime behaviour on Windows:
  - rendering;
  - click-through, input rectangles and an Arrange drag;
  - focus never moving, and the sheet activating on click and handing the foreground back;
  - staying topmost over a borderless fullscreen game;
  - hide and show;
  - a move between a 168 DPI and a 96 DPI monitor;
  - capture exclusion;
  - the CJK font in the subtitle bar and in place.

  The plan is a driver adapted from `spikes/s7-win32-iced/scripts/windows.{sh,ps1}` that runs `iwannaread overlay` and `iwannaread ctl` over `iwr-w32-game`, through the guarded session harness. Its evidence goes in `docs/verification/phase3/win32-backend/`.
- The `iwannaread` binary cross-checked for macOS from Linux. OCR's C code (onig through iwr-vision) needs the macOS SDK, so this check runs on the Mac.
- The nested overlay e2e on sway and KWin, compared with the same run on `main`.
