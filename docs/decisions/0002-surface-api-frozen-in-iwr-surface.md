# 0002: The surface API is frozen in iwr-surface, hosted by iced_layershell

2026-12-02 · Accepted

## Context

The X11 backend landed (ADR 0001, `docs/phase2/x11-overlay.md`, `docs/phase2/x11-settings.md`), and ROADMAP Phase 2's last X11 line is "**Freeze the surface API**, informed by X11 and the Win32/AppKit prototypes".

Before this, `crates/surface` held a draft (`OverlaySurfaceSpec`, `NormalWindowSpec`) that the app did not use: the overlay built iced_layershell's `NewLayerShellSettings` by hand, and `docs/surface-api.md` listed thirteen changes the S6 and S7 prototypes asked of the freeze. Two backends now run behind iced_layershell (Wayland layer-shell, X11 including GNOME through XWayland); Win32 (S6, S7: a raw window, iced_wgpu and `UserInterface`) and AppKit (S6) are prototypes.

## Decision

The frozen API lives in `iwr-surface` (`crates/surface`), and the app opens every surface through it:

- **Types** (`spec.rs`, `output.rs`): `OverlaySurfaceSpec` with `kind: Overlay | Sheet`, anchors, margins, size, layer, keyboard (`None | OnDemand | Exclusive`), `input_region` (`Empty | Full | Rects`, at most 8), `output: OutputSelector` (`Active | Named(id) | Containing(Rect)`), `avoid_reserved_areas`, `exclude_from_capture`; `Output { id, name, rect, work_area, safe_area, scale }`; the coordinate contract (global logical, top-left, y down; surface-local inside a full-output surface).
- **The backend trait** (`backend.rs`): `SurfaceBackend` with `capabilities()` (`available`, `stacking: Guaranteed | BestEffort`, `input_region: Exact | Emulated`, `sheet: OnOverlayLayer | TopmostWindow`, `reserved_areas: Reachable | MayBeAvoided`, `capture_exclusion`, `needs_compositing_manager`), `check(spec)` (the contract, then `Err(Unsupported { backend, field })`; `NotAvailable` for an unbuilt backend; `MissingPermission` for macOS), and `capture_exclusion(spec)`. Implemented by `LayerShell`, `X11`, and the stubs `Win32` and `AppKit`, which refuse every spec.
- **The host** (`layershell.rs`): every backend runs inside iced_layershell's daemon (ADR 0001). The app builds requests only from checked specs: `new_surface(backend, spec, outputs)` returns the `NewLayerShellSettings`, `input_region` the `ActionCallback`, `outputs` reads the output-layout event, `host` picks `Settings::backend`.

How iced_layershell's actions map onto the API:

| Surface API | iced_layershell |
|---|---|
| open a surface (`new_surface`, after `check`) | `NewLayerShell { settings, id }` |
| `input_region` | `SetInputRegion(ActionCallback::from_rects)` |
| close | `RemoveWindow` |
| change output (make before break) | `NewLayerShell` on the new output, then `RemoveWindow` of the old once the new one is open |
| outputs and their changes | `output_layout_subscription` |
| the size a surface got | `window::Event::Opened`, then `Resized` |
| `avoid_reserved_areas` | `exclusive_zone`: `None` to avoid, `Some(-1)` to ignore |
| `OutputSelector` | `OutputOption::OutputName(id)`, or `None` for `Active`; `Containing` is resolved to `Named` first |
| backend choice | `Settings::backend` (`LayerShell`, `X11(X11Settings)`) |

The changes listed in `docs/surface-api.md` (numbers as there):

| # | Change | Taken? |
|---|---|---|
| 1 | Coordinate contract | Taken: `output.rs` docs, `to_local`/`to_global`, `physical_to_logical` (Win32), `flip_bottom_left` (AppKit), unit-tested |
| 2 | Richer `Output`; `Named` matches `id` | Taken. iced_layershell's layout event has only a name and a rectangle, so `work_area` and `safe_area` equal `rect` and `scale` is `None` on both built backends; the default panel placement uses `usable()` (safe area) so Phase 4's notch needs no app change. Extending the layout event is left to the fork (not pushed to) |
| 3 | Anchors relative to the whole output, `avoid_reserved_areas` | Taken. X11 on Mutter cannot reach the top bar: `reserved_areas: MayBeAvoided` |
| 4 | Runtime output changes | Taken as make-before-break re-creation on every backend: iced ids are per surface, and moving one window would need a new fork action. Win32 may move its native window inside that if it wants |
| 5 | Auxiliary input surfaces, `Exact`/`Emulated`, at most 8 axis-aligned rects | Taken: `MAX_INPUT_RECTS`, `InputRegionSupport`; both built backends are `Exact` |
| 6 | Report stacking and capture exclusion | Taken; the self-OCR guard reads it (`overlay_in_capture`, `PipelineConfig::overlay_hidden_from_capture`) |
| 7 | `Err(Unsupported { field })`, missing permissions | Taken; the app logs `surface_refused` and opens nothing rather than degrade |
| 8 | Per-pixel alpha needs a compositor | Taken as `needs_compositing_manager` (X11) |
| 9 | `OutputSelector::Containing(Rect)` | Taken; the overlay's hand-off between monitors uses it |
| 10 | `occlusionState` lags on macOS | Left out: test guidance for Phase 4, not API |
| 11 | macOS asks twice for capture | Left out of the surface API: it belongs to Phase 4's capture backend; `MissingPermission` covers a refused permission |
| 12 | What real Windows added | Duties of the Phase 3 backend (`docs/surface-api.md` "Phase 3: Win32"); no new fields |
| 13 | What S7 means | The same: no new fields |
| — | Settings as a sheet or a normal window | Taken as `SurfaceKind::Sheet`; Win32 realises it as a topmost window (`SheetSupport::TopmostWindow`). `NormalWindowSpec` is removed: nothing used it, and a normal window over a fullscreen game misbehaved on sway, niri and Hyprland |
| — | Move the API into the iced_layershell fork at the freeze | Left out: the fork is vendored and never pushed to; the app-side API keeps the fork patch to its transport |

## What it rules out

- Opening a surface from hand-built `NewLayerShellSettings` in the app: the overlay, the picker and the settings sheet go through `OverlaySurfaceSpec` and `SurfaceBackend::check`.
- A backend that degrades silently: what it cannot honour it refuses, and what it achieves it reports.
- A normal-window surface kind, and with it settings in a normal window on Linux.
- New fields for Win32 or AppKit: S6 and S7 showed the API holds; their differences are capabilities and backend duties.
