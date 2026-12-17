# The surface API frozen (Phase 2)

ROADMAP Phase 2: "**Freeze the surface API**, informed by X11 and the Win32/AppKit prototypes". The decision and each change taken or left out: [ADR 0002](../decisions/0002-surface-api-frozen-in-iwr-surface.md). The contract: [`docs/surface-api.md`](../surface-api.md).

## What changed

- `crates/surface`:
  - `spec.rs` holds `OverlaySurfaceSpec` with `kind: Overlay | Sheet`, `avoid_reserved_areas`, and at most 8 input rectangles. Its constructors are `translator_overlay`, `picker` and `settings_sheet`, and `validate` checks the contract.
  - `output.rs` holds `Output { id, name, rect, work_area, safe_area, scale }` and `OutputSelector::{Active, Named, Containing}` with `resolve`. It also states the coordinate contract, with converters for Win32 physical pixels and AppKit's bottom-left origin.
  - `backend.rs` holds the `SurfaceBackend` trait (`capabilities`, `check`, `capture_exclusion`) and `SurfaceError` (`Unsupported`, `Invalid`, `MissingPermission`, `NotAvailable`). The trait is implemented for `LayerShell` and `X11`, and as stubs for `Win32` and `AppKit`. The stubs refuse every spec.
  - `layershell.rs` maps specs onto iced_layershell's requests, output-layout events and `Settings::backend`.
  - `wayland.rs` now keeps only the detection probes.
  - `NormalWindowSpec` is gone: nothing used it.
- `crates/app/src/overlay.rs`:
  - The overlay, the picker and the settings sheet are built as specs and opened through `request_surface`, which runs the backend's `check`.
  - Input regions go through `layershell::input_region`.
  - Outputs are matched by `id`, and the monitor hand-off uses `OutputSelector::Containing`.
  - Default panel placement uses `Output::usable`.
  - Nothing in the overlay builds `NewLayerShellSettings` any more.
- `main.rs` and `run.rs`: `overlay::use_backend` returns an error for a backend this build lacks. `iwannaread probe` prints the backend's capabilities as `surface`. On Windows and macOS, detection says the backend "is not built yet".
- The pipeline's self-OCR guard reads the backend's capture exclusion (`PipelineConfig::overlay_hidden_from_capture`). It is false on Linux, so nothing changes there.
- iced_layershell (vendored) is unchanged: no new patch.

## Behaviour unchanged on Wayland and X11

The requests are the same as before, field for field. The unit tests in `layershell.rs` pin them:
- the overlay: overlay layer, all anchors, `exclusive_zone -1`, events transparent from the first commit, no keyboard;
- the picker: full input, no keyboard, or exclusive over a capture card;
- the sheet: side anchors, width × 0, `exclusive_zone None`, keyboard on demand.

The e2e suites ran on this branch (commit `a40be1c7`) with their earlier check counts, all passing. Logs, screenshots, and the load at start and end of each run are in [`../verification/phase2/surface-freeze/`](../verification/phase2/surface-freeze/), summarised in `regressions.txt`:

| Run | Command | Checks |
|---|---|---|
| `shell/` | `scripts/e2e/shell.sh 270` (sway) | 29/29 |
| `area-sway/` | `scripts/e2e/area.sh sway 271` | 55/55 |
| `area-sway2/` | `IWR_SWAY_OUTPUTS=2 scripts/e2e/area.sh sway 272`: hand-off between HEADLESS-1 and -2 by output id, a monitor unplugged | 67/67 |
| `area-sync/` | `scripts/e2e/area-sync.sh 273` | 35/35 |
| `x11-overlay/` | `scripts/e2e/x11-overlay.sh 270` (Openbox + picom) | 29/29 |
| `x11-run/` | `scripts/e2e/x11-run.sh 272` | 27/27 |
| `x11-settings/` | `scripts/e2e/x11-settings.sh 270` | 27/27 |
| `x11-monitors/` | `scripts/e2e/x11-monitors.sh 271` | 14/14 |
| `x11-gnome-foot/` | `nix develop .#gnome -c scripts/e2e/x11-gnome.sh 274 <out> foot` | 47/47 |
| `x11-settings-gnome-foot/` | `nix develop .#gnome -c scripts/e2e/x11-settings-gnome.sh 274 <out> foot` | 19/19 |

The machine load was 59–80 during the runs. Every run was started with `TMPDIR=$PWD/.cache/tmp` and `IWR_MODELS_DIR=<models>`, in the order above, one at a time.

Screenshots looked at for this report:
- `x11-gnome-foot/02-arrange.png`: the X11 overlay in Arrange over the fullscreen Wayland game on GNOME.
- `x11-settings/01-settings-open.png`: the sheet on the right of the Openbox screen, with the game's text still in view.
- `area-sway2/07-translated-copy.png`: the translated copy on the second sway output.

`x11-gnome-foot/iwannaread-probe.json` shows the new `surface` capabilities: X11, `stacking: best-effort`, `reserved_areas: may-be-avoided`, `capture_exclusion: not-excluded`.

## Gates

[`gates.txt`](../verification/phase2/surface-freeze/gates.txt): all pass: fmt, clippy `-D warnings`, `cargo test --workspace` with `IWR_REQUIRE_MODELS=1` (70 test binaries, 758 tests, none failed), `cargo deny check`, and the Windows check (`nix develop .#windows -c cargo check --workspace --all-targets --target x86_64-pc-windows-gnu`).

## Not done

- `Output::work_area`, `safe_area` and `scale` are carried, but iced_layershell's layout event does not fill them: they equal `rect`, and `scale` is `None`. Filling them needs a change to the fork's `OutputLayoutItem`.
- macOS: `cargo check --target aarch64-apple-darwin -p iwr-surface` passes, including the AppKit detection path. The app's check for that target stops earlier, in `libsqlite3-sys`'s C build (a dependency of iwr-store) on this machine, so the app was not checked for macOS here.
